//! Interactive bottom-drawer popup for `/memory` and `/skill` in the Full-Screen TUI.
//!
//! Styled to match `/resume`, `/usage`, `/auth`, and `/models` with 4 tabs:
//! `Wiki`, `Inbox`, `Skills`, and `Settings` (Auto-Memory & Wiki path), plus live
//! search, page preview/deletion, inbox promotion, structural lint, and instant
//! config persistence.

use std::path::PathBuf;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use mint_core::MintConfig;
use mint_core::memory::MemoryStore;
use mint_core::skill_inventory::{AvailableSkill, SkillLocation, list_available_skills};
use mint_core::wiki::{WikiInboxItem, WikiPageSummary, WikiStore};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};

use super::dialog::DialogAnswer;
use crate::terminal_theme::{ACCENT, BLUE, MUTED, SELECTION_BACKGROUND, SELECTION_TEXT, TEXT};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemoryPopupTab {
    Wiki,
    Inbox,
    Skills,
    Settings,
}

#[derive(Debug)]
pub(crate) struct MemoryPopupState {
    pub tab: MemoryPopupTab,
    pub config: MintConfig,
    pub workspace_dir: PathBuf,
    pub wiki_root: String,
    pub pages: Vec<WikiPageSummary>,
    pub inbox: Vec<WikiInboxItem>,
    pub skills: Vec<AvailableSkill>,
    pub preview: Option<(String, String)>,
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
            wiki_root: String::new(),
            pages: Vec::new(),
            inbox: Vec::new(),
            skills: Vec::new(),
            preview: None,
            filter: Vec::new(),
            selected: 0,
            feedback: None,
        };
        state.reload_data();
        state
    }

    pub fn reload_data(&mut self) {
        let ws = self.workspace_dir.to_string_lossy().into_owned();
        if let Ok(wiki) = WikiStore::open_from_config(&self.config) {
            self.wiki_root = wiki.root().display().to_string();
            if let Ok(pages) = wiki.list_pages(Some(&ws)) {
                self.pages = pages;
            }
            if let Ok(inbox) = wiki.list_inbox() {
                self.inbox = inbox;
            }
        }
        if let Ok(memory) = MemoryStore::open_default()
            && let Ok(skills) = list_available_skills(&memory, Some(&self.workspace_dir))
        {
            self.skills = skills;
        }
        self.clamp_selection();
    }

    fn filtered_page_indices(&self) -> Vec<usize> {
        if self.filter.is_empty() {
            return (0..self.pages.len()).collect();
        }
        let needle: String = self.filter.iter().collect::<String>().to_lowercase();
        self.pages
            .iter()
            .enumerate()
            .filter(|(_, p)| {
                p.title.to_lowercase().contains(&needle)
                    || p.path.to_lowercase().contains(&needle)
                    || p.summary.to_lowercase().contains(&needle)
                    || p.tags.iter().any(|t| t.to_lowercase().contains(&needle))
            })
            .map(|(i, _)| i)
            .collect()
    }

    fn filtered_inbox_indices(&self) -> Vec<usize> {
        if self.filter.is_empty() {
            return (0..self.inbox.len()).collect();
        }
        let needle: String = self.filter.iter().collect::<String>().to_lowercase();
        self.inbox
            .iter()
            .enumerate()
            .filter(|(_, item)| {
                item.content.to_lowercase().contains(&needle)
                    || item.id.to_lowercase().contains(&needle)
                    || item
                        .agent_id
                        .as_deref()
                        .unwrap_or("")
                        .to_lowercase()
                        .contains(&needle)
            })
            .map(|(i, _)| i)
            .collect()
    }

    fn filtered_skill_indices(&self) -> Vec<usize> {
        if self.filter.is_empty() {
            return (0..self.skills.len()).collect();
        }
        let needle: String = self.filter.iter().collect::<String>().to_lowercase();
        self.skills
            .iter()
            .enumerate()
            .filter(|(_, s)| {
                s.skill.name.to_lowercase().contains(&needle)
                    || s.skill.source_path.to_lowercase().contains(&needle)
            })
            .map(|(i, _)| i)
            .collect()
    }

    fn current_list_len(&self) -> usize {
        match self.tab {
            MemoryPopupTab::Wiki => self.filtered_page_indices().len(),
            MemoryPopupTab::Inbox => self.filtered_inbox_indices().len(),
            MemoryPopupTab::Skills => self.filtered_skill_indices().len(),
            MemoryPopupTab::Settings => 3,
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
            MemoryPopupTab::Wiki,
            MemoryPopupTab::Inbox,
            MemoryPopupTab::Skills,
            MemoryPopupTab::Settings,
        ];
        let idx = order.iter().position(|t| *t == self.tab).unwrap_or(0) as isize;
        let next = (idx + delta).rem_euclid(order.len() as isize) as usize;
        self.tab = order[next];
        self.filter.clear();
        self.preview = None;
        self.selected = 0;
        self.feedback = None;
    }

    fn toggle_selected_setting(&mut self) {
        let label = match self.selected {
            0 => {
                self.config.memory_recall = !self.config.memory_recall;
                ("Past-Chat Recall", self.config.memory_recall)
            }
            1 => {
                self.config.auto_fact_extraction = !self.config.auto_fact_extraction;
                ("Auto Wiki Capture", self.config.auto_fact_extraction)
            }
            2 => {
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

    fn open_selected_page_preview(&mut self) {
        let indices = self.filtered_page_indices();
        let Some(&idx) = indices.get(self.selected) else {
            return;
        };
        let Some(page_summary) = self.pages.get(idx) else {
            return;
        };
        let ws = self.workspace_dir.to_string_lossy().into_owned();
        match WikiStore::open_from_config(&self.config)
            .and_then(|w| w.read_page(&page_summary.path, Some(&ws)))
        {
            Ok(page) => {
                self.preview = Some((page.path, page.body));
            }
            Err(e) => {
                self.feedback = Some((false, format!("Failed to read page: {e}")));
            }
        }
    }

    fn delete_selected_page(&mut self) {
        let indices = self.filtered_page_indices();
        let Some(&idx) = indices.get(self.selected) else {
            return;
        };
        let Some(page) = self.pages.get(idx) else {
            return;
        };
        if page.is_repo_local {
            self.feedback = Some((
                false,
                "Repo-local .mint/wiki pages cannot be deleted here.".into(),
            ));
            return;
        }
        let path = page.path.clone();
        match WikiStore::open_from_config(&self.config).and_then(|w| w.delete_page(&path)) {
            Ok(()) => {
                self.reload_data();
                self.feedback = Some((true, format!("Deleted `{path}`.")));
            }
            Err(e) => {
                self.feedback = Some((false, format!("Wiki error: {e}")));
            }
        }
    }

    fn promote_selected_inbox(&mut self) {
        let indices = self.filtered_inbox_indices();
        let Some(&idx) = indices.get(self.selected) else {
            return;
        };
        let Some(item) = self.inbox.get(idx).cloned() else {
            return;
        };
        match WikiStore::open_from_config(&self.config) {
            Ok(wiki) => {
                if let Err(e) =
                    wiki.append_inbox("promote", None, item.workspace.as_deref(), &item.content)
                {
                    self.feedback = Some((false, format!("Promote failed: {e}")));
                    return;
                }
                let _ = wiki.delete_inbox_items(&[item.id.clone()]);
                self.reload_data();
                self.feedback = Some((
                    true,
                    format!(
                        "Promoted `{}` to main inbox (run /memory ingest to compile).",
                        item.id
                    ),
                ));
            }
            Err(e) => {
                self.feedback = Some((false, format!("Wiki error: {e}")));
            }
        }
    }

    fn delete_selected_inbox(&mut self) {
        let indices = self.filtered_inbox_indices();
        let Some(&idx) = indices.get(self.selected) else {
            return;
        };
        let Some(item) = self.inbox.get(idx) else {
            return;
        };
        let id = item.id.clone();
        match WikiStore::open_from_config(&self.config)
            .and_then(|w| w.delete_inbox_items(std::slice::from_ref(&id)))
        {
            Ok(_) => {
                self.reload_data();
                self.feedback = Some((true, format!("Discarded inbox item `{id}`.")));
            }
            Err(e) => {
                self.feedback = Some((false, format!("Wiki error: {e}")));
            }
        }
    }

    fn run_structural_lint(&mut self) {
        let ws = self.workspace_dir.to_string_lossy().into_owned();
        match WikiStore::open_from_config(&self.config).and_then(|w| w.lint_structural(Some(&ws))) {
            Ok(lint) => {
                if lint.broken_links.is_empty()
                    && lint.orphan_pages.is_empty()
                    && lint.empty_pages.is_empty()
                {
                    self.feedback = Some((
                        true,
                        format!(
                            "Lint OK: {} page(s), {} inbox item(s), 0 broken links.",
                            lint.total_pages, lint.pending_inbox
                        ),
                    ));
                } else {
                    self.feedback = Some((
                        false,
                        format!(
                            "Lint: {} broken link(s), {} orphan(s), {} empty page(s).",
                            lint.broken_links.len(),
                            lint.orphan_pages.len(),
                            lint.empty_pages.len()
                        ),
                    ));
                }
            }
            Err(e) => {
                self.feedback = Some((false, format!("Lint failed: {e}")));
            }
        }
    }

    fn open_wiki_folder(&mut self) {
        if let Ok(wiki) = WikiStore::open_from_config(&self.config) {
            let path = wiki.root().to_path_buf();
            #[cfg(target_os = "macos")]
            let _ = std::process::Command::new("open").arg(&path).spawn();
            #[cfg(target_os = "linux")]
            let _ = std::process::Command::new("xdg-open").arg(&path).spawn();
            #[cfg(target_os = "windows")]
            let _ = std::process::Command::new("explorer").arg(&path).spawn();
            self.feedback = Some((true, format!("Wiki folder: {}", path.display())));
        }
    }

    pub fn handle_key(&mut self, key: KeyEvent) -> Option<DialogAnswer> {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let alt = key.modifiers.contains(KeyModifiers::ALT);

        if self.preview.is_some() {
            if matches!(key.code, KeyCode::Esc | KeyCode::Enter | KeyCode::Char('q')) {
                self.preview = None;
            }
            return None;
        }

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
            KeyCode::Enter if self.tab == MemoryPopupTab::Wiki => {
                self.open_selected_page_preview();
                None
            }
            KeyCode::Char(' ') | KeyCode::Enter if self.tab == MemoryPopupTab::Settings => {
                self.toggle_selected_setting();
                None
            }
            KeyCode::Delete if self.tab == MemoryPopupTab::Wiki => {
                self.delete_selected_page();
                None
            }
            KeyCode::Char('d') if ctrl && self.tab == MemoryPopupTab::Wiki => {
                self.delete_selected_page();
                None
            }
            KeyCode::Delete if self.tab == MemoryPopupTab::Inbox => {
                self.delete_selected_inbox();
                None
            }
            KeyCode::Char('d') if ctrl && self.tab == MemoryPopupTab::Inbox => {
                self.delete_selected_inbox();
                None
            }
            KeyCode::Char('p') if ctrl && self.tab == MemoryPopupTab::Inbox => {
                self.promote_selected_inbox();
                None
            }
            KeyCode::Char('l') if ctrl => {
                self.run_structural_lint();
                None
            }
            KeyCode::Char('o') if ctrl => {
                self.open_wiki_folder();
                None
            }
            KeyCode::Char('r') if ctrl => {
                self.reload_data();
                self.feedback = Some((true, "Reloaded LLM Wiki & skills.".into()));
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
        let rows = if self.preview.is_some() {
            10
        } else {
            self.current_list_len().clamp(1, 10)
        };
        let total = (11 + rows) as u16;
        total.min(max_allowed.max(10))
    }

    pub fn render_lines(&self, width: u16, height: u16) -> Vec<Line<'static>> {
        let total = self.current_list_len();
        let selected = self.selected.min(total.saturating_sub(1));
        let mut lines = Vec::new();

        // Row 1: Title + count
        let count_str = match self.tab {
            MemoryPopupTab::Wiki => format!("  ({} pages)", self.pages.len()),
            MemoryPopupTab::Inbox => format!("  ({} pending)", self.inbox.len()),
            MemoryPopupTab::Skills => format!("  ({} skills)", self.skills.len()),
            MemoryPopupTab::Settings => "  (LLM Wiki & Auto-Memory)".to_string(),
        };
        lines.push(Line::from(vec![
            Span::raw(" "),
            Span::styled(
                "LLM Wiki & Skills",
                Style::default().fg(TEXT).add_modifier(Modifier::BOLD),
            ),
            Span::styled(count_str, Style::default().fg(MUTED)),
        ]));

        // Row 2: Tab pills
        lines.push(Line::from(vec![
            Span::styled(" View: ", Style::default().fg(MUTED)),
            pill("Wiki", self.tab == MemoryPopupTab::Wiki),
            Span::raw(" "),
            pill("Inbox", self.tab == MemoryPopupTab::Inbox),
            Span::raw(" "),
            pill("Skills", self.tab == MemoryPopupTab::Skills),
            Span::raw(" "),
            pill("Settings", self.tab == MemoryPopupTab::Settings),
        ]));

        if let Some((ref path, ref body)) = self.preview {
            lines.push(Line::styled(
                format!(" Preview: {path}  (Enter/Esc to close)"),
                Style::default().fg(BLUE).add_modifier(Modifier::BOLD),
            ));
            lines.push(Line::raw(""));
            let cap = height.saturating_sub(7).max(3) as usize;
            let max_w = (width as usize).saturating_sub(4).max(20);
            for line in body.lines().take(cap) {
                lines.push(Line::styled(
                    format!("  {}", truncate_one_line(line, max_w)),
                    Style::default().fg(TEXT),
                ));
            }
            return lines;
        }

        // Row 3: Search bar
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
        } else if !self.wiki_root.is_empty() {
            lines.push(Line::styled(
                format!(" Folder: {}", self.wiki_root),
                Style::default().fg(MUTED),
            ));
        }
        lines.push(Line::raw(""));

        let list_capacity = height.saturating_sub(10).max(1) as usize;
        let scroll_start = if selected >= list_capacity {
            selected + 1 - list_capacity
        } else {
            0
        };
        let max_body = (width as usize).saturating_sub(28).max(20);

        match self.tab {
            MemoryPopupTab::Wiki => {
                let indices = self.filtered_page_indices();
                if indices.is_empty() {
                    lines.push(Line::styled(
                        if self.pages.is_empty() {
                            "   No wiki pages yet. Use `/remember <text>` or `/memory ingest`."
                        } else {
                            "   No wiki pages match your search."
                        },
                        Style::default().fg(MUTED),
                    ));
                } else {
                    for (row_idx, &page_idx) in indices
                        .iter()
                        .enumerate()
                        .skip(scroll_start)
                        .take(list_capacity)
                    {
                        let page = &self.pages[page_idx];
                        let is_sel = row_idx == selected;
                        let scope_tag = if page.is_repo_local {
                            "repo"
                        } else if page.scope == "project" {
                            "project"
                        } else {
                            "wiki"
                        };
                        let label = if page.summary.is_empty() {
                            page.path.clone()
                        } else {
                            format!("{} — {}", page.title, page.summary)
                        };
                        let body = truncate_one_line(&label, max_body);
                        if is_sel {
                            let st = Style::default()
                                .fg(SELECTION_TEXT)
                                .bg(SELECTION_BACKGROUND)
                                .add_modifier(Modifier::BOLD);
                            lines.push(Line::from(vec![
                                Span::styled(" › ", st),
                                Span::styled(format!("[{scope_tag:<7}] "), st),
                                Span::styled(body, st),
                            ]));
                        } else {
                            lines.push(Line::from(vec![
                                Span::raw("   "),
                                Span::styled(
                                    format!("[{scope_tag:<7}] "),
                                    Style::default().fg(BLUE),
                                ),
                                Span::styled(body, Style::default().fg(TEXT)),
                            ]));
                        }
                    }
                }
            }
            MemoryPopupTab::Inbox => {
                let indices = self.filtered_inbox_indices();
                if indices.is_empty() {
                    lines.push(Line::styled(
                        if self.inbox.is_empty() {
                            "   Wiki inbox is empty. Auto-captured notes & subagent drafts appear here."
                        } else {
                            "   No inbox items match your search."
                        },
                        Style::default().fg(MUTED),
                    ));
                } else {
                    for (row_idx, &inbox_idx) in indices
                        .iter()
                        .enumerate()
                        .skip(scroll_start)
                        .take(list_capacity)
                    {
                        let item = &self.inbox[inbox_idx];
                        let is_sel = row_idx == selected;
                        let owner = item
                            .agent_id
                            .as_deref()
                            .map(|a| format!("via {a}"))
                            .unwrap_or_else(|| "main".to_string());
                        let body = truncate_one_line(&item.content, max_body);
                        if is_sel {
                            let st = Style::default()
                                .fg(SELECTION_TEXT)
                                .bg(SELECTION_BACKGROUND)
                                .add_modifier(Modifier::BOLD);
                            lines.push(Line::from(vec![
                                Span::styled(" › ", st),
                                Span::styled(format!("[{owner:<10}] "), st),
                                Span::styled(body, st),
                            ]));
                        } else {
                            lines.push(Line::from(vec![
                                Span::raw("   "),
                                Span::styled(format!("[{owner:<10}] "), Style::default().fg(BLUE)),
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
                        "Past-Chat Recall",
                        self.config.memory_recall,
                        "Inject relevant past interactions via FTS5",
                    ),
                    (
                        "Auto Wiki Capture",
                        self.config.auto_fact_extraction,
                        "Capture durable notes to wiki inbox & auto-compile",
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
                            Span::styled(format!("{name:<20} "), st),
                            Span::styled(*desc, st),
                        ]));
                    } else {
                        let badge_color = if *enabled { ACCENT } else { MUTED };
                        lines.push(Line::from(vec![
                            Span::raw("   "),
                            Span::styled(format!("{badge}  "), Style::default().fg(badge_color)),
                            Span::styled(format!("{name:<20} "), Style::default().fg(TEXT)),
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
            MemoryPopupTab::Wiki => {
                " Tab view · Enter preview · Ctrl+D delete · Ctrl+L lint · Ctrl+O open · Esc close"
            }
            MemoryPopupTab::Inbox => {
                " Tab view · Ctrl+P promote · Ctrl+D discard · Ctrl+O open · Esc close"
            }
            MemoryPopupTab::Skills => {
                " Tab view · ↑/↓ navigate · Ctrl+R reload · Type to search · Esc close"
            }
            MemoryPopupTab::Settings => {
                " Tab view · Space/Enter toggle · Ctrl+O open wiki folder · Esc close"
            }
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
            tab: MemoryPopupTab::Wiki,
            config: MintConfig::default(),
            workspace_dir: PathBuf::from("."),
            wiki_root: "/tmp/wiki".into(),
            pages: vec![WikiPageSummary {
                path: "pages/preferences.md".into(),
                title: "Preferences".into(),
                summary: "Prefers concise Thai responses".into(),
                scope: "user".into(),
                tags: vec!["preference".into()],
                updated_at: "2026-12-23".into(),
                is_repo_local: false,
            }],
            inbox: Vec::new(),
            skills: Vec::new(),
            preview: None,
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
        assert!(rendered.contains("LLM Wiki & Skills"));
        assert!(rendered.contains("Prefers concise Thai responses"));

        // Switch Wiki -> Inbox -> Skills -> Settings
        popup.handle_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
        assert_eq!(popup.tab, MemoryPopupTab::Inbox);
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
        assert!(settings_rendered.contains("Past-Chat Recall"));
        assert!(settings_rendered.contains("Auto Wiki Capture"));

        assert_eq!(
            popup.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)),
            Some(DialogAnswer::Cancel)
        );
    }
}
