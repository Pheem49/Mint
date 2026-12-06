//! Interactive bottom-drawer popup for `/memory` and `/skill` in the Full-Screen TUI.
//!
//! Styled to match `/resume`, `/usage`, `/auth`, and `/models` with 3 tabs:
//! `Facts`, `Skills`, and `Settings` (Auto-Memory toggles), plus live search,
//! fact forgetting/promotion, and instant config persistence.

use std::path::PathBuf;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use mint_core::MintConfig;
use mint_core::memory::{Fact, MemoryStore};
use mint_core::skill_inventory::{AvailableSkill, SkillLocation, list_available_skills};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};

use super::dialog::DialogAnswer;
use crate::terminal_theme::{ACCENT, BLUE, MUTED, SELECTION_BACKGROUND, SELECTION_TEXT, TEXT};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemoryPopupTab {
    Facts,
    Skills,
    Settings,
}

#[derive(Debug)]
pub(crate) struct MemoryPopupState {
    pub tab: MemoryPopupTab,
    pub config: MintConfig,
    pub workspace_dir: PathBuf,
    pub facts: Vec<Fact>,
    pub skills: Vec<AvailableSkill>,
    pub filter: Vec<char>,
    pub selected: usize,
    pub feedback: Option<(bool, String)>,
}

impl MemoryPopupState {
    pub fn new(config: MintConfig, workspace_dir: PathBuf, tab: MemoryPopupTab) -> Self {
        let mut state = Self {
            tab,
            config,
            workspace_dir,
            facts: Vec::new(),
            skills: Vec::new(),
            filter: Vec::new(),
            selected: 0,
            feedback: None,
        };
        state.reload_data();
        state
    }

    pub fn reload_data(&mut self) {
        if let Ok(memory) = MemoryStore::open_default() {
            if let Ok(facts) = memory.list_facts(100) {
                self.facts = facts;
            }
            if let Ok(skills) = list_available_skills(&memory, Some(&self.workspace_dir)) {
                self.skills = skills;
            }
        }
        self.clamp_selection();
    }

    fn filtered_fact_indices(&self) -> Vec<usize> {
        if self.filter.is_empty() {
            return (0..self.facts.len()).collect();
        }
        let needle: String = self.filter.iter().collect::<String>().to_ascii_lowercase();
        self.facts
            .iter()
            .enumerate()
            .filter(|(_, f)| {
                f.body.to_ascii_lowercase().contains(&needle)
                    || f.scope.to_ascii_lowercase().contains(&needle)
                    || f.agent_id
                        .as_deref()
                        .unwrap_or("")
                        .to_ascii_lowercase()
                        .contains(&needle)
            })
            .map(|(i, _)| i)
            .collect()
    }

    fn filtered_skill_indices(&self) -> Vec<usize> {
        if self.filter.is_empty() {
            return (0..self.skills.len()).collect();
        }
        let needle: String = self.filter.iter().collect::<String>().to_ascii_lowercase();
        self.skills
            .iter()
            .enumerate()
            .filter(|(_, s)| {
                s.skill.name.to_ascii_lowercase().contains(&needle)
                    || s.skill.source_path.to_ascii_lowercase().contains(&needle)
            })
            .map(|(i, _)| i)
            .collect()
    }

    fn current_list_len(&self) -> usize {
        match self.tab {
            MemoryPopupTab::Facts => self.filtered_fact_indices().len(),
            MemoryPopupTab::Skills => self.filtered_skill_indices().len(),
            MemoryPopupTab::Settings => 4,
        }
    }

    fn clamp_selection(&mut self) {
        let len = self.current_list_len();
        if len == 0 {
            self.selected = 0;
        } else if self.selected >= len {
            self.selected = len - 1;
        }
    }

    fn switch_tab(&mut self, delta: isize) {
        let order = [
            MemoryPopupTab::Facts,
            MemoryPopupTab::Skills,
            MemoryPopupTab::Settings,
        ];
        let idx = order.iter().position(|t| *t == self.tab).unwrap_or(0) as isize;
        let next = (idx + delta).rem_euclid(order.len() as isize) as usize;
        self.tab = order[next];
        self.filter.clear();
        self.selected = 0;
        self.feedback = None;
    }

    fn toggle_selected_setting(&mut self) {
        let label = match self.selected {
            0 => {
                self.config.memory_recall = !self.config.memory_recall;
                ("Memory Recall", self.config.memory_recall)
            }
            1 => {
                self.config.auto_fact_extraction = !self.config.auto_fact_extraction;
                ("Auto Fact Extraction", self.config.auto_fact_extraction)
            }
            2 => {
                self.config.semantic_fact_recall = !self.config.semantic_fact_recall;
                ("Semantic Fact Recall", self.config.semantic_fact_recall)
            }
            3 => {
                self.config.auto_skill_writing = !self.config.auto_skill_writing;
                ("Auto Skill Writing", self.config.auto_skill_writing)
            }
            _ => return,
        };
        match mint_core::save_config(&self.config) {
            Ok(()) => {
                self.feedback = Some((
                    true,
                    format!(
                        "{}: {}",
                        label.0,
                        if label.1 { "Enabled" } else { "Disabled" }
                    ),
                ));
            }
            Err(e) => {
                self.feedback = Some((false, format!("Failed to save config: {e}")));
            }
        }
    }

    fn forget_selected_fact(&mut self) {
        let indices = self.filtered_fact_indices();
        let Some(&fact_idx) = indices.get(self.selected) else {
            return;
        };
        let Some(fact) = self.facts.get(fact_idx) else {
            return;
        };
        let id = fact.id;
        match MemoryStore::open_default().and_then(|m| m.forget_fact(&id.to_string())) {
            Ok(n) if n > 0 => {
                self.reload_data();
                self.feedback = Some((true, format!("Forgot fact #{id}.")));
            }
            Ok(_) => {
                self.feedback = Some((false, format!("Fact #{id} was not found.")));
            }
            Err(e) => {
                self.feedback = Some((false, format!("Memory error: {e}")));
            }
        }
    }

    fn promote_selected_fact(&mut self) {
        let indices = self.filtered_fact_indices();
        let Some(&fact_idx) = indices.get(self.selected) else {
            return;
        };
        let Some(fact) = self.facts.get(fact_idx) else {
            return;
        };
        let id = fact.id;
        match MemoryStore::open_default().and_then(|m| m.promote_fact(id)) {
            Ok(true) => {
                self.reload_data();
                self.feedback = Some((true, format!("Promoted fact #{id} to shared memory.")));
            }
            Ok(false) => {
                self.feedback = Some((
                    false,
                    format!("Fact #{id} is already in shared memory (not subagent-scoped)."),
                ));
            }
            Err(e) => {
                self.feedback = Some((false, format!("Memory error: {e}")));
            }
        }
    }

    pub fn handle_key(&mut self, key: KeyEvent) -> Option<DialogAnswer> {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let alt = key.modifiers.contains(KeyModifiers::ALT);

        match key.code {
            KeyCode::Esc => {
                if !self.filter.is_empty() {
                    self.filter.clear();
                    self.selected = 0;
                    None
                } else {
                    Some(DialogAnswer::Cancel)
                }
            }
            KeyCode::Char('c') if ctrl => Some(DialogAnswer::Cancel),
            KeyCode::Tab | KeyCode::Right => {
                self.switch_tab(1);
                None
            }
            KeyCode::BackTab | KeyCode::Left => {
                self.switch_tab(-1);
                None
            }
            KeyCode::Up => {
                let len = self.current_list_len();
                if len > 0 {
                    self.selected = if self.selected == 0 {
                        len - 1
                    } else {
                        self.selected - 1
                    };
                }
                None
            }
            KeyCode::Down => {
                let len = self.current_list_len();
                if len > 0 {
                    self.selected = (self.selected + 1) % len;
                }
                None
            }
            KeyCode::PageUp => {
                self.selected = self.selected.saturating_sub(6);
                None
            }
            KeyCode::PageDown => {
                let len = self.current_list_len();
                if len > 0 {
                    self.selected = (self.selected + 6).min(len - 1);
                }
                None
            }
            KeyCode::Char(' ') | KeyCode::Enter if self.tab == MemoryPopupTab::Settings => {
                self.toggle_selected_setting();
                None
            }
            KeyCode::Delete if self.tab == MemoryPopupTab::Facts => {
                self.forget_selected_fact();
                None
            }
            KeyCode::Char('d') if ctrl && self.tab == MemoryPopupTab::Facts => {
                self.forget_selected_fact();
                None
            }
            KeyCode::Char('p') if ctrl && self.tab == MemoryPopupTab::Facts => {
                self.promote_selected_fact();
                None
            }
            KeyCode::Char('r') if ctrl => {
                self.reload_data();
                self.feedback = Some((true, "Reloaded memory & skills.".into()));
                None
            }
            KeyCode::Backspace if self.tab != MemoryPopupTab::Settings => {
                if self.filter.pop().is_some() {
                    self.selected = 0;
                }
                None
            }
            KeyCode::Char(c) if !ctrl && !alt && self.tab != MemoryPopupTab::Settings => {
                self.filter.push(c);
                self.selected = 0;
                None
            }
            _ => None,
        }
    }

    pub fn desired_height(&self, max_allowed: u16) -> u16 {
        let rows = self.current_list_len().clamp(1, 10);
        // border(1) + title(1) + tab bar(1) + search/spacer(2) + rows + feedback(2) + footer(2)
        let total = (10 + rows) as u16;
        total.min(max_allowed.max(10))
    }

    pub fn render_lines(&self, width: u16, height: u16) -> Vec<Line<'static>> {
        let total = self.current_list_len();
        let selected = self.selected.min(total.saturating_sub(1));
        let mut lines = Vec::new();

        // Row 1: Title + count
        let count_str = match self.tab {
            MemoryPopupTab::Facts => format!("  ({} facts)", self.facts.len()),
            MemoryPopupTab::Skills => format!("  ({} skills)", self.skills.len()),
            MemoryPopupTab::Settings => "  (Auto-Memory)".to_string(),
        };
        lines.push(Line::from(vec![
            Span::raw(" "),
            Span::styled(
                "Memory & Skills",
                Style::default().fg(TEXT).add_modifier(Modifier::BOLD),
            ),
            Span::styled(count_str, Style::default().fg(MUTED)),
        ]));

        // Row 2: Tab pills
        lines.push(Line::from(vec![
            Span::styled(" View: ", Style::default().fg(MUTED)),
            pill("Facts", self.tab == MemoryPopupTab::Facts),
            Span::raw(" "),
            pill("Skills", self.tab == MemoryPopupTab::Skills),
            Span::raw(" "),
            pill("Settings", self.tab == MemoryPopupTab::Settings),
        ]));

        // Row 3: Search bar (for Facts & Skills)
        if self.tab != MemoryPopupTab::Settings {
            let filter_text: String = self.filter.iter().collect();
            if filter_text.is_empty() {
                lines.push(Line::styled(
                    " ⌕  Type to search",
                    Style::default().fg(MUTED),
                ));
            } else {
                lines.push(Line::from(vec![
                    Span::styled(" ⌕  ", Style::default().fg(BLUE)),
                    Span::styled(filter_text, Style::default().fg(TEXT)),
                    Span::styled("█", Style::default().fg(TEXT)),
                ]));
            }
        }
        lines.push(Line::raw(""));

        let list_capacity = height.saturating_sub(10).max(1) as usize;
        let scroll_start = if selected >= list_capacity {
            selected + 1 - list_capacity
        } else {
            0
        };
        let max_body = (width as usize).saturating_sub(24).max(20);

        match self.tab {
            MemoryPopupTab::Facts => {
                let indices = self.filtered_fact_indices();
                if indices.is_empty() {
                    lines.push(Line::styled(
                        if self.facts.is_empty() {
                            "   No stored facts yet. Add one with `/remember <text>`."
                        } else {
                            "   No facts match your search."
                        },
                        Style::default().fg(MUTED),
                    ));
                } else {
                    for (row_idx, &fact_idx) in indices
                        .iter()
                        .enumerate()
                        .skip(scroll_start)
                        .take(list_capacity)
                    {
                        let fact = &self.facts[fact_idx];
                        let is_sel = row_idx == selected;
                        let scope_tag = match &fact.agent_id {
                            Some(name) => format!("via {name}"),
                            None if fact.scope == "project" => "project".to_string(),
                            None => "global".to_string(),
                        };
                        let body = truncate_one_line(&fact.body, max_body);
                        if is_sel {
                            let st = Style::default()
                                .fg(SELECTION_TEXT)
                                .bg(SELECTION_BACKGROUND)
                                .add_modifier(Modifier::BOLD);
                            lines.push(Line::from(vec![
                                Span::styled(" › ", st),
                                Span::styled(format!("#{:<4} ", fact.id), st),
                                Span::styled(format!("[{scope_tag}] "), st),
                                Span::styled(body, st),
                            ]));
                        } else {
                            lines.push(Line::from(vec![
                                Span::raw("   "),
                                Span::styled(
                                    format!("#{:<4} ", fact.id),
                                    Style::default().fg(MUTED),
                                ),
                                Span::styled(format!("[{scope_tag}] "), Style::default().fg(BLUE)),
                                Span::styled(body, Style::default().fg(TEXT)),
                            ]));
                        }
                    }
                }
            }
            MemoryPopupTab::Skills => {
                let indices = self.filtered_skill_indices();
                if indices.is_empty() {
                    lines.push(Line::styled(
                        if self.skills.is_empty() {
                            "   No skills found. Add one with `/skill add <path|owner/repo>`."
                        } else {
                            "   No skills match your search."
                        },
                        Style::default().fg(MUTED),
                    ));
                } else {
                    for (row_idx, &skill_idx) in indices
                        .iter()
                        .enumerate()
                        .skip(scroll_start)
                        .take(list_capacity)
                    {
                        let entry = &self.skills[skill_idx];
                        let is_sel = row_idx == selected;
                        let loc = match entry.location {
                            SkillLocation::Database => "Taught",
                            SkillLocation::Global => "Global",
                            SkillLocation::Workspace => "Workspace",
                        };
                        let src = truncate_one_line(
                            &entry.skill.source_path,
                            max_body.saturating_sub(18).max(16),
                        );
                        if is_sel {
                            let st = Style::default()
                                .fg(SELECTION_TEXT)
                                .bg(SELECTION_BACKGROUND)
                                .add_modifier(Modifier::BOLD);
                            lines.push(Line::from(vec![
                                Span::styled(" › ", st),
                                Span::styled(format!("[{loc:<9}] "), st),
                                Span::styled(format!("{:<24} ", entry.skill.name), st),
                                Span::styled(src, st),
                            ]));
                        } else {
                            lines.push(Line::from(vec![
                                Span::raw("   "),
                                Span::styled(format!("[{loc:<9}] "), Style::default().fg(BLUE)),
                                Span::styled(
                                    format!("{:<24} ", entry.skill.name),
                                    Style::default().fg(TEXT),
                                ),
                                Span::styled(src, Style::default().fg(MUTED)),
                            ]));
                        }
                    }
                }
            }
            MemoryPopupTab::Settings => {
                let items = [
                    (
                        "Memory Recall",
                        self.config.memory_recall,
                        "Inject relevant past interactions automatically",
                    ),
                    (
                        "Auto Fact Extraction",
                        self.config.auto_fact_extraction,
                        "Extract durable facts from conversations",
                    ),
                    (
                        "Semantic Fact Recall",
                        self.config.semantic_fact_recall,
                        "Retrieve stored facts using semantic similarity",
                    ),
                    (
                        "Auto Skill Writing",
                        self.config.auto_skill_writing,
                        "Capture reusable workflows as learned skills",
                    ),
                ];
                for (i, (name, enabled, desc)) in items.iter().enumerate() {
                    let is_sel = i == selected;
                    let badge = if *enabled { "● ON " } else { "○ OFF" };
                    if is_sel {
                        let st = Style::default()
                            .fg(SELECTION_TEXT)
                            .bg(SELECTION_BACKGROUND)
                            .add_modifier(Modifier::BOLD);
                        lines.push(Line::from(vec![
                            Span::styled(" › ", st),
                            Span::styled(format!("{badge}  "), st),
                            Span::styled(format!("{name:<22} "), st),
                            Span::styled(*desc, st),
                        ]));
                    } else {
                        let badge_color = if *enabled { ACCENT } else { MUTED };
                        lines.push(Line::from(vec![
                            Span::raw("   "),
                            Span::styled(format!("{badge}  "), Style::default().fg(badge_color)),
                            Span::styled(format!("{name:<22} "), Style::default().fg(TEXT)),
                            Span::styled(*desc, Style::default().fg(MUTED)),
                        ]));
                    }
                }
            }
        }

        // Feedback line
        lines.push(Line::raw(""));
        if let Some((ok, ref msg)) = self.feedback {
            let icon = if ok { "✔" } else { "✖" };
            let color = if ok { ACCENT } else { Color::Red };
            lines.push(Line::from(vec![
                Span::raw(" "),
                Span::styled(format!("{icon} {msg}"), Style::default().fg(color)),
            ]));
        }

        // Footer hints
        let hint = match self.tab {
            MemoryPopupTab::Facts => {
                " Tab view · ↑/↓ navigate · Ctrl+D forget · Ctrl+P promote · Type to search · Esc close"
            }
            MemoryPopupTab::Skills => {
                " Tab view · ↑/↓ navigate · Ctrl+R reload · Type to search · Esc close"
            }
            MemoryPopupTab::Settings => " Tab view · ↑/↓ navigate · Space/Enter toggle · Esc close",
        };
        lines.push(Line::styled(hint, Style::default().fg(MUTED)));

        lines
    }
}

fn pill(label: &str, active: bool) -> Span<'static> {
    if active {
        Span::styled(
            format!(" {label} "),
            Style::default()
                .fg(SELECTION_TEXT)
                .bg(SELECTION_BACKGROUND)
                .add_modifier(Modifier::BOLD),
        )
    } else {
        Span::styled(format!(" {label} "), Style::default().fg(MUTED))
    }
}

fn truncate_one_line(text: &str, max_chars: usize) -> String {
    let single: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let chars: Vec<char> = single.chars().collect();
    if chars.len() > max_chars {
        let mut s: String = chars[..max_chars.saturating_sub(1)].iter().collect();
        s.push('…');
        s
    } else {
        single
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_popup_switches_tabs_and_filters() {
        let mut popup = MemoryPopupState {
            tab: MemoryPopupTab::Facts,
            config: MintConfig::default(),
            workspace_dir: PathBuf::from("."),
            facts: vec![Fact {
                id: 7,
                scope: "global".into(),
                project_path: None,
                agent_id: None,
                body: "Prefers concise Thai responses".into(),
                created_at: "2026-12-05T00:00:00Z".into(),
                updated_at: "2026-12-05T00:00:00Z".into(),
            }],
            skills: Vec::new(),
            filter: Vec::new(),
            selected: 0,
            feedback: None,
        };

        let rendered: String = popup
            .render_lines(100, 16)
            .into_iter()
            .map(|l| l.to_string())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(rendered.contains("Memory & Skills"));
        assert!(rendered.contains("Prefers concise Thai responses"));

        // Switch Facts -> Skills -> Settings
        popup.handle_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
        assert_eq!(popup.tab, MemoryPopupTab::Skills);
        popup.handle_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
        assert_eq!(popup.tab, MemoryPopupTab::Settings);

        let settings_rendered: String = popup
            .render_lines(100, 16)
            .into_iter()
            .map(|l| l.to_string())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(settings_rendered.contains("Memory Recall"));
        assert!(settings_rendered.contains("Auto Skill Writing"));

        assert_eq!(
            popup.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)),
            Some(DialogAnswer::Cancel)
        );
    }
}
