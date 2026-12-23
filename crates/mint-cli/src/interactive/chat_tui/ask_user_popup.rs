//! Unified Full-Screen TUI `ask_user` popup supporting:
//! 1. Single-question pickers with up to 5 options + inline "Other (type custom answer)..."
//!    (parity with Classic CLI's "Chat about this" and Desktop/Web's custom input box).
//! 2. Multi-question Tabbed Wizard (`[1. Header] [2. Header] ... [Submit]`) with free
//!    Back / Next / Tab / Mouse navigation, live answer preview, and single final Submit.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use mint_core::AskUserQuestion;
use ratatui::layout::{Position, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use serde_json::json;

use super::dialog::DialogAnswer;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AskUserMouseAction {
    SelectTab(usize),
    SelectOption(usize),
    SelectOther,
    SubmitReview,
    CancelReview,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct AskUserClickTarget {
    pub(crate) rect: Rect,
    pub(crate) action: AskUserMouseAction,
}

#[derive(Debug, Clone)]
struct QuestionDraft {
    selected_idx: Option<usize>,
    checked: Vec<bool>,
    custom_text: Vec<char>,
    using_custom: bool,
}

impl QuestionDraft {
    fn new(option_count: usize) -> Self {
        Self {
            selected_idx: None,
            checked: vec![false; option_count],
            custom_text: Vec::new(),
            using_custom: false,
        }
    }

    fn formatted_answer(&self, q: &AskUserQuestion) -> Option<String> {
        let custom: String = self.custom_text.iter().collect();
        let custom_trimmed = custom.trim();
        if q.options.is_empty() {
            return (!custom_trimmed.is_empty()).then(|| custom_trimmed.to_string());
        }
        if q.multi_select {
            let labels: Vec<&str> = q
                .options
                .iter()
                .zip(&self.checked)
                .filter(|(_, c)| **c)
                .map(|(o, _)| o.label.as_str())
                .collect();
            let joined = labels.join(", ");
            match (joined.is_empty(), custom_trimmed.is_empty()) {
                (true, true) => None,
                (true, false) => Some(custom_trimmed.to_string()),
                (false, true) => Some(joined),
                (false, false) => Some(format!("{joined} — {custom_trimmed}")),
            }
        } else if self.using_custom {
            (!custom_trimmed.is_empty()).then(|| custom_trimmed.to_string())
        } else {
            self.selected_idx
                .and_then(|idx| q.options.get(idx))
                .map(|o| o.label.clone())
        }
    }
}

#[derive(Debug)]
pub(crate) struct AskUserPopupState {
    questions: Vec<AskUserQuestion>,
    drafts: Vec<QuestionDraft>,
    active_tab: usize,
    cursor: usize,
    editing_custom: bool,
}

impl AskUserPopupState {
    pub(crate) fn new(questions: Vec<AskUserQuestion>) -> Self {
        let drafts: Vec<QuestionDraft> = questions
            .iter()
            .map(|q| QuestionDraft::new(q.options.len()))
            .collect();
        let first_is_free_text = questions.first().is_some_and(|q| q.options.is_empty());
        Self {
            questions,
            drafts,
            active_tab: 0,
            cursor: 0,
            editing_custom: first_is_free_text,
        }
    }

    fn is_multi_question(&self) -> bool {
        self.questions.len() > 1
    }

    fn review_tab_index(&self) -> usize {
        self.questions.len()
    }

    fn is_review_tab(&self) -> bool {
        self.is_multi_question() && self.active_tab == self.review_tab_index()
    }

    fn total_tabs(&self) -> usize {
        if self.is_multi_question() {
            self.questions.len() + 1
        } else {
            1
        }
    }

    fn switch_tab(&mut self, tab: usize) {
        let clamped = tab.min(self.total_tabs().saturating_sub(1));
        self.active_tab = clamped;
        if self.is_review_tab() {
            self.cursor = 0;
            self.editing_custom = false;
        } else if let Some(q) = self.questions.get(clamped) {
            if q.options.is_empty() {
                self.cursor = 0;
                self.editing_custom = true;
            } else {
                self.editing_custom = false;
                let draft = &self.drafts[clamped];
                if draft.using_custom {
                    self.cursor = q.options.len();
                } else {
                    self.cursor = draft.selected_idx.unwrap_or(0).min(q.options.len());
                }
            }
        }
    }

    fn tab_label(&self, idx: usize) -> String {
        if let Some(q) = self.questions.get(idx) {
            let short = q
                .header
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("Question");
            let clipped: String = short.chars().take(16).collect();
            format!("{}. {clipped}", idx + 1)
        } else {
            "Submit".to_string()
        }
    }

    fn build_final_answer(&self) -> Option<DialogAnswer> {
        if !self.is_multi_question() {
            let q = self.questions.first()?;
            let answer = self.drafts.first()?.formatted_answer(q)?;
            return Some(DialogAnswer::Text(answer));
        }
        let mut any_answered = false;
        let mut pairs = Vec::with_capacity(self.questions.len());
        for (q, draft) in self.questions.iter().zip(&self.drafts) {
            let ans = match draft.formatted_answer(q) {
                Some(a) => {
                    any_answered = true;
                    a
                }
                None => "Declined".to_string(),
            };
            pairs.push(json!({
                "question": q.question,
                "answer": ans,
            }));
        }
        if !any_answered {
            Some(DialogAnswer::Cancel)
        } else {
            Some(DialogAnswer::Text(
                serde_json::to_string(&pairs).unwrap_or_default(),
            ))
        }
    }

    pub(crate) fn desired_height(&self, width: u16, max_allowed: u16) -> u16 {
        let inner_w = width.saturating_sub(4).max(20) as usize;
        let content_lines: usize = if self.is_review_tab() {
            // tabs + blank + title + (2 lines per Q) + blank + Submit/Cancel + hint
            5 + self.questions.len() * 2 + 4
        } else if let Some(q) = self.questions.get(self.active_tab) {
            let tab_lines = if self.is_multi_question() { 2 } else { 0 };
            let q_wrapped = textwrap::wrap(&q.question, inner_w).len().max(1);
            let opt_lines: usize = if q.options.is_empty() {
                2
            } else {
                q.options
                    .iter()
                    .map(|o| 1 + usize::from(o.description.is_some()))
                    .sum::<usize>()
                    + 2 // divider + "Other" row
            };
            tab_lines + 2 + q_wrapped + 1 + opt_lines + 2
        } else {
            8
        };
        (content_lines as u16 + 2).clamp(8, max_allowed)
    }

    pub(crate) fn handle_key(&mut self, key: KeyEvent) -> Option<DialogAnswer> {
        // Tab / Shift+Tab always switch tabs in multi-question mode.
        if self.is_multi_question() {
            if key.code == KeyCode::Tab {
                let next = (self.active_tab + 1) % self.total_tabs();
                self.switch_tab(next);
                return None;
            }
            if key.code == KeyCode::BackTab {
                let prev = if self.active_tab == 0 {
                    self.total_tabs() - 1
                } else {
                    self.active_tab - 1
                };
                self.switch_tab(prev);
                return None;
            }
        }

        if self.is_review_tab() {
            return match key.code {
                KeyCode::Esc => Some(DialogAnswer::Cancel),
                KeyCode::Left => {
                    self.switch_tab(self.active_tab.saturating_sub(1));
                    None
                }
                KeyCode::Up => {
                    self.cursor = self.cursor.saturating_sub(1);
                    None
                }
                KeyCode::Down => {
                    self.cursor = (self.cursor + 1).min(1);
                    None
                }
                KeyCode::Enter => {
                    if self.cursor == 0 {
                        self.build_final_answer()
                    } else {
                        Some(DialogAnswer::Cancel)
                    }
                }
                _ => None,
            };
        }

        let q = self.questions.get(self.active_tab)?.clone();
        let other_idx = q.options.len();

        if self.editing_custom {
            let draft = &mut self.drafts[self.active_tab];
            match key.code {
                KeyCode::Esc => {
                    if q.options.is_empty() {
                        return Some(DialogAnswer::Cancel);
                    }
                    self.editing_custom = false;
                    return None;
                }
                KeyCode::Backspace => {
                    draft.custom_text.pop();
                    return None;
                }
                KeyCode::Enter => {
                    let typed: String = draft.custom_text.iter().collect();
                    let trimmed = typed.trim();
                    if !trimmed.is_empty() {
                        draft.using_custom = true;
                        if !q.multi_select {
                            draft.selected_idx = None;
                        }
                    }
                    if self.is_multi_question() {
                        self.editing_custom = false;
                        self.switch_tab(self.active_tab + 1);
                        return None;
                    }
                    if let Some(ans) = self.build_final_answer() {
                        return Some(ans);
                    }
                    // Empty text on single free-text question -> decline
                    if q.options.is_empty() {
                        return Some(DialogAnswer::Cancel);
                    }
                    self.editing_custom = false;
                    return None;
                }
                KeyCode::Char(c)
                    if !key
                        .modifiers
                        .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
                {
                    draft.custom_text.push(c);
                    return None;
                }
                _ => return None,
            }
        }

        // Not editing custom text — navigating options
        match key.code {
            KeyCode::Esc => Some(DialogAnswer::Cancel),
            KeyCode::Left if self.is_multi_question() => {
                if self.active_tab > 0 {
                    self.switch_tab(self.active_tab - 1);
                }
                None
            }
            KeyCode::Right if self.is_multi_question() => {
                if self.active_tab + 1 < self.total_tabs() {
                    self.switch_tab(self.active_tab + 1);
                }
                None
            }
            KeyCode::Up => {
                self.cursor = self.cursor.saturating_sub(1);
                None
            }
            KeyCode::Down => {
                self.cursor = (self.cursor + 1).min(other_idx);
                None
            }
            KeyCode::Char(' ') if q.multi_select && self.cursor < other_idx => {
                if let Some(flag) = self.drafts[self.active_tab].checked.get_mut(self.cursor) {
                    *flag = !*flag;
                }
                None
            }
            KeyCode::Enter => self.confirm_focused_row(),
            KeyCode::Char(c)
                if c.is_ascii_digit()
                    && !key
                        .modifiers
                        .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
            {
                if let Some(idx) = (c as usize).checked_sub('1' as usize) {
                    if idx < other_idx {
                        self.cursor = idx;
                        if q.multi_select {
                            if let Some(flag) = self.drafts[self.active_tab].checked.get_mut(idx) {
                                *flag = !*flag;
                            }
                            return None;
                        }
                        return self.confirm_focused_row();
                    } else if idx == other_idx {
                        self.cursor = other_idx;
                        self.editing_custom = true;
                        return None;
                    }
                }
                None
            }
            KeyCode::Char(c)
                if !key
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
            {
                // Typing any character drops straight into "Other (type custom answer)"
                self.cursor = other_idx;
                self.editing_custom = true;
                self.drafts[self.active_tab].custom_text.push(c);
                None
            }
            _ => None,
        }
    }

    fn confirm_focused_row(&mut self) -> Option<DialogAnswer> {
        let q = self.questions.get(self.active_tab)?.clone();
        let other_idx = q.options.len();

        if self.cursor == other_idx {
            self.editing_custom = true;
            return None;
        }

        if q.multi_select {
            if self.is_multi_question() {
                self.switch_tab(self.active_tab + 1);
                return None;
            }
            if let Some(ans) = self.build_final_answer() {
                return Some(ans);
            }
            // Nothing checked yet on single-question multi-select -> open custom input
            self.cursor = other_idx;
            self.editing_custom = true;
            return None;
        }

        let draft = &mut self.drafts[self.active_tab];
        draft.selected_idx = Some(self.cursor);
        draft.using_custom = false;
        if self.is_multi_question() {
            self.switch_tab(self.active_tab + 1);
            None
        } else {
            self.build_final_answer()
        }
    }

    pub(crate) fn handle_mouse_click(
        &mut self,
        action: AskUserMouseAction,
    ) -> Option<DialogAnswer> {
        match action {
            AskUserMouseAction::SelectTab(tab) => {
                self.switch_tab(tab);
                None
            }
            AskUserMouseAction::SelectOption(idx) => {
                if self.is_review_tab() {
                    self.switch_tab(idx);
                    return None;
                }
                let q = self.questions.get(self.active_tab)?.clone();
                if idx >= q.options.len() {
                    return None;
                }
                self.editing_custom = false;
                self.cursor = idx;
                if q.multi_select {
                    if let Some(flag) = self.drafts[self.active_tab].checked.get_mut(idx) {
                        *flag = !*flag;
                    }
                    None
                } else {
                    self.confirm_focused_row()
                }
            }
            AskUserMouseAction::SelectOther => {
                if let Some(q) = self.questions.get(self.active_tab) {
                    self.cursor = q.options.len();
                    self.editing_custom = true;
                }
                None
            }
            AskUserMouseAction::SubmitReview => self.build_final_answer(),
            AskUserMouseAction::CancelReview => Some(DialogAnswer::Cancel),
        }
    }

    pub(crate) fn render_lines_with_targets(
        &self,
        origin: Position,
        width: u16,
        _height: u16,
    ) -> (Vec<Line<'static>>, Vec<AskUserClickTarget>) {
        let mut lines: Vec<Line<'static>> = Vec::new();
        let mut targets: Vec<AskUserClickTarget> = Vec::new();
        let inner_w = width.saturating_sub(4).max(20) as usize;

        // 1. Tab bar (multi-question wizard only)
        if self.is_multi_question() {
            let mut spans = vec![Span::raw(" ")];
            let mut x = origin.x.saturating_add(1);
            let y = origin.y;
            for tab in 0..self.total_tabs() {
                let is_active = tab == self.active_tab;
                let is_review = tab == self.review_tab_index();
                let answered = if is_review {
                    false
                } else {
                    self.drafts[tab]
                        .formatted_answer(&self.questions[tab])
                        .is_some()
                };
                let icon = if is_review {
                    "✓ "
                } else if is_active {
                    "▸ "
                } else if answered {
                    "✓ "
                } else {
                    "○ "
                };
                let chip = format!(" {icon}{} ", self.tab_label(tab));
                let chip_w = chip.chars().count() as u16;
                let style = if is_active {
                    Style::default()
                        .fg(crate::terminal_theme::PANEL_BACKGROUND)
                        .bg(crate::terminal_theme::ACCENT)
                        .add_modifier(Modifier::BOLD)
                } else if answered {
                    Style::default()
                        .fg(crate::terminal_theme::ACCENT)
                        .add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(crate::terminal_theme::MUTED)
                };
                spans.push(Span::styled(chip, style));
                targets.push(AskUserClickTarget {
                    rect: Rect::new(x, y, chip_w, 1),
                    action: AskUserMouseAction::SelectTab(tab),
                });
                x = x.saturating_add(chip_w).saturating_add(1);
                spans.push(Span::raw(" "));
            }
            lines.push(Line::from(spans));
            lines.push(Line::raw(""));
        }

        // 2. Review & Submit tab
        if self.is_review_tab() {
            lines.push(Line::styled(
                " Review your answers",
                Style::default()
                    .fg(crate::terminal_theme::BLUE)
                    .add_modifier(Modifier::BOLD),
            ));
            lines.push(Line::raw(""));
            for (idx, (q, draft)) in self.questions.iter().zip(&self.drafts).enumerate() {
                let row_y = origin.y.saturating_add(lines.len() as u16);
                let answer = draft.formatted_answer(q);
                let label = q
                    .header
                    .as_deref()
                    .filter(|h| !h.trim().is_empty())
                    .unwrap_or(&q.question);
                lines.push(Line::from(vec![
                    Span::styled(
                        format!("  {}. {label}: ", idx + 1),
                        Style::default()
                            .fg(crate::terminal_theme::TEXT)
                            .add_modifier(Modifier::BOLD),
                    ),
                    match answer {
                        Some(ans) => {
                            Span::styled(ans, Style::default().fg(crate::terminal_theme::ACCENT))
                        }
                        None => Span::styled(
                            "(skipped — click to answer)",
                            Style::default().fg(crate::terminal_theme::MUTED),
                        ),
                    },
                ]));
                targets.push(AskUserClickTarget {
                    rect: Rect::new(origin.x, row_y, width, 1),
                    action: AskUserMouseAction::SelectOption(idx),
                });
            }
            lines.push(Line::raw(""));

            let submit_y = origin.y.saturating_add(lines.len() as u16);
            let submit_style = if self.cursor == 0 {
                Style::default()
                    .fg(crate::terminal_theme::ACCENT)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(crate::terminal_theme::TEXT)
            };
            lines.push(Line::styled(
                if self.cursor == 0 {
                    " ❯ Submit answers"
                } else {
                    "   Submit answers"
                },
                submit_style,
            ));
            targets.push(AskUserClickTarget {
                rect: Rect::new(origin.x, submit_y, width, 1),
                action: AskUserMouseAction::SubmitReview,
            });

            let cancel_y = origin.y.saturating_add(lines.len() as u16);
            let cancel_style = if self.cursor == 1 {
                Style::default()
                    .fg(crate::terminal_theme::ACCENT)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(crate::terminal_theme::MUTED)
            };
            lines.push(Line::styled(
                if self.cursor == 1 {
                    " ❯ Cancel"
                } else {
                    "   Cancel"
                },
                cancel_style,
            ));
            targets.push(AskUserClickTarget {
                rect: Rect::new(origin.x, cancel_y, width, 1),
                action: AskUserMouseAction::CancelReview,
            });

            lines.push(Line::raw(""));
            lines.push(Line::styled(
                " Enter submit · ←/Shift+Tab back to edit · Click any question to change · Esc cancel",
                Style::default().fg(crate::terminal_theme::MUTED),
            ));
            return (lines, targets);
        }

        // 3. Active question tab
        let Some(q) = self.questions.get(self.active_tab) else {
            return (lines, targets);
        };
        let draft = &self.drafts[self.active_tab];

        let title = q
            .header
            .as_deref()
            .filter(|h| !h.trim().is_empty())
            .unwrap_or("Mint needs your input");
        lines.push(Line::styled(
            format!(" {title}"),
            Style::default()
                .fg(crate::terminal_theme::BLUE)
                .add_modifier(Modifier::BOLD),
        ));
        for wrapped in textwrap::wrap(&q.question, inner_w) {
            lines.push(Line::styled(
                format!(" │ {wrapped}"),
                Style::default().fg(crate::terminal_theme::TEXT),
            ));
        }
        lines.push(Line::raw(""));

        let custom_str: String = draft.custom_text.iter().collect();
        if q.options.is_empty() {
            lines.push(Line::from(vec![
                Span::styled(
                    " > ",
                    Style::default()
                        .fg(crate::terminal_theme::ACCENT)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    format!("{custom_str}▏"),
                    Style::default().fg(crate::terminal_theme::TEXT),
                ),
            ]));
        } else {
            for (idx, opt) in q.options.iter().enumerate() {
                let focused = !self.editing_custom && self.cursor == idx;
                let row_y = origin.y.saturating_add(lines.len() as u16);
                let style = if focused {
                    Style::default()
                        .fg(crate::terminal_theme::ACCENT)
                        .add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(crate::terminal_theme::TEXT)
                };
                let prefix = if focused { " ❯ " } else { "   " };
                let marker = if q.multi_select {
                    if draft.checked.get(idx).copied().unwrap_or(false) {
                        "[✓] "
                    } else {
                        "[ ] "
                    }
                } else if draft.selected_idx == Some(idx) && !draft.using_custom {
                    "● "
                } else {
                    ""
                };
                let mut row_spans = vec![
                    Span::styled(prefix, style),
                    Span::styled(format!("{}) {marker}{}", idx + 1, opt.label), style),
                ];
                if opt.recommended {
                    row_spans.push(Span::raw(" "));
                    row_spans.push(Span::styled(
                        " ★ Recommended ",
                        Style::default()
                            .fg(crate::terminal_theme::PANEL_BACKGROUND)
                            .bg(crate::terminal_theme::ACCENT)
                            .add_modifier(Modifier::BOLD),
                    ));
                }
                lines.push(Line::from(row_spans));
                if let Some(desc) = &opt.description {
                    lines.push(Line::styled(
                        format!("      {desc}"),
                        Style::default().fg(crate::terminal_theme::MUTED),
                    ));
                }
                let row_h = if opt.description.is_some() { 2 } else { 1 };
                targets.push(AskUserClickTarget {
                    rect: Rect::new(origin.x, row_y, width, row_h),
                    action: AskUserMouseAction::SelectOption(idx),
                });
            }

            // "Other (type custom answer)..." row
            let other_idx = q.options.len();
            let other_focused = self.editing_custom || self.cursor == other_idx;
            let other_y = origin.y.saturating_add(lines.len() as u16);
            let other_style = if other_focused {
                Style::default()
                    .fg(crate::terminal_theme::ACCENT)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(crate::terminal_theme::MUTED)
            };
            let other_label = if q.multi_select {
                "Note / custom"
            } else {
                "Other"
            };
            let other_placeholder = if q.multi_select {
                "Add note / custom answer..."
            } else {
                "Other (type custom answer)..."
            };
            if self.editing_custom {
                lines.push(Line::from(vec![
                    Span::styled(" ❯ ", other_style),
                    Span::styled(format!("{}) {other_label}: ", other_idx + 1), other_style),
                    Span::styled(
                        format!("{custom_str}▏"),
                        Style::default().fg(crate::terminal_theme::TEXT),
                    ),
                ]));
            } else if !custom_str.trim().is_empty() {
                lines.push(Line::from(vec![
                    Span::styled(if other_focused { " ❯ " } else { "   " }, other_style),
                    Span::styled(
                        format!("{}) {other_label}: {}", other_idx + 1, custom_str.trim()),
                        other_style,
                    ),
                ]));
            } else {
                lines.push(Line::styled(
                    format!(
                        "{}{}) {other_placeholder}",
                        if other_focused { " ❯ " } else { "   " },
                        other_idx + 1
                    ),
                    other_style,
                ));
            }
            targets.push(AskUserClickTarget {
                rect: Rect::new(origin.x, other_y, width, 1),
                action: AskUserMouseAction::SelectOther,
            });
            if q.multi_select
                && let Some(preview) = draft.formatted_answer(q)
            {
                lines.push(Line::from(vec![
                    Span::styled(
                        "   Selected: ",
                        Style::default().fg(crate::terminal_theme::MUTED),
                    ),
                    Span::styled(
                        preview,
                        Style::default()
                            .fg(crate::terminal_theme::ACCENT)
                            .add_modifier(Modifier::BOLD),
                    ),
                ]));
            }
        }

        lines.push(Line::raw(""));
        let hint = if self.editing_custom {
            if self.is_multi_question() {
                " Type your answer · Enter save & next · Tab switch tab · Esc back to choices"
            } else {
                " Type your answer · Enter submit · Esc back to choices"
            }
        } else if self.is_multi_question() {
            if q.multi_select {
                " Space toggle · Enter next · ←/→ or Tab switch question · Type for custom · Esc cancel"
            } else {
                " ↑/↓ or 1-5 select · ←/→ or Tab switch question · Type for custom · Esc cancel"
            }
        } else if q.multi_select {
            " Space toggle · Enter submit · ↑/↓ navigate · Type for custom · Esc cancel"
        } else {
            " ↑/↓ or 1-5 select · Enter confirm · Type for custom answer · Esc cancel"
        };
        lines.push(Line::styled(
            hint,
            Style::default().fg(crate::terminal_theme::MUTED),
        ));

        (lines, targets)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mint_core::AskUserOption;

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    #[test]
    fn single_question_supports_custom_other_answer_inline() {
        let mut popup = AskUserPopupState::new(vec![AskUserQuestion {
            question: "Pick a layout".into(),
            header: Some("Layout".into()),
            multi_select: false,
            options: vec![
                AskUserOption {
                    label: "Blurred bg".into(),
                    description: None,
                    recommended: true,
                },
                AskUserOption {
                    label: "Top crop".into(),
                    description: None,
                    recommended: false,
                },
            ],
        }]);

        // Verify Recommended badge renders
        let (lines, _) = popup.render_lines_with_targets(Position::new(0, 0), 80, 20);
        let rendered: String = lines
            .iter()
            .map(|l| l.to_string())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(rendered.contains("★ Recommended"));

        // Move down to "Other" (index 2) and press Enter to start typing
        assert_eq!(popup.handle_key(key(KeyCode::Down)), None);
        assert_eq!(popup.handle_key(key(KeyCode::Down)), None);
        assert_eq!(popup.handle_key(key(KeyCode::Enter)), None);
        for ch in "Square 1:1".chars() {
            assert_eq!(popup.handle_key(key(KeyCode::Char(ch))), None);
        }
        assert_eq!(
            popup.handle_key(key(KeyCode::Enter)),
            Some(DialogAnswer::Text("Square 1:1".into()))
        );
    }

    #[test]
    fn multi_select_combines_checked_options_with_extra_note() {
        let mut popup = AskUserPopupState::new(vec![AskUserQuestion {
            question: "Apply to which pages?".into(),
            header: Some("Pages".into()),
            multi_select: true,
            options: vec![
                AskUserOption {
                    label: "Albums".into(),
                    description: None,
                    recommended: true,
                },
                AskUserOption {
                    label: "Home".into(),
                    description: None,
                    recommended: false,
                },
            ],
        }]);

        // Toggle Albums + Home, then move to Note/custom row and type extra note
        assert_eq!(popup.handle_key(key(KeyCode::Char(' '))), None);
        assert_eq!(popup.handle_key(key(KeyCode::Down)), None);
        assert_eq!(popup.handle_key(key(KeyCode::Char(' '))), None);
        assert_eq!(popup.handle_key(key(KeyCode::Down)), None);
        assert_eq!(popup.handle_key(key(KeyCode::Enter)), None);
        for ch in "skip mobile".chars() {
            assert_eq!(popup.handle_key(key(KeyCode::Char(ch))), None);
        }
        assert_eq!(
            popup.handle_key(key(KeyCode::Enter)),
            Some(DialogAnswer::Text("Albums, Home — skip mobile".into()))
        );
    }

    #[test]
    fn multi_question_wizard_supports_back_navigation_edit_and_review_submit() {
        let mut popup = AskUserPopupState::new(vec![
            AskUserQuestion {
                question: "Favorite fruit?".into(),
                header: Some("Fruit".into()),
                multi_select: false,
                options: vec![
                    AskUserOption {
                        label: "Apple".into(),
                        description: None,
                        recommended: false,
                    },
                    AskUserOption {
                        label: "Banana".into(),
                        description: None,
                        recommended: false,
                    },
                ],
            },
            AskUserQuestion {
                question: "Favorite drink?".into(),
                header: Some("Drink".into()),
                multi_select: true,
                options: vec![
                    AskUserOption {
                        label: "Water".into(),
                        description: None,
                        recommended: false,
                    },
                    AskUserOption {
                        label: "Coffee".into(),
                        description: None,
                        recommended: false,
                    },
                ],
            },
        ]);

        // Q1: pick Apple -> auto-advances to Q2
        assert_eq!(popup.handle_key(key(KeyCode::Enter)), None);
        assert_eq!(popup.active_tab, 1);

        // Go BACK to Q1 via Left arrow and change choice to Banana
        assert_eq!(popup.handle_key(key(KeyCode::Left)), None);
        assert_eq!(popup.active_tab, 0);
        assert_eq!(popup.handle_key(key(KeyCode::Down)), None);
        assert_eq!(popup.handle_key(key(KeyCode::Enter)), None);
        assert_eq!(popup.active_tab, 1);

        // Q2 (multi-select): toggle Water & Coffee, then Enter -> advances to Review tab
        assert_eq!(popup.handle_key(key(KeyCode::Char(' '))), None);
        assert_eq!(popup.handle_key(key(KeyCode::Down)), None);
        assert_eq!(popup.handle_key(key(KeyCode::Char(' '))), None);
        assert_eq!(popup.handle_key(key(KeyCode::Enter)), None);
        assert!(popup.is_review_tab());

        // Review tab: Enter submits combined JSON array
        let submitted = popup.handle_key(key(KeyCode::Enter)).unwrap();
        match submitted {
            DialogAnswer::Text(json_str) => {
                let parsed: serde_json::Value = serde_json::from_str(&json_str).unwrap();
                assert_eq!(parsed[0]["question"], "Favorite fruit?");
                assert_eq!(parsed[0]["answer"], "Banana");
                assert_eq!(parsed[1]["question"], "Favorite drink?");
                assert_eq!(parsed[1]["answer"], "Water, Coffee");
            }
            other => panic!("expected DialogAnswer::Text, got {other:?}"),
        }
    }
}
