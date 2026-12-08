//! Interactive bottom-drawer popup for `$skill` preview and activation in the Full-Screen TUI.
//!
//! Replaces dumping raw `SKILL.md` files into the chat transcript with a compact,
//! dismissible bottom-drawer modal matching `/models` and `/memory`:
//! - **Summary** tab (default): skill badge, shortened path, frontmatter-free description,
//!   active task preview, and quick actions (`Activate`, `Inspect full SKILL.md`, `Cancel`).
//! - **Instructions** tab (`Tab` / `←` / `→`): scrollable Markdown-rendered `SKILL.md`
//!   body with YAML frontmatter stripped so users can inspect before activating.

use std::cell::{Cell, RefCell};
use std::path::Path;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use mint_core::LearnedSkill;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use unicode_width::UnicodeWidthStr;

use super::dialog::DialogAnswer;
use crate::terminal_theme::{ACCENT, BLUE, MUTED, SELECTION_BACKGROUND, SELECTION_TEXT, TEXT};

const SUMMARY_MAX_LINES: usize = 4;
const ACTION_COUNT: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkillPopupTab {
    Summary,
    Instructions,
}

#[derive(Debug)]
pub(crate) struct SkillPopupState {
    pub skill_name: String,
    pub location_label: String,
    pub display_path: String,
    pub summary: String,
    pub instructions_body: String,
    pub task: Option<String>,
    pub tab: SkillPopupTab,
    pub selected: usize,
    pub instructions_scroll: usize,
    instructions_max_scroll: Cell<usize>,
    instructions_page_size: Cell<usize>,
    cached_instructions: RefCell<Option<(u16, Vec<Line<'static>>)>>,
}

impl SkillPopupState {
    pub fn new(
        skill: LearnedSkill,
        location_label: impl Into<String>,
        task: Option<String>,
        workspace_dir: Option<&Path>,
    ) -> Self {
        let stripped_body = mint_core::skills::strip_skill_frontmatter(&skill.content).to_string();
        let summary = resolve_skill_summary(&skill, &stripped_body);
        let display_path = format_skill_display_path(&skill.source_path, workspace_dir);
        let task = task
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty());

        Self {
            skill_name: skill.name,
            location_label: location_label.into(),
            display_path,
            summary,
            instructions_body: stripped_body,
            task,
            tab: SkillPopupTab::Summary,
            selected: 0,
            instructions_scroll: 0,
            instructions_max_scroll: Cell::new(0),
            instructions_page_size: Cell::new(1),
            cached_instructions: RefCell::new(None),
        }
    }

    pub fn desired_height(&self, width: u16, max_allowed: u16) -> u16 {
        let inner_width = width.saturating_sub(2).max(20) as usize;
        match self.tab {
            SkillPopupTab::Summary => {
                let summary_lines = if self.summary.is_empty() {
                    0
                } else {
                    wrap_plain_lines(&self.summary, inner_width, SUMMARY_MAX_LINES).len() + 1
                };
                let task_lines = if self.task.is_some() { 2 } else { 0 };
                // top border(1) + title(1) + tab bar(1) + spacer(1) + summary + task
                // + actions(3) + spacer(1) + footer(1)
                let total = (9 + summary_lines + task_lines) as u16;
                total.min(max_allowed.max(10))
            }
            SkillPopupTab::Instructions => {
                let body_len = self.rendered_instruction_lines(width).len();
                // top border(1) + title(1) + tab bar(1) + spacer(1) + body + status/spacer(2) + footer(1)
                let total = (7 + body_len.clamp(6, 20)) as u16;
                total.min(max_allowed.max(12))
            }
        }
    }

    pub fn handle_scroll(&mut self, delta: isize) -> bool {
        if self.tab != SkillPopupTab::Instructions {
            return false;
        }
        let max_scroll = self.instructions_max_scroll.get();
        if max_scroll == 0 {
            return false;
        }
        if delta < 0 {
            self.instructions_scroll = self
                .instructions_scroll
                .min(max_scroll)
                .saturating_sub(delta.unsigned_abs());
        } else {
            self.instructions_scroll = self
                .instructions_scroll
                .saturating_add(delta as usize)
                .min(max_scroll);
        }
        true
    }

    pub fn handle_key(&mut self, key: KeyEvent) -> Option<DialogAnswer> {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        if ctrl && matches!(key.code, KeyCode::Char('c') | KeyCode::Char('d')) {
            return Some(DialogAnswer::Cancel);
        }

        match key.code {
            KeyCode::Esc => return Some(DialogAnswer::Cancel),
            KeyCode::Tab | KeyCode::BackTab => {
                self.tab = match self.tab {
                    SkillPopupTab::Summary => SkillPopupTab::Instructions,
                    SkillPopupTab::Instructions => SkillPopupTab::Summary,
                };
                return None;
            }
            KeyCode::Left => {
                self.tab = SkillPopupTab::Summary;
                return None;
            }
            KeyCode::Right => {
                self.tab = SkillPopupTab::Instructions;
                return None;
            }
            _ => {}
        }

        match self.tab {
            SkillPopupTab::Summary => match key.code {
                KeyCode::Up | KeyCode::Char('k') => {
                    self.selected = self.selected.saturating_sub(1);
                    None
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    self.selected = (self.selected + 1).min(ACTION_COUNT - 1);
                    None
                }
                KeyCode::Char('1') | KeyCode::Char('y') | KeyCode::Char('Y') => {
                    Some(DialogAnswer::Choice(0))
                }
                KeyCode::Char('2') | KeyCode::Char('v') | KeyCode::Char('i') => {
                    self.tab = SkillPopupTab::Instructions;
                    None
                }
                KeyCode::Char('3') | KeyCode::Char('n') | KeyCode::Char('N') => {
                    Some(DialogAnswer::Cancel)
                }
                KeyCode::Enter => match self.selected {
                    0 => Some(DialogAnswer::Choice(0)),
                    1 => {
                        self.tab = SkillPopupTab::Instructions;
                        None
                    }
                    _ => Some(DialogAnswer::Cancel),
                },
                _ => None,
            },
            SkillPopupTab::Instructions => {
                let max_scroll = self.instructions_max_scroll.get();
                let page = self.instructions_page_size.get().max(1);
                match key.code {
                    KeyCode::Up | KeyCode::Char('k') => {
                        self.instructions_scroll = self
                            .instructions_scroll
                            .min(max_scroll)
                            .saturating_sub(1);
                        None
                    }
                    KeyCode::Down | KeyCode::Char('j') => {
                        self.instructions_scroll = self
                            .instructions_scroll
                            .saturating_add(1)
                            .min(max_scroll);
                        None
                    }
                    KeyCode::PageUp => {
                        self.instructions_scroll = self
                            .instructions_scroll
                            .min(max_scroll)
                            .saturating_sub(page);
                        None
                    }
                    KeyCode::PageDown => {
                        self.instructions_scroll = self
                            .instructions_scroll
                            .saturating_add(page)
                            .min(max_scroll);
                        None
                    }
                    KeyCode::Home | KeyCode::Char('g') => {
                        self.instructions_scroll = 0;
                        None
                    }
                    KeyCode::End | KeyCode::Char('G') => {
                        self.instructions_scroll = max_scroll;
                        None
                    }
                    KeyCode::Backspace | KeyCode::Char('q') => {
                        self.tab = SkillPopupTab::Summary;
                        None
                    }
                    KeyCode::Enter => Some(DialogAnswer::Choice(0)),
                    _ => None,
                }
            }
        }
    }

    pub fn render_lines(&self, width: u16, height: u16) -> Vec<Line<'static>> {
        let mut lines = Vec::new();
        let inner_width = width.saturating_sub(2).max(20) as usize;

        // Row 1: Skill · <name>  [<location>]  <path>
        let prefix_width = " Skill · ".width()
            + self.skill_name.width()
            + 2
            + self.location_label.width()
            + 2;
        let path_budget = (width as usize).saturating_sub(prefix_width + 3);
        let mut header_spans = vec![
            Span::styled(" Skill · ", Style::default().fg(MUTED)),
            Span::styled(
                self.skill_name.clone(),
                Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
            ),
            Span::raw("  "),
            Span::styled(
                format!("[{}]", self.location_label),
                Style::default().fg(BLUE),
            ),
        ];
        if !self.display_path.is_empty() && path_budget >= 8 {
            header_spans.push(Span::raw("  "));
            header_spans.push(Span::styled(
                truncate_middle(&self.display_path, path_budget),
                Style::default().fg(MUTED),
            ));
        }
        lines.push(Line::from(header_spans));

        // Row 2: View tab pills
        let body_line_count = self.instructions_body.lines().count();
        let inspect_label = if body_line_count > 0 {
            format!("Instructions ({body_line_count}L)")
        } else {
            "Instructions".to_string()
        };
        lines.push(Line::from(vec![
            Span::styled(" View: ", Style::default().fg(MUTED)),
            pill("Summary", self.tab == SkillPopupTab::Summary),
            Span::raw(" "),
            pill(&inspect_label, self.tab == SkillPopupTab::Instructions),
        ]));
        lines.push(Line::raw(""));

        match self.tab {
            SkillPopupTab::Summary => {
                if !self.summary.is_empty() {
                    for summary_line in wrap_plain_lines(&self.summary, inner_width, SUMMARY_MAX_LINES) {
                        lines.push(Line::styled(
                            format!(" {summary_line}"),
                            Style::default().fg(TEXT),
                        ));
                    }
                    lines.push(Line::raw(""));
                }

                if let Some(task) = &self.task {
                    let task_budget = inner_width.saturating_sub(7).max(12);
                    lines.push(Line::from(vec![
                        Span::styled(" Task: ", Style::default().fg(MUTED)),
                        Span::styled(
                            truncate_one_line(task, task_budget),
                            Style::default().fg(TEXT).add_modifier(Modifier::BOLD),
                        ),
                    ]));
                    lines.push(Line::raw(""));
                }

                let actions = [
                    ("Activate skill", "Run this turn with this skill"),
                    ("Inspect full SKILL.md", "Read instructions before activating"),
                    ("Cancel", "Do not activate this skill"),
                ];
                for (idx, (label, desc)) in actions.iter().enumerate() {
                    let is_sel = idx == self.selected;
                    let desc_budget = inner_width.saturating_sub(label.len() + 8);
                    let short_desc = if desc_budget >= 10 {
                        truncate_one_line(desc, desc_budget)
                    } else {
                        String::new()
                    };
                    if is_sel {
                        let st = Style::default()
                            .fg(SELECTION_TEXT)
                            .bg(SELECTION_BACKGROUND)
                            .add_modifier(Modifier::BOLD);
                        let mut spans = vec![
                            Span::styled(" › ", st),
                            Span::styled(format!("{:<24}", label), st),
                        ];
                        if !short_desc.is_empty() {
                            spans.push(Span::styled(format!(" {short_desc} "), st));
                        }
                        lines.push(Line::from(spans));
                    } else {
                        let mut spans = vec![
                            Span::raw("   "),
                            Span::styled(format!("{:<24}", label), Style::default().fg(TEXT)),
                        ];
                        if !short_desc.is_empty() {
                            spans.push(Span::styled(
                                format!(" {short_desc}"),
                                Style::default().fg(MUTED),
                            ));
                        }
                        lines.push(Line::from(spans));
                    }
                }

                lines.push(Line::raw(""));
                lines.push(Line::styled(
                    " ↑/↓ choose · Tab inspect SKILL.md · Enter activate · Esc cancel",
                    Style::default().fg(MUTED),
                ));
            }
            SkillPopupTab::Instructions => {
                let rendered = self.rendered_instruction_lines(width);
                let total_lines = rendered.len();
                // Reserve: border(1) + title(1) + tabs(1) + spacer(1) + scroll/spacer(2) + footer(1)
                let viewport = (height as usize).saturating_sub(7).max(1);
                let max_scroll = total_lines.saturating_sub(viewport);
                self.instructions_max_scroll.set(max_scroll);
                self.instructions_page_size.set(viewport);
                let offset = self.instructions_scroll.min(max_scroll);

                if rendered.is_empty() {
                    lines.push(Line::styled(
                        " (This skill has no additional instructions.)",
                        Style::default().fg(MUTED),
                    ));
                } else {
                    for line in rendered.iter().skip(offset).take(viewport) {
                        let mut padded = line.clone();
                        padded.spans.insert(0, Span::raw(" "));
                        lines.push(padded);
                    }
                }

                lines.push(Line::raw(""));
                if max_scroll > 0 {
                    let first = offset + 1;
                    let last = (offset + viewport).min(total_lines);
                    let pct = ((last * 100) / total_lines.max(1)).min(100);
                    lines.push(Line::styled(
                        format!(
                            " Lines {first}–{last} of {total_lines} ({pct}%) · ↑/↓·PgUp/PgDn scroll · Tab summary · Enter activate · Esc cancel"
                        ),
                        Style::default().fg(MUTED),
                    ));
                } else {
                    lines.push(Line::styled(
                        " Tab summary · Enter activate · Esc cancel",
                        Style::default().fg(MUTED),
                    ));
                }
            }
        }

        lines
    }

    fn rendered_instruction_lines(&self, width: u16) -> Vec<Line<'static>> {
        let render_width = width.saturating_sub(2).max(20);
        if let Some((cached_width, cached_lines)) = self.cached_instructions.borrow().as_ref()
            && *cached_width == render_width
        {
            return cached_lines.clone();
        }
        let body = self.instructions_body.trim();
        let rendered = if body.is_empty() {
            Vec::new()
        } else {
            let sanitized = crate::agent::sanitize_latex(body);
            crate::agent::render_markdown_to_lines(&sanitized, render_width as usize).0
        };
        *self.cached_instructions.borrow_mut() = Some((render_width, rendered.clone()));
        rendered
    }
}

/// Shortens a skill's source path for compact display (relative to workspace or `~/`).
pub(crate) fn format_skill_display_path(source_path: &str, workspace_dir: Option<&Path>) -> String {
    let trimmed = source_path.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let path = Path::new(trimmed);
    if let Some(ws) = workspace_dir {
        if let Ok(rel) = path.strip_prefix(ws) {
            return rel.to_string_lossy().into_owned();
        }
        if let (Ok(canon_path), Ok(canon_ws)) = (path.canonicalize(), ws.canonicalize())
            && let Ok(rel) = canon_path.strip_prefix(&canon_ws)
        {
            return rel.to_string_lossy().into_owned();
        }
    }
    if let Some(home) = dirs::home_dir()
        && let Ok(rel) = path.strip_prefix(&home)
    {
        return format!("~/{}", rel.to_string_lossy());
    }
    trimmed.to_string()
}

pub(crate) fn resolve_skill_summary(skill: &LearnedSkill, stripped_body: &str) -> String {
    if let Some(desc) = skill
        .description
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return mint_core::skills::unescape_yaml_double_quoted(desc);
    }
    if let Some(desc) = mint_core::skills::parse_skill_description(&skill.content)
        && !desc.trim().is_empty()
    {
        return desc.trim().to_string();
    }
    stripped_body
        .lines()
        .map(|l| l.trim().trim_start_matches('#').trim())
        .find(|l| !l.is_empty())
        .unwrap_or("")
        .to_string()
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

fn wrap_plain_lines(text: &str, width: usize, max_lines: usize) -> Vec<String> {
    let single: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if single.is_empty() || max_lines == 0 {
        return Vec::new();
    }
    let wrapped: Vec<String> = textwrap::wrap(&single, width.max(10))
        .into_iter()
        .map(|c| c.into_owned())
        .collect();
    if wrapped.len() <= max_lines {
        return wrapped;
    }
    let mut out = wrapped[..max_lines].to_vec();
    if let Some(last) = out.last_mut() {
        *last = truncate_one_line(last, width.saturating_sub(1).max(8));
        if !last.ends_with('…') {
            last.push('…');
        }
    }
    out
}

fn truncate_one_line(text: &str, max_width: usize) -> String {
    let single: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    super::state::clip_text(&single, max_width)
}

fn truncate_middle(text: &str, max_width: usize) -> String {
    if text.width() <= max_width {
        return text.to_string();
    }
    if max_width <= 4 {
        return truncate_one_line(text, max_width);
    }
    let chars: Vec<char> = text.chars().collect();
    let keep = max_width.saturating_sub(1);
    let left_len = keep / 3;
    let right_len = keep - left_len;
    let prefix: String = chars.iter().take(left_len).collect();
    let suffix: String = chars
        .iter()
        .rev()
        .take(right_len)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    format!("{prefix}…{suffix}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_skill() -> LearnedSkill {
        LearnedSkill {
            id: 0,
            name: "code-review".into(),
            source_path: "/tmp/ws/.agents/skills/code-review/SKILL.md".into(),
            content: "---\nname: code-review\ndescription: \"Review changes or asks to \\\"review since X\\\".\"\n---\n\n# Code Review\n\nCheck standards and spec.\n".into(),
            created_at: String::new(),
            description: Some("Review changes or asks to \\\"review since X\\\".".into()),
            is_workspace: true,
        }
    }

    #[test]
    fn summary_strips_frontmatter_and_activates_on_enter() {
        let mut popup = SkillPopupState::new(
            sample_skill(),
            "Workspace",
            Some("รีวิวโค้ดและ commit ให้หน่อย".into()),
            Some(Path::new("/tmp/ws")),
        );
        assert_eq!(popup.display_path, ".agents/skills/code-review/SKILL.md");
        assert_eq!(
            popup.summary,
            "Review changes or asks to \"review since X\"."
        );
        assert!(!popup.instructions_body.contains("name: code-review"));
        assert!(popup.instructions_body.contains("# Code Review"));

        let rendered = popup.render_lines(90, 16);
        let text: String = rendered
            .iter()
            .map(|l| l.to_string())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(text.contains("code-review"));
        assert!(text.contains("[Workspace]"));
        assert!(text.contains("รีวิวโค้ดและ commit ให้หน่อย"));
        assert!(!text.contains("---"));

        let ans = popup.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert_eq!(ans, Some(DialogAnswer::Choice(0)));
    }

    #[test]
    fn tab_and_inspect_action_switch_to_scrollable_instructions_and_esc_cancels() {
        let mut skill = sample_skill();
        skill.content = format!(
            "---\nname: code-review\ndescription: Short desc\n---\n\n{}",
            (1..=40)
                .map(|i| format!("- Step {i}: inspect module {i}"))
                .collect::<Vec<_>>()
                .join("\n")
        );
        let mut popup = SkillPopupState::new(skill, "Workspace", None, None);

        // Select "Inspect full SKILL.md" (index 1) and press Enter
        assert_eq!(
            popup.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE)),
            None
        );
        assert_eq!(popup.selected, 1);
        assert_eq!(
            popup.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)),
            None
        );
        assert_eq!(popup.tab, SkillPopupTab::Instructions);

        // Render updates max_scroll so PgDn / Down can scroll
        let _ = popup.render_lines(80, 14);
        assert!(popup.instructions_max_scroll.get() > 0);
        popup.handle_key(KeyEvent::new(KeyCode::PageDown, KeyModifiers::NONE));
        assert!(popup.instructions_scroll > 0);

        // Tab switches back to Summary; Esc cancels
        popup.handle_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
        assert_eq!(popup.tab, SkillPopupTab::Summary);
        assert_eq!(
            popup.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)),
            Some(DialogAnswer::Cancel)
        );
    }
}
