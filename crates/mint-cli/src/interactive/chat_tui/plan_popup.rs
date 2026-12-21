//! Dismissible bottom-drawer modal for reviewing an implementation plan in the
//! Full-Screen TUI (`AgentApproval::ExitPlanMode`).
//!
//! Mirrors the 2-tab layout of [`super::skill_popup`]:
//! - **Summary** tab (default): extracted plan title, concise 2-3 line summary,
//!   and quick actions (`Proceed (approve & implement)`, `Inspect full plan`,
//!   `Revise with feedback...`, `Keep plan`).
//! - **Full Plan** tab (`Tab` / `←` / `→`): scrollable Markdown-rendered full
//!   plan with keyboard (`↑/↓`, `j/k`, `PgUp/PgDn`, `Home/End`) and mouse-wheel
//!   scrolling, plus `p` / `Ctrl+Enter` to proceed directly.

use std::cell::{Cell, RefCell};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use unicode_width::UnicodeWidthStr;

use crate::terminal_theme::{
    ACCENT, BLUE, MUTED, SELECTION_BACKGROUND, SELECTION_TEXT, TEXT,
};

use super::dialog::DialogAnswer;

const DEFAULT_PLAN_TITLE: &str = "Implementation Plan";
const SUMMARY_MAX_LINES: usize = 3;
const MAX_SUMMARY_CHARS: usize = 220;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlanPopupTab {
    Summary,
    FullPlan,
}

#[derive(Debug)]
pub(crate) struct PlanPopupState {
    pub title: String,
    pub summary: String,
    pub body: String,
    pub tab: PlanPopupTab,
    pub selected: usize,
    pub scroll: usize,
    max_scroll: Cell<usize>,
    page_size: Cell<usize>,
    cached_lines: RefCell<Option<(u16, Vec<Line<'static>>)>>,
}

impl PlanPopupState {
    pub fn new(plan: &str) -> Self {
        let body = plan.trim().to_string();
        let (title, summary) = extract_plan_title_and_summary(&body);
        Self {
            title,
            summary,
            body,
            tab: PlanPopupTab::Summary,
            selected: 0,
            scroll: 0,
            max_scroll: Cell::new(0),
            page_size: Cell::new(10),
            cached_lines: RefCell::new(None),
        }
    }

    pub fn desired_height(&self, width: u16, max_allowed: u16) -> u16 {
        let inner_width = width.saturating_sub(2).max(20) as usize;
        match self.tab {
            PlanPopupTab::Summary => {
                let summary_lines = if self.summary.is_empty() {
                    0
                } else {
                    wrap_plain_lines(&self.summary, inner_width, SUMMARY_MAX_LINES).len() + 1
                };
                // border(1) + title(1) + tabs(1) + spacer(1) + summary + 4 actions + spacer(1) + footer(1)
                let needed = 10 + summary_lines as u16;
                needed.clamp(11, max_allowed.max(11))
            }
            PlanPopupTab::FullPlan => {
                let rendered_len = self.rendered_plan_lines(width).len() as u16;
                // Reserve chrome (7) + body lines, capped at max_allowed.
                let needed = 7 + rendered_len.max(6);
                needed.min(max_allowed.max(12)).max(12.min(max_allowed))
            }
        }
    }

    pub fn scroll_by(&mut self, delta: i32) -> bool {
        if self.tab != PlanPopupTab::FullPlan {
            return false;
        }
        let max_scroll = self.max_scroll.get();
        let next = if delta < 0 {
            self.scroll.saturating_sub(delta.unsigned_abs() as usize)
        } else {
            self.scroll.saturating_add(delta as usize).min(max_scroll)
        };
        if next != self.scroll {
            self.scroll = next;
            true
        } else {
            false
        }
    }

    /// Returns `Some(DialogAnswer)` when the user finishes:
    /// - `Choice(0)` -> Proceed (approve & implement)
    /// - `Choice(1)` -> Revise with feedback
    /// - `Choice(2)` -> Keep plan (stay in plan mode)
    /// - `Cancel` -> Esc / dismiss (stay in plan mode)
    pub fn handle_key(&mut self, key: KeyEvent) -> Option<DialogAnswer> {
        if key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL) {
            return Some(DialogAnswer::Cancel);
        }
        if key.code == KeyCode::Enter && key.modifiers.contains(KeyModifiers::CONTROL) {
            return Some(DialogAnswer::Choice(0));
        }

        match key.code {
            KeyCode::Tab | KeyCode::BackTab => {
                self.tab = match self.tab {
                    PlanPopupTab::Summary => PlanPopupTab::FullPlan,
                    PlanPopupTab::FullPlan => PlanPopupTab::Summary,
                };
                return None;
            }
            KeyCode::Left => {
                self.tab = PlanPopupTab::Summary;
                return None;
            }
            KeyCode::Right => {
                self.tab = PlanPopupTab::FullPlan;
                return None;
            }
            _ => {}
        }

        match self.tab {
            PlanPopupTab::Summary => match key.code {
                KeyCode::Up | KeyCode::Char('k') => {
                    self.selected = self.selected.saturating_sub(1);
                    None
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    self.selected = (self.selected + 1).min(3);
                    None
                }
                KeyCode::Char('1') => Some(DialogAnswer::Choice(0)),
                KeyCode::Char('2') => {
                    self.tab = PlanPopupTab::FullPlan;
                    None
                }
                KeyCode::Char('3') => Some(DialogAnswer::Choice(1)),
                KeyCode::Char('4') => Some(DialogAnswer::Choice(2)),
                KeyCode::Enter => match self.selected {
                    0 => Some(DialogAnswer::Choice(0)),
                    1 => {
                        self.tab = PlanPopupTab::FullPlan;
                        None
                    }
                    2 => Some(DialogAnswer::Choice(1)),
                    _ => Some(DialogAnswer::Choice(2)),
                },
                KeyCode::Esc => Some(DialogAnswer::Cancel),
                _ => None,
            },
            PlanPopupTab::FullPlan => match key.code {
                KeyCode::Up | KeyCode::Char('k') => {
                    self.scroll = self.scroll.saturating_sub(1);
                    None
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    self.scroll = (self.scroll + 1).min(self.max_scroll.get());
                    None
                }
                KeyCode::PageUp => {
                    let page = self.page_size.get().max(1);
                    self.scroll = self.scroll.saturating_sub(page);
                    None
                }
                KeyCode::PageDown | KeyCode::Char(' ') => {
                    let page = self.page_size.get().max(1);
                    self.scroll = self.scroll.saturating_add(page).min(self.max_scroll.get());
                    None
                }
                KeyCode::Home | KeyCode::Char('g') => {
                    self.scroll = 0;
                    None
                }
                KeyCode::End | KeyCode::Char('G') => {
                    self.scroll = self.max_scroll.get();
                    None
                }
                KeyCode::Char('p') | KeyCode::Char('P') => Some(DialogAnswer::Choice(0)),
                KeyCode::Esc => {
                    self.tab = PlanPopupTab::Summary;
                    None
                }
                _ => None,
            },
        }
    }

    pub fn render_lines(&self, width: u16, height: u16) -> Vec<Line<'static>> {
        let mut lines = Vec::new();
        let inner_width = width.saturating_sub(2).max(20) as usize;

        // Row 1: Plan · <title>  [Plan Review]
        let title_budget = inner_width.saturating_sub(" Plan ·  [Plan Review]".width()).max(12);
        lines.push(Line::from(vec![
            Span::styled(" Plan · ", Style::default().fg(MUTED)),
            Span::styled(
                truncate_one_line(&self.title, title_budget),
                Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
            ),
            Span::raw("  "),
            Span::styled("[Plan Review]", Style::default().fg(BLUE)),
        ]));

        // Row 2: View tab pills
        let body_line_count = self.body.lines().count();
        let full_label = if body_line_count > 0 {
            format!("Full Plan ({body_line_count}L)")
        } else {
            "Full Plan".to_string()
        };
        lines.push(Line::from(vec![
            Span::styled(" View: ", Style::default().fg(MUTED)),
            pill("Summary", self.tab == PlanPopupTab::Summary),
            Span::raw(" "),
            pill(&full_label, self.tab == PlanPopupTab::FullPlan),
        ]));
        lines.push(Line::raw(""));

        match self.tab {
            PlanPopupTab::Summary => {
                if !self.summary.is_empty() {
                    for summary_line in
                        wrap_plain_lines(&self.summary, inner_width, SUMMARY_MAX_LINES)
                    {
                        lines.push(Line::styled(
                            format!(" {summary_line}"),
                            Style::default().fg(TEXT),
                        ));
                    }
                    lines.push(Line::raw(""));
                }

                let actions = [
                    (
                        "Proceed (approve & implement)",
                        "Exit plan mode and start implementing",
                    ),
                    ("Inspect full plan", "Read the full Markdown plan (Tab)"),
                    (
                        "Revise with feedback...",
                        "Tell Mint what to change in this plan",
                    ),
                    ("Keep plan", "Stay in read-only plan mode"),
                ];
                for (idx, (label, desc)) in actions.iter().enumerate() {
                    let is_sel = idx == self.selected;
                    let desc_budget = inner_width.saturating_sub(35);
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
                            Span::styled(format!("{:<30}", label), st),
                        ];
                        if !short_desc.is_empty() {
                            spans.push(Span::styled(format!(" {short_desc} "), st));
                        }
                        lines.push(Line::from(spans));
                    } else {
                        let mut spans = vec![
                            Span::raw("   "),
                            Span::styled(format!("{:<30}", label), Style::default().fg(TEXT)),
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
                    " ↑/↓ choose · Tab read full plan · Enter confirm · Ctrl+Enter proceed · Esc keep",
                    Style::default().fg(MUTED),
                ));
            }
            PlanPopupTab::FullPlan => {
                let rendered = self.rendered_plan_lines(width);
                let total_lines = rendered.len();
                let viewport = (height as usize).saturating_sub(7).max(1);
                let max_scroll = total_lines.saturating_sub(viewport);
                self.max_scroll.set(max_scroll);
                self.page_size.set(viewport);
                let offset = self.scroll.min(max_scroll);

                if rendered.is_empty() {
                    lines.push(Line::styled(
                        " (Empty plan.)",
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
                            " Lines {first}–{last} of {total_lines} ({pct}%) · ↑/↓·PgUp/PgDn scroll · p proceed · Tab/Esc summary"
                        ),
                        Style::default().fg(MUTED),
                    ));
                } else {
                    lines.push(Line::styled(
                        " p proceed · Tab/Esc summary",
                        Style::default().fg(MUTED),
                    ));
                }
            }
        }

        lines
    }

    fn rendered_plan_lines(&self, width: u16) -> Vec<Line<'static>> {
        let render_width = width.saturating_sub(2).max(20);
        if let Some((cached_width, cached_lines)) = self.cached_lines.borrow().as_ref()
            && *cached_width == render_width
        {
            return cached_lines.clone();
        }
        let body = self.body.trim();
        let rendered = if body.is_empty() {
            Vec::new()
        } else {
            let sanitized = crate::agent::sanitize_latex(body);
            crate::agent::render_markdown_to_lines(&sanitized, render_width as usize).0
        };
        *self.cached_lines.borrow_mut() = Some((render_width, rendered.clone()));
        rendered
    }
}

/// Extracts `(title, summary)` from an arbitrary Markdown plan produced by any
/// provider or CLI without requiring a fixed template.
pub(crate) fn extract_plan_title_and_summary(raw_plan: &str) -> (String, String) {
    let body = raw_plan.trim();
    if body.is_empty() {
        return (DEFAULT_PLAN_TITLE.to_string(), String::new());
    }

    let lines: Vec<&str> = body.lines().collect();
    let mut title = DEFAULT_PLAN_TITLE.to_string();
    let mut title_idx: Option<usize> = None;

    for (idx, line) in lines.iter().enumerate() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(rest) = trimmed
            .strip_prefix("### ")
            .or_else(|| trimmed.strip_prefix("## "))
            .or_else(|| trimmed.strip_prefix("# "))
        {
            let cleaned = strip_inline_md(rest.trim_end_matches('#').trim());
            if !cleaned.is_empty() {
                title = cleaned;
                title_idx = Some(idx);
                break;
            }
        }
    }

    let mut summary_parts = Vec::new();
    let mut in_code_fence = false;
    for (idx, line) in lines.iter().enumerate() {
        if Some(idx) == title_idx {
            continue;
        }
        let trimmed = line.trim();
        if trimmed.starts_with("```") {
            in_code_fence = !in_code_fence;
            continue;
        }
        if in_code_fence || trimmed.is_empty() {
            if !summary_parts.is_empty() && trimmed.is_empty() {
                break;
            }
            continue;
        }
        if trimmed.starts_with('#')
            || trimmed.starts_with('|')
            || trimmed.chars().all(|c| matches!(c, '-' | '*' | '_' | ' '))
        {
            if !summary_parts.is_empty() {
                break;
            }
            continue;
        }
        let stripped = trimmed
            .trim_start_matches("> ")
            .trim_start_matches("- ")
            .trim_start_matches("* ")
            .trim_start_matches("+ ");
        let cleaned = strip_inline_md(stripped);
        if cleaned.is_empty() || cleaned.starts_with("[!") {
            continue;
        }
        summary_parts.push(cleaned);
        if summary_parts.join(" ").chars().count() >= MAX_SUMMARY_CHARS {
            break;
        }
    }

    let mut summary = summary_parts.join(" ");
    if summary.chars().count() > MAX_SUMMARY_CHARS {
        summary = summary
            .chars()
            .take(MAX_SUMMARY_CHARS.saturating_sub(1))
            .collect::<String>()
            .trim_end()
            .to_string();
        summary.push('…');
    }

    (title, summary)
}

fn strip_inline_md(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        if ch != '`' && ch != '*' {
            out.push(ch);
        }
    }
    out.trim().to_string()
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

fn truncate_one_line(text: &str, max_width: usize) -> String {
    let single = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if single.width() <= max_width {
        return single;
    }
    if max_width <= 1 {
        return "…".to_string();
    }
    let mut out = String::new();
    let mut w = 0usize;
    for ch in single.chars() {
        let cw = unicode_width::UnicodeWidthChar::width(ch).unwrap_or(0);
        if w + cw + 1 > max_width {
            break;
        }
        out.push(ch);
        w += cw;
    }
    out.push('…');
    out
}

fn wrap_plain_lines(text: &str, width: usize, max_lines: usize) -> Vec<String> {
    if width == 0 || max_lines == 0 {
        return Vec::new();
    }
    let mut out: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut current_w = 0usize;
    for word in text.split_whitespace() {
        let ww = word.width();
        if current.is_empty() {
            current.push_str(word);
            current_w = ww;
        } else if current_w + 1 + ww <= width {
            current.push(' ');
            current.push_str(word);
            current_w += 1 + ww;
        } else {
            out.push(current);
            if out.len() == max_lines {
                if let Some(last) = out.last_mut() {
                    *last = truncate_one_line(last, width.saturating_sub(1))
                        .trim_end_matches('…')
                        .to_string()
                        + "…";
                }
                return out;
            }
            current = word.to_string();
            current_w = ww;
        }
    }
    if !current.is_empty() && out.len() < max_lines {
        out.push(current);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_title_and_summary_from_arbitrary_markdown() {
        let md = "# Implementation Plan: Item 3\n\nEliminate avoidable token spikes in `agy / CLI` mode.\n\n## Steps\n- Step 1";
        let (title, summary) = extract_plan_title_and_summary(md);
        assert_eq!(title, "Implementation Plan: Item 3");
        assert_eq!(summary, "Eliminate avoidable token spikes in agy / CLI mode.");

        let (fallback_title, _) = extract_plan_title_and_summary("Just plain text without heading");
        assert_eq!(fallback_title, "Implementation Plan");
    }

    #[test]
    fn plan_popup_switches_tabs_scrolls_and_returns_actions() {
        let long_plan = (1..=60)
            .map(|i| format!("- Step {i}: detail line"))
            .collect::<Vec<_>>()
            .join("\n");
        let plan = format!("# My Plan\n\nShort overview paragraph.\n\n{long_plan}");
        let mut popup = PlanPopupState::new(&plan);
        assert_eq!(popup.tab, PlanPopupTab::Summary);
        assert_eq!(popup.title, "My Plan");

        // Selecting option 1 ("Inspect full plan") switches to FullPlan tab.
        popup.handle_key(KeyEvent::from(KeyCode::Down));
        assert!(popup.handle_key(KeyEvent::from(KeyCode::Enter)).is_none());
        assert_eq!(popup.tab, PlanPopupTab::FullPlan);

        // Render populates max_scroll and allows scrolling.
        let _ = popup.render_lines(80, 16);
        assert!(popup.scroll_by(3));
        assert_eq!(popup.scroll, 3);

        // Pressing 'p' proceeds directly from FullPlan.
        assert_eq!(
            popup.handle_key(KeyEvent::from(KeyCode::Char('p'))),
            Some(DialogAnswer::Choice(0))
        );

        // Esc from FullPlan returns to Summary, Esc from Summary cancels.
        assert!(popup.handle_key(KeyEvent::from(KeyCode::Esc)).is_none());
        assert_eq!(popup.tab, PlanPopupTab::Summary);
        assert_eq!(
            popup.handle_key(KeyEvent::from(KeyCode::Esc)),
            Some(DialogAnswer::Cancel)
        );
    }
}
