//! Compact terminal tool cards, with unmodified input and output for review.
use mint_core::integrations::mcp_result::ToolStatus;
use ratatui::{
    style::{Color, Style},
    text::{Line, Span},
};
use serde_json::Value;
use std::time::{Duration, Instant};
use unicode_width::UnicodeWidthStr;

fn diff_stat_spans(
    additions: usize,
    deletions: usize,
    tokens: crate::terminal_theme::ThemeTokens,
) -> Vec<Span<'static>> {
    let mut spans = Vec::new();
    if additions > 0 {
        spans.push(Span::styled(
            format!("+{additions}"),
            Style::default().fg(tokens.added),
        ));
    }
    if additions > 0 && deletions > 0 {
        spans.push(Span::raw(" "));
    }
    if deletions > 0 {
        spans.push(Span::styled(
            format!("-{deletions}"),
            Style::default().fg(tokens.removed),
        ));
    }
    spans
}

#[derive(Debug)]
pub(super) struct ToolActivity {
    pub entry: usize,
    pub call_id: Option<String>,
    pub action: String,
    pub input: Value,
    pub subagent: Option<String>,
    pub started: Instant,
    pub elapsed: Option<Duration>,
    pub result: Option<String>,
    pub status: Option<ToolStatus>,
    pub diff: Option<String>,
}

impl ToolActivity {
    pub fn running(&self) -> bool {
        self.status.is_none()
    }
    pub fn shell(&self) -> bool {
        matches!(
            self.action.as_str(),
            "run_shell" | "shell_output" | "kill_shell"
        )
    }
    pub fn matches(
        &self,
        call_id: Option<&str>,
        action: &str,
        input: &Value,
        subagent: Option<&str>,
    ) -> bool {
        if let Some(id) = call_id {
            self.call_id.as_deref() == Some(id) && self.subagent.as_deref() == subagent
        } else {
            self.action == action && self.input == *input && self.subagent.as_deref() == subagent
        }
    }
    pub fn finish(&mut self, result: &str, status: Option<ToolStatus>) {
        self.elapsed = Some(self.started.elapsed());
        self.result = Some(result.to_owned());
        self.status = Some(status.unwrap_or_else(|| {
            if result
                .trim_start()
                .to_ascii_lowercase()
                .starts_with("user denied")
            {
                return ToolStatus::Cancelled;
            }
            if result
                .trim_start()
                .to_ascii_lowercase()
                .starts_with("skipped")
            {
                return ToolStatus::Skipped;
            }
            if result.lines().any(|line| {
                line.strip_prefix("exit: ").is_some_and(|code| {
                    let c = code.trim();
                    !matches!(c, "0" | "unknown") && !c.starts_with("running_in_background")
                })
            }) || ["error:", "blocked:", "blocked by hook:"]
                .iter()
                .any(|prefix| result.trim_start().to_ascii_lowercase().starts_with(prefix))
            {
                ToolStatus::Failed
            } else {
                ToolStatus::Success
            }
        }));
    }
    fn semantic_verbs(&self) -> Option<(&'static str, &'static str)> {
        if self.shell() || matches!(self.action.as_str(), "run_command" | "bash") {
            return Some(("Running", "Ran"));
        }
        match self.action.as_str() {
            "read_file" => Some(("Analyzing", "Analyzed")),
            "list_files" | "list_directory" | "list_dir" => Some(("Exploring", "Explored")),
            "edit_file" | "apply_patch" | "apply_code_edits" => Some(("Editing", "Edited")),
            "write_file" | "note_write" => Some(("Creating", "Created")),
            "calculation" | "calculator" => Some(("Calculating", "Calculated")),
            "view_image" => Some(("Viewing", "Viewed")),
            "create_plan" | "update_plan" => Some(("Planning", "Planned")),
            "ask_user" => Some(("Asking", "Asked")),
            "subagent_spawn" => Some(("Started", "Completed")),
            a if a.contains("search") => Some(("Searching", "Searched")),
            _ => None,
        }
    }

    pub fn heading(&self) -> String {
        let elapsed = if self.running() {
            Some(self.started.elapsed())
        } else {
            self.elapsed
        };
        let duration = elapsed
            .map(|elapsed| format!("{:.1}s", elapsed.as_secs_f64()))
            .unwrap_or_else(|| "time unavailable".into());

        let (icon, title) = if let Some((running_verb, past_verb)) = self.semantic_verbs() {
            match self.status {
                None => ("●", format!("{running_verb} · {duration}")),
                Some(ToolStatus::Running) => ("◌", format!("{running_verb} · {duration}")),
                Some(ToolStatus::Success) => ("●", format!("{past_verb} · {duration}")),
                Some(ToolStatus::Failed) => ("●", format!("{past_verb} failed · {duration}")),
                Some(ToolStatus::TimedOut) => ("●", format!("{past_verb} timed out · {duration}")),
                Some(ToolStatus::Cancelled)
                    if self
                        .result
                        .as_deref()
                        .is_some_and(|text| text.starts_with("Interrupted")) =>
                {
                    ("○", format!("{past_verb} interrupted · {duration}"))
                }
                Some(ToolStatus::Cancelled) => ("○", format!("{past_verb} cancelled · {duration}")),
                Some(ToolStatus::Unknown) => ("?", format!("{past_verb} unconfirmed · {duration}")),
                Some(ToolStatus::Skipped) => ("○", format!("{past_verb} skipped · {duration}")),
            }
        } else {
            let name = self.action.replace('_', " ");
            let (icon, status) = match self.status {
                None => ("●", "running"),
                Some(ToolStatus::Success) => ("●", "completed"),
                Some(ToolStatus::Failed) => ("●", "failed"),
                Some(ToolStatus::TimedOut) => ("●", "timed out"),
                Some(ToolStatus::Cancelled)
                    if self
                        .result
                        .as_deref()
                        .is_some_and(|text| text.starts_with("Interrupted")) =>
                {
                    ("○", "interrupted")
                }
                Some(ToolStatus::Cancelled) => ("○", "cancelled"),
                Some(ToolStatus::Running) => ("◌", "running"),
                Some(ToolStatus::Unknown) => ("?", "unconfirmed"),
                Some(ToolStatus::Skipped) => ("○", "skipped"),
            };
            (icon, format!("{name} {status} · {duration}"))
        };

        let mut title = format!("{icon} {title}");
        if let Some(result) = &self.result {
            let codes: Vec<_> = result
                .lines()
                .filter_map(|line| line.strip_prefix("exit: "))
                .collect();
            if !codes.is_empty() {
                title.push_str(&format!(" · exit {}", codes.join(", ")));
            }
        }
        if let Some(agent) = &self.subagent {
            title.push_str(&format!(" · {agent}"));
        }
        title
    }
    pub fn subject(&self) -> String {
        let extract_field = |keys: &[&str]| -> Option<String> {
            for &key in keys {
                if let Some(value) = self.input.get(key).and_then(Value::as_str) {
                    if let Some(line) = value
                        .lines()
                        .find(|l| !l.trim().is_empty() && !mint_core::is_dummy_value(l))
                    {
                        return Some(line.trim().to_owned());
                    }
                }
            }
            if let Some(args) = self.input.get("arguments") {
                if let Some(obj) = args.as_object() {
                    for &key in keys {
                        if let Some(value) = obj.get(key).and_then(Value::as_str) {
                            if let Some(line) = value
                                .lines()
                                .find(|l| !l.trim().is_empty() && !mint_core::is_dummy_value(l))
                            {
                                return Some(line.trim().to_owned());
                            }
                        }
                    }
                }
            }
            None
        };

        if self.action == "subagent_spawn" {
            if let Some(sub) = extract_field(&["subagent", "name"]) {
                return format!("⊙ {sub}");
            }
        }
        if self.shell() {
            if let Some(summary) = extract_field(&["toolSummary", "summary"]) {
                return summary;
            }
            if let Some(cmd) =
                extract_field(&["command", "cmd", "script", "exec", "code", "bash", "sh"])
            {
                return cmd;
            }
        } else if self.action == "ask_user" {
            if let Some(questions) = self.input.get("questions").and_then(Value::as_array) {
                let first_q = questions.iter().find_map(|q| {
                    q.get("question")
                        .or_else(|| q.get("query"))
                        .or_else(|| q.get("title"))
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                });
                if let Some(first) = first_q {
                    if questions.len() > 1 {
                        return format!("{} questions: {first}", questions.len());
                    }
                    return first.to_string();
                }
            }
            if let Some(q) = extract_field(&["query", "question", "title"]) {
                return q;
            }
        } else if matches!(
            self.action.as_str(),
            "web_search" | "search_code" | "knowledge_search"
        ) {
            if let Some(q) = extract_field(&[
                "query",
                "q",
                "keyword",
                "search",
                "prompt",
                "searchTerm",
                "search_term",
            ]) {
                return q;
            }
        } else if matches!(
            self.action.as_str(),
            "read_file" | "write_file" | "edit_file" | "view_image"
        ) {
            if let Some(p) = extract_field(&["path"]) {
                return p;
            }
        } else if self.action == "apply_patch" {
            if let Some(path) = self
                .patch_object()
                .as_ref()
                .and_then(|p| p.get("path"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty() && !mint_core::is_dummy_value(s))
            {
                return path.to_owned();
            }
            if let Some(p) = extract_field(&["path"]) {
                return p;
            }
        } else if matches!(self.action.as_str(), "create_plan" | "update_plan") {
            let summary = extract_field(&["summary", "title"]);
            let steps_count = self
                .input
                .get("steps")
                .and_then(Value::as_array)
                .map(Vec::len)
                .unwrap_or(0);
            let steps_label = if steps_count > 0 {
                Some(format!(
                    "{steps_count} step{}",
                    if steps_count == 1 { "" } else { "s" }
                ))
            } else {
                None
            };
            match (summary, steps_label) {
                (Some(s), Some(steps)) => return format!("{s} ({steps})"),
                (Some(s), None) => return s,
                (None, Some(steps)) => return steps,
                (None, None) => {}
            }
        }

        for key in [
            "description",
            "command",
            "cmd",
            "script",
            "exec",
            "code",
            "bash",
            "sh",
            "path",
            "query",
            "pattern",
            "url",
        ] {
            if let Some(value) = self.input.get(key).and_then(Value::as_str) {
                if let Some(line) = value
                    .lines()
                    .find(|line| !line.trim().is_empty() && !mint_core::is_dummy_value(line))
                {
                    return line.trim().to_owned();
                }
            }
        }
        if let Some(args) = self.input.get("arguments") {
            if let Some(obj) = args.as_object() {
                for key in ["command", "cmd", "script", "exec", "code", "bash", "sh"] {
                    if let Some(value) = obj.get(key).and_then(Value::as_str) {
                        if let Some(line) = value.lines().find(|line| {
                            !line.trim().is_empty() && !mint_core::is_dummy_value(line)
                        }) {
                            return line.trim().to_owned();
                        }
                    }
                }
            }
        }
        String::new()
    }

    pub fn subagent_action_summary(action: &str, input: &Value) -> String {
        if let Some(tool_summary) = input.get("toolSummary").and_then(Value::as_str) {
            let trimmed = tool_summary.trim();
            if !trimmed.is_empty() && !mint_core::is_dummy_value(trimmed) {
                return format!("Running {}", trimmed);
            }
        }
        for key in [
            "description",
            "command",
            "cmd",
            "path",
            "query",
            "pattern",
            "url",
        ] {
            if let Some(val) = input.get(key).and_then(Value::as_str) {
                if let Some(line) = val.lines().find(|l| !l.trim().is_empty()) {
                    let trimmed = line.trim();
                    if trimmed.is_empty() || mint_core::is_dummy_value(trimmed) {
                        continue;
                    }
                    return match key {
                        "command" | "cmd" => format!("Running `{trimmed}`"),
                        "pattern" | "query" => format!("Searching for {trimmed}"),
                        "path" => {
                            if action == "write_file" || action == "note_write" {
                                format!("Created {trimmed}")
                            } else if action == "edit_file"
                                || action == "apply_patch"
                                || action == "apply_code_edits"
                            {
                                format!("Edited {trimmed}")
                            } else {
                                let start = input
                                    .get("startLine")
                                    .or_else(|| input.get("start_line"))
                                    .and_then(Value::as_u64);
                                let end = input
                                    .get("endLine")
                                    .or_else(|| input.get("end_line"))
                                    .and_then(Value::as_u64);
                                match (start, end) {
                                    (Some(s), Some(e)) => format!("Analyzed {trimmed} #L{s}-{e}"),
                                    (Some(s), None) => format!("Analyzed {trimmed} #L{s}"),
                                    _ => format!("Analyzed {trimmed}"),
                                }
                            }
                        }
                        _ => trimmed.to_string(),
                    };
                }
            }
        }
        action.replace('_', " ")
    }
    fn patch_object(&self) -> Option<Value> {
        self.input.get("patch").and_then(|p| {
            if p.is_object() {
                Some(p.clone())
            } else {
                p.as_str()
                    .and_then(|s| serde_json::from_str::<Value>(s).ok())
            }
        })
    }

    pub fn diff_text(&self) -> Option<String> {
        if let Some(diff) = &self.diff
            && !diff.trim().is_empty()
        {
            return Some(diff.clone());
        }
        match self.action.as_str() {
            "apply_patch" | "edit_file" => {
                let patch_val = self.patch_object();
                if let Some(hunks) = patch_val
                    .as_ref()
                    .and_then(|p| p.get("hunks"))
                    .or_else(|| self.input.get("hunks"))
                    .and_then(Value::as_array)
                {
                    let mut out = Vec::new();
                    for hunk in hunks {
                        let old_text = hunk
                            .get("oldText")
                            .or_else(|| hunk.get("old_text"))
                            .and_then(Value::as_str)
                            .unwrap_or("");
                        let new_text = hunk
                            .get("newText")
                            .or_else(|| hunk.get("new_text"))
                            .and_then(Value::as_str)
                            .unwrap_or("");
                        for line in old_text.lines() {
                            out.push(format!("-{line}"));
                        }
                        for line in new_text.lines() {
                            out.push(format!("+{line}"));
                        }
                    }
                    if !out.is_empty() {
                        return Some(out.join("\n"));
                    }
                }
                let old_text = self
                    .input
                    .get("target")
                    .or_else(|| self.input.get("Target"))
                    .or_else(|| self.input.get("TargetContent"))
                    .or_else(|| self.input.get("old_string"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let new_text = self
                    .input
                    .get("replacement")
                    .or_else(|| self.input.get("Replacement"))
                    .or_else(|| self.input.get("ReplacementContent"))
                    .or_else(|| self.input.get("new_string"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let mut out = Vec::new();
                for line in old_text.lines() {
                    out.push(format!("-{line}"));
                }
                for line in new_text.lines() {
                    out.push(format!("+{line}"));
                }
                if out.is_empty() {
                    None
                } else {
                    Some(out.join("\n"))
                }
            }
            "write_file" => {
                let content = self
                    .input
                    .get("fileContent")
                    .or_else(|| self.input.get("file_content"))
                    .and_then(Value::as_str)?;
                let lines: Vec<String> = content.lines().map(|l| format!("+{l}")).collect();
                if lines.is_empty() {
                    None
                } else {
                    Some(lines.join("\n"))
                }
            }
            _ => None,
        }
    }

    #[cfg(test)]
    pub fn lines(&self, width: u16) -> Vec<Line<'static>> {
        let tokens = crate::terminal_theme::theme_tokens(crate::terminal_theme::TuiTheme::Auto);
        self.lines_with_theme(width, tokens)
    }

    pub fn lines_with_theme(
        &self,
        width: u16,
        tokens: crate::terminal_theme::ThemeTokens,
    ) -> Vec<Line<'static>> {
        const MAX_INLINE_DIFF_LINES: usize = 8;
        let output = self
            .result
            .as_ref()
            .map(|result| format!("Output · {} lines · ", result.lines().count()))
            .unwrap_or_default();
        let subject = self.subject();
        let is_command = self
            .input
            .get("command")
            .or_else(|| self.input.get("cmd"))
            .or_else(|| self.input.get("script"))
            .or_else(|| self.input.get("exec"))
            .or_else(|| self.input.get("code"))
            .or_else(|| self.input.get("bash"))
            .or_else(|| self.input.get("sh"))
            .and_then(Value::as_str)
            .is_some()
            || self.shell();
        let mut lines = vec![self.heading_line(width as usize)];
        let is_file_edit = matches!(
            self.action.as_str(),
            "apply_patch" | "write_file" | "edit_file"
        );
        let diff_preview = if is_file_edit && self.status == Some(ToolStatus::Success) {
            self.diff_text()
        } else {
            None
        };

        if let Some(diff) = diff_preview {
            let (additions, deletions) = crate::agent::diff_render::diff_stats(&diff);
            let mut subject_spans = Vec::new();
            if !subject.is_empty() {
                subject_spans.push(Span::styled(
                    clip(&format!("  {subject}"), (width as usize).saturating_sub(14)),
                    Style::default().fg(tokens.text),
                ));
            }
            let stat_spans = diff_stat_spans(additions, deletions, tokens);
            if !stat_spans.is_empty() {
                subject_spans.push(Span::raw("  "));
                subject_spans.extend(stat_spans);
            }
            if !subject_spans.is_empty() {
                lines.push(Line::from(subject_spans));
            }
            let diff_lines = crate::agent::diff_render::render_diff_to_ratatui_lines_themed(
                &diff,
                width as usize,
                tokens,
            );
            let total_diff_lines = diff_lines.len();
            let shown = total_diff_lines.min(MAX_INLINE_DIFF_LINES);
            lines.extend(diff_lines.into_iter().take(shown));
            if total_diff_lines > MAX_INLINE_DIFF_LINES {
                let remaining = total_diff_lines - MAX_INLINE_DIFF_LINES;
                lines.push(Line::from(vec![
                    Span::styled(
                        format!("  ... (+{remaining} more lines · "),
                        Style::default().fg(tokens.muted),
                    ),
                    Span::styled("Ctrl+O details", Style::default().fg(tokens.blue)),
                    Span::styled(")", Style::default().fg(tokens.muted)),
                ]));
            } else {
                lines.push(Line::from(vec![
                    Span::styled(format!("  {output}"), Style::default().fg(tokens.muted)),
                    Span::styled("Ctrl+O details", Style::default().fg(tokens.blue)),
                ]));
            }
            return lines;
        }

        if !subject.is_empty() {
            let color = if is_command {
                crate::terminal_theme::ACCENT
            } else {
                crate::terminal_theme::TEXT
            };
            lines.push(Line::styled(
                clip(&format!("  {}", subject), width as usize),
                Style::default().fg(color),
            ));
        }
        lines.push(Line::from(vec![
            Span::styled(
                format!("  {output}"),
                Style::default().fg(crate::terminal_theme::MUTED),
            ),
            Span::styled(
                "Ctrl+O details",
                Style::default().fg(crate::terminal_theme::BLUE),
            ),
        ]));
        lines
    }
    fn heading_line(&self, width: usize) -> Line<'static> {
        let color = match self.status {
            None => crate::terminal_theme::TEXT,
            Some(ToolStatus::Success) => crate::terminal_theme::ACCENT,
            Some(ToolStatus::Cancelled | ToolStatus::Skipped) => crate::terminal_theme::WARNING,
            _ => Color::Red,
        };
        let heading = clip(&self.heading(), width);
        let icon_end = heading.chars().next().map_or(0, char::len_utf8);
        Line::from(vec![
            Span::styled(heading[..icon_end].to_owned(), Style::default().fg(color)),
            Span::styled(
                heading[icon_end..].to_owned(),
                Style::default().fg(crate::terminal_theme::TEXT),
            ),
        ])
    }
    fn detail_input(&self) -> (bool, String) {
        let command = self
            .input
            .get("command")
            .or_else(|| self.input.get("cmd"))
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty());
        let input = command
            .map(str::to_owned)
            .unwrap_or_else(|| serde_json::to_string_pretty(&self.input).unwrap_or_default());
        (command.is_some(), input)
    }
    #[cfg(test)]
    pub fn detail_lines(&self) -> Vec<Line<'static>> {
        let tokens = crate::terminal_theme::theme_tokens(crate::terminal_theme::TuiTheme::Auto);
        self.detail_lines_with_theme(tokens)
    }

    pub fn detail_lines_with_theme(
        &self,
        tokens: crate::terminal_theme::ThemeTokens,
    ) -> Vec<Line<'static>> {
        use crate::terminal_theme::{ACCENT, BLUE, TEXT};
        let (command, input) = self.detail_input();
        let mut lines = vec![
            self.heading_line(usize::MAX),
            Line::styled(format!("Tool: {}", self.action), Style::default().fg(TEXT)),
            Line::default(),
        ];
        if matches!(
            self.action.as_str(),
            "apply_patch" | "write_file" | "edit_file"
        ) && let Some(diff) = self.diff_text()
        {
            let (additions, deletions) = crate::agent::diff_render::diff_stats(&diff);
            let mut header_spans = vec![Span::styled("Diff", Style::default().fg(tokens.blue))];
            let stat_spans = diff_stat_spans(additions, deletions, tokens);
            if !stat_spans.is_empty() {
                header_spans.push(Span::raw("  "));
                header_spans.extend(stat_spans);
            }
            lines.push(Line::from(header_spans));
            lines.extend(
                crate::agent::diff_render::render_diff_to_ratatui_lines_themed(
                    &diff,
                    usize::MAX,
                    tokens,
                ),
            );
            lines.push(Line::default());
        }
        lines.push(Line::styled(
            if command { "Command" } else { "Input" },
            Style::default().fg(BLUE),
        ));
        lines.extend(input.lines().map(|line| {
            Line::styled(
                line.to_owned(),
                Style::default().fg(if command { ACCENT } else { TEXT }),
            )
        }));
        lines.push(Line::default());
        lines.push(Line::styled("Output", Style::default().fg(BLUE)));
        let result_text = self.result.as_deref().unwrap_or("Waiting for result…");
        if self.action == "web_search"
            && !result_text.starts_with("Web search error:")
            && result_text != "No web search results found."
        {
            for line in result_text.lines() {
                let trimmed = line.trim_start();
                if let Some((num, title)) = trimmed.split_once(". ")
                    && num.parse::<usize>().is_ok()
                {
                    lines.push(Line::from(vec![
                        Span::styled(
                            format!("{num}. "),
                            Style::default()
                                .fg(BLUE)
                                .add_modifier(ratatui::style::Modifier::BOLD),
                        ),
                        Span::styled(
                            title.to_owned(),
                            Style::default()
                                .fg(TEXT)
                                .add_modifier(ratatui::style::Modifier::BOLD),
                        ),
                    ]));
                } else if let Some(url) = trimmed.strip_prefix("URL: ") {
                    lines.push(Line::from(vec![
                        Span::styled(
                            "   URL: ",
                            Style::default().fg(crate::terminal_theme::MUTED),
                        ),
                        Span::styled(url.to_owned(), Style::default().fg(ACCENT)),
                    ]));
                } else if let Some(img) = trimmed.strip_prefix("Image: ") {
                    lines.push(Line::from(vec![
                        Span::styled(
                            "   Image: ",
                            Style::default().fg(crate::terminal_theme::MUTED),
                        ),
                        Span::styled(
                            img.to_owned(),
                            Style::default().fg(crate::terminal_theme::MUTED),
                        ),
                    ]));
                } else if trimmed.is_empty() {
                    lines.push(Line::default());
                } else {
                    lines.push(Line::styled(
                        format!("   {trimmed}"),
                        Style::default().fg(crate::terminal_theme::MUTED),
                    ));
                }
            }
        } else {
            lines.extend(
                result_text
                    .lines()
                    .map(|line| Line::styled(line.to_owned(), Style::default().fg(TEXT))),
            );
        }
        lines
    }
    pub fn details(&self) -> String {
        let (command, input) = self.detail_input();
        format!(
            "{}\nTool: {}\n\n{}\n{}\n\nOutput\n{}",
            self.heading(),
            self.action,
            if command { "Command" } else { "Input" },
            input,
            self.result.as_deref().unwrap_or("Waiting for result…")
        )
    }
}

/// Pinned status: counts plus the newest running calls, independent of transcript scrolling.
pub(super) fn running_lines(tools: &[ToolActivity], width: usize, tick: usize) -> Vec<String> {
    let Some(summary) = running_summary(tools) else {
        return Vec::new();
    };
    let frames = ['⠋', '⠙', '⠹', '⠸', '⠼', '⠴', '⠦', '⠧', '⠇', '⠏'];
    let spinner = frames[tick % frames.len()];
    let mut lines = vec![clip(&format!("● {summary}"), width)];
    let mut running: Vec<_> = tools
        .iter()
        .rev()
        .filter(|tool| tool.running())
        .take(2)
        .collect();
    running.reverse();
    for tool in running {
        let prefix = format!("      {spinner} [{}] ", tool.action);
        let suffix = format!(" ({:.1}s)", tool.started.elapsed().as_secs_f64());
        let available = width.saturating_sub(
            UnicodeWidthStr::width(prefix.as_str()) + UnicodeWidthStr::width(suffix.as_str()),
        );
        let line = format!("{prefix}{}{suffix}", clip(&tool.subject(), available));
        lines.push(clip(&line, width));
    }
    lines
}

pub(super) fn running_summary(tools: &[ToolActivity]) -> Option<String> {
    let shells = tools
        .iter()
        .filter(|tool| tool.running() && tool.shell())
        .count();
    let other = tools
        .iter()
        .filter(|tool| tool.running() && !tool.shell())
        .count();
    let shell_label = format!(
        "{shells} shell command{}",
        if shells == 1 { "" } else { "s" }
    );
    let other_label = format!("{other} tool{}", if other == 1 { "" } else { "s" });
    match (shells, other) {
        (0, 0) => None,
        (_, 0) => Some(format!("Running {shell_label}")),
        (0, _) => Some(format!("Running {other_label}")),
        _ => Some(format!(
            "Running {} tasks · {shell_label} · {other_label}",
            shells + other
        )),
    }
}

fn clip(text: &str, width: usize) -> String {
    super::format::truncate_to_width(text, width)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pinned_running_status_animates_and_clips_commands_without_losing_timer() {
        let mut tool = ToolActivity {
            entry: 0,
            call_id: None,
            action: "run_shell".into(),
            input: serde_json::json!({"command":"x".repeat(300)}),
            subagent: None,
            started: Instant::now() - Duration::from_secs(3),
            elapsed: None,
            result: None,
            status: None,
            diff: None,
        };
        let first = running_lines(std::slice::from_ref(&tool), 60, 0);
        let next = running_lines(std::slice::from_ref(&tool), 60, 1);
        assert!(first[1].contains('⠋'));
        assert!(next[1].contains('⠙'));
        assert!(first[1].ends_with("(3.0s)"));
        assert!(UnicodeWidthStr::width(first[1].as_str()) <= 60);
        tool.finish("exit: 0", None);
        assert!(running_lines(&[tool], 60, 2).is_empty());
    }

    #[test]
    fn blocked_tools_are_failed_instead_of_successful() {
        for result in ["Blocked: pinned server", "Blocked by hook: denied"] {
            let mut tool = ToolActivity {
                entry: 0,
                call_id: None,
                action: "read_file".into(),
                input: serde_json::json!({"path":"example"}),
                subagent: None,
                started: Instant::now(),
                elapsed: None,
                result: None,
                status: None,
                diff: None,
            };
            tool.finish(result, None);
            assert!(matches!(tool.status, Some(ToolStatus::Failed)), "{result}");
            assert_eq!(tool.lines(80)[0].spans[0].style.fg, Some(Color::Red));
        }
    }

    #[test]
    fn denied_shell_command_is_cancelled_and_keeps_the_denial_in_details() {
        let mut tool = ToolActivity {
            entry: 0,
            call_id: None,
            action: "run_shell".into(),
            input: serde_json::json!({"command":"echo example"}),
            subagent: None,
            started: Instant::now(),
            elapsed: None,
            result: None,
            status: None,
            diff: None,
        };
        tool.finish("User denied shell command: echo example", None);
        assert!(matches!(tool.status, Some(ToolStatus::Cancelled)));
        assert!(
            tool.details()
                .contains("User denied shell command: echo example")
        );
    }

    #[test]
    fn command_subject_is_styled_with_accent_color() {
        let tool = ToolActivity {
            entry: 0,
            call_id: None,
            action: "run_shell".into(),
            input: serde_json::json!({"command":"mkdir -p /tmp/test"}),
            subagent: None,
            started: Instant::now(),
            elapsed: None,
            result: None,
            status: None,
            diff: None,
        };
        let lines = tool.lines(80);
        assert_eq!(lines[1].style.fg, Some(crate::terminal_theme::ACCENT));

        let non_command = ToolActivity {
            entry: 0,
            call_id: None,
            action: "read_file".into(),
            input: serde_json::json!({"path":"/tmp/test.png"}),
            subagent: None,
            started: Instant::now(),
            elapsed: None,
            result: None,
            status: None,
            diff: None,
        };
        let non_cmd_lines = non_command.lines(80);
        assert_eq!(non_cmd_lines[1].style.fg, Some(crate::terminal_theme::TEXT));
    }

    #[test]
    fn web_search_detail_lines_format_titles_and_urls_distinctly() {
        let tool = ToolActivity {
            entry: 0,
            call_id: None,
            action: "web_search".into(),
            input: serde_json::json!({"query":"cosplay"}),
            subagent: None,
            started: Instant::now(),
            elapsed: None,
            result: Some("1. Cosplay Site\n   URL: https://example.com/cosplay\n   Image: https://example.com/img.jpg\n   High quality cosplay photos".into()),
            status: Some(ToolStatus::Success),
            diff: None,
        };
        let detail_lines = tool.detail_lines();
        // Title line should have bold styling
        let title_line = detail_lines
            .iter()
            .find(|l| l.to_string().contains("1. Cosplay Site"))
            .expect("title line found");
        assert!(title_line.spans.iter().any(|s| {
            s.style
                .add_modifier
                .contains(ratatui::style::Modifier::BOLD)
        }));
        // URL line should format the URL with ACCENT color
        let url_line = detail_lines
            .iter()
            .find(|l| l.to_string().contains("URL: https://example.com/cosplay"))
            .expect("url line found");
        assert!(
            url_line
                .spans
                .iter()
                .any(|s| s.style.fg == Some(crate::terminal_theme::ACCENT))
        );
    }

    #[test]
    fn detail_input_ignores_empty_command_string_and_shows_input() {
        let tool = ToolActivity {
            entry: 0,
            call_id: None,
            action: "web_search".into(),
            input: serde_json::json!({"command": "", "query": "cosplay"}),
            subagent: None,
            started: Instant::now(),
            elapsed: None,
            result: Some("No web search results found.".into()),
            status: Some(ToolStatus::Success),
            diff: None,
        };
        let (is_command, input) = tool.detail_input();
        assert!(!is_command);
        assert!(input.contains("\"query\": \"cosplay\""));

        let lines = tool.detail_lines();
        assert!(lines.iter().any(|l| l.to_string() == "Input"));
        assert!(!lines.iter().any(|l| l.to_string() == "Command"));
    }

    #[test]
    fn subject_ignores_dummy_null_strings_and_prioritizes_action() {
        let shell_tool = ToolActivity {
            entry: 0,
            call_id: None,
            action: "run_shell".into(),
            input: serde_json::json!({
                "command": "cd /tmp && ls",
                "path": "null",
                "query": "null",
                "name": "null"
            }),
            subagent: None,
            started: Instant::now(),
            elapsed: None,
            result: None,
            status: None,
            diff: None,
        };
        assert_eq!(shell_tool.subject(), "cd /tmp && ls");

        let search_tool = ToolActivity {
            entry: 0,
            call_id: None,
            action: "web_search".into(),
            input: serde_json::json!({
                "query": "Kuuko W",
                "path": "null",
                "command": "null"
            }),
            subagent: None,
            started: Instant::now(),
            elapsed: None,
            result: None,
            status: None,
            diff: None,
        };
        assert_eq!(search_tool.subject(), "Kuuko W");

        let dummy_only = ToolActivity {
            entry: 0,
            call_id: None,
            action: "run_shell".into(),
            input: serde_json::json!({"command": "null"}),
            subagent: None,
            started: Instant::now(),
            elapsed: None,
            result: None,
            status: None,
            diff: None,
        };
        assert_eq!(dummy_only.subject(), "");

        let create_plan_tool = ToolActivity {
            entry: 0,
            call_id: None,
            action: "create_plan".into(),
            input: serde_json::json!({
                "summary": "Fix streaming and plan rendering",
                "steps": [
                    {"title": "Stream native text", "status": "in_progress"},
                    {"title": "Render PlanUpdated", "status": "pending"}
                ]
            }),
            subagent: None,
            started: Instant::now(),
            elapsed: None,
            result: None,
            status: None,
            diff: None,
        };
        assert_eq!(
            create_plan_tool.subject(),
            "Fix streaming and plan rendering (2 steps)"
        );
    }

    #[test]
    fn apply_patch_shows_colored_inline_diff_preview_and_truncation() {
        let tokens = crate::terminal_theme::theme_tokens(crate::terminal_theme::TuiTheme::Dark);
        let tool = ToolActivity {
            entry: 0,
            call_id: None,
            action: "apply_patch".into(),
            input: serde_json::json!({
                "patch": {
                    "path": "style.css",
                    "hunks": [{
                        "oldText": "a\nb\nc\nd\ne",
                        "newText": "1\n2\n3\n4\n5"
                    }]
                }
            }),
            subagent: None,
            started: Instant::now(),
            elapsed: Some(std::time::Duration::from_millis(200)),
            result: Some("[\n  {\n    \"path\": \"style.css\"\n  }\n]".into()),
            status: Some(ToolStatus::Success),
            diff: Some("--- a/style.css\n+++ b/style.css\n@@ -10,5 +10,5 @@\n-a\n-b\n-c\n-d\n-e\n+1\n+2\n+3\n+4\n+5".into()),
        };

        let card_lines = tool.lines_with_theme(80, tokens);
        let rendered: Vec<String> = card_lines.iter().map(|l| l.to_string()).collect();
        assert!(
            rendered
                .iter()
                .any(|l| l.contains("style.css") && l.contains("+5") && l.contains("-5")),
            "expected subject with +5 -5 stats, got: {rendered:#?}"
        );
        assert!(
            rendered
                .iter()
                .any(|l| l.contains("... (+2 more lines · Ctrl+O details)")),
            "expected truncation hint for 10 diff lines, got: {rendered:#?}"
        );
        let removed_line = card_lines
            .iter()
            .find(|l| l.to_string().contains("- a"))
            .expect("removed diff line");
        assert!(
            removed_line
                .spans
                .iter()
                .any(|s| s.style.fg == Some(tokens.removed)
                    && s.style.bg == Some(tokens.removed_background)),
            "expected red diff styling on removed line"
        );
        let added_line = card_lines
            .iter()
            .find(|l| l.to_string().contains("+ 3"))
            .expect("added diff line");
        assert!(
            added_line
                .spans
                .iter()
                .any(|s| s.style.fg == Some(tokens.added)
                    && s.style.bg == Some(tokens.added_background)),
            "expected green diff styling on added line"
        );

        let detail = tool.detail_lines_with_theme(tokens);
        assert!(
            detail
                .iter()
                .any(|l| l.to_string().contains("Diff") && l.to_string().contains("+5")),
            "expected Diff header in detail_lines"
        );
        assert!(
            detail.iter().any(|l| l.to_string().contains("+ 5")),
            "expected full diff in detail_lines"
        );
        assert!(
            rendered.iter().any(|l| l.contains("Edited · ")),
            "expected semantic Edited heading, got: {rendered:#?}"
        );

        let running_create = ToolActivity {
            entry: 0,
            call_id: None,
            action: "write_file".into(),
            input: serde_json::json!({"path": "new.css", "fileContent": "body {}"}),
            subagent: None,
            started: Instant::now(),
            elapsed: None,
            result: None,
            status: None,
            diff: None,
        };
        assert!(running_create.heading().contains("Creating · "));

        let done_create = ToolActivity {
            status: Some(ToolStatus::Success),
            result: Some("[{\"path\":\"new.css\",\"created\":true}]".into()),
            ..running_create
        };
        assert!(done_create.heading().contains("Created · "));

        let subagent_spawn = ToolActivity {
            entry: 0,
            call_id: Some("subagent:Standards & Codebase-Design Reviewer".into()),
            action: "subagent_spawn".into(),
            input: serde_json::json!({
                "subagent": "Standards & Codebase-Design Reviewer",
                "profile": "research",
                "task": "Review changes against AGENTS.md"
            }),
            subagent: None,
            started: Instant::now(),
            elapsed: None,
            result: None,
            status: None,
            diff: None,
        };
        assert!(subagent_spawn.heading().contains("Started · "));
        assert_eq!(
            subagent_spawn.subject(),
            "⊙ Standards & Codebase-Design Reviewer"
        );
        assert_eq!(
            ToolActivity::subagent_action_summary(
                "read_file",
                &serde_json::json!({"path": "AGENTS.md", "startLine": 1, "endLine": 20})
            ),
            "Analyzed AGENTS.md #L1-20"
        );
    }
}
