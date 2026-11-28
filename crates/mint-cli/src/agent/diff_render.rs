use super::*;

pub(crate) fn diff_stats(diff: &str) -> (usize, usize) {
    let mut additions = 0;
    let mut deletions = 0;
    for line in diff.lines() {
        if line.starts_with("+++ ") || line.starts_with("--- ") {
            continue;
        }
        if line.starts_with('+') {
            additions += 1;
        } else if line.starts_with('-') {
            deletions += 1;
        }
    }
    (additions, deletions)
}

pub(super) fn parse_hunk_header(line: &str) -> Option<(usize, usize)> {
    let trimmed = line.trim();
    if !trimmed.starts_with("@@") {
        return None;
    }
    let parts: Vec<&str> = trimmed.split("@@").collect();
    if parts.len() < 3 {
        return None;
    }
    let header_body = parts[1].trim();
    let mut old_start = 1;
    let mut new_start = 1;

    for token in header_body.split_whitespace() {
        if let Some(num_str) = token.strip_prefix('-') {
            let start_str = num_str.split(',').next().unwrap_or(num_str);
            old_start = start_str.parse().unwrap_or(1);
        } else if let Some(num_str) = token.strip_prefix('+') {
            let start_str = num_str.split(',').next().unwrap_or(num_str);
            new_start = start_str.parse().unwrap_or(1);
        }
    }
    Some((old_start, new_start))
}

/// Compact single-line approval header, e.g. `Update(src/foo.rs) — +3 -1 lines`.
pub(super) fn print_diff_header(action: &str, path: &str, additions: usize, deletions: usize) {
    println!();
    println!(
        "  {BRIGHT}{action}{RESET}({BLUE}{path}{RESET}) {DIM}—{RESET} {GREEN}+{additions}{RESET} {RED}-{deletions}{RESET} {DIM}lines{RESET}"
    );
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DiffLineKind {
    Removed,
    Added,
    Context,
}

fn parse_diff_entries(diff: &str) -> (bool, Vec<(DiffLineKind, usize, &str)>) {
    let mut has_hunks = false;
    let mut entries = Vec::new();
    let mut current_old_line = 1usize;
    let mut current_new_line = 1usize;

    for line in diff.lines() {
        if line.starts_with("@@") {
            has_hunks = true;
            if let Some((old_s, new_s)) = parse_hunk_header(line) {
                current_old_line = old_s;
                current_new_line = new_s;
            }
        } else if line.starts_with("--- ") || line.starts_with("+++ ") {
            // skip raw diff file-header lines
        } else if let Some(content) = line.strip_prefix('-') {
            entries.push((DiffLineKind::Removed, current_old_line, content));
            current_old_line += 1;
        } else if let Some(content) = line.strip_prefix('+') {
            entries.push((DiffLineKind::Added, current_new_line, content));
            current_new_line += 1;
        } else {
            entries.push((DiffLineKind::Context, current_new_line, line));
            current_old_line += 1;
            current_new_line += 1;
        }
    }
    (has_hunks, entries)
}

pub(crate) fn format_colored_diff_lines(diff: &str, term_width: usize) -> Vec<String> {
    let term_width = term_width.max(20);
    let mut out = Vec::new();
    let (_, entries) = parse_diff_entries(diff);

    let push_band = |out: &mut Vec<String>, bg: &str, line_num: usize, content: &str| {
        let line_num_str = format!("{:>5}", line_num);
        let prefix_visible_len = 2 + line_num_str.chars().count() + 1;
        let available_width = term_width.saturating_sub(prefix_visible_len).max(1);
        let blank_line_num = " ".repeat(line_num_str.chars().count());

        for (i, wrapped_line) in markdown::hard_wrap(content, available_width)
            .into_iter()
            .enumerate()
        {
            let line_label = if i == 0 {
                &line_num_str
            } else {
                &blank_line_num
            };
            let content_len = crate::interactive::string_visual_width(&wrapped_line);
            let pad_len = available_width.saturating_sub(content_len);
            out.push(format!(
                "  {DIM}{line_label}{RESET} {bg}{wrapped_line}{}{RESET}",
                " ".repeat(pad_len)
            ));
        }
    };

    for (kind, line_num, content) in entries {
        match kind {
            DiffLineKind::Removed => push_band(&mut out, BG_DEL, line_num, content),
            DiffLineKind::Added => push_band(&mut out, BG_ADD, line_num, content),
            DiffLineKind::Context => {
                let line_num_str = format!("{:>5}", line_num);
                out.push(format!("  {DIM}{line_num_str}{RESET} {content}"));
            }
        }
    }
    out
}

#[cfg(test)]
pub(crate) fn render_diff_to_ratatui_lines(
    diff: &str,
    term_width: usize,
) -> Vec<ratatui::text::Line<'static>> {
    let tokens = crate::terminal_theme::theme_tokens(crate::terminal_theme::TuiTheme::Auto);
    render_diff_to_ratatui_lines_themed(diff, term_width, tokens)
}

pub(crate) fn render_diff_to_ratatui_lines_themed(
    diff: &str,
    term_width: usize,
    tokens: crate::terminal_theme::ThemeTokens,
) -> Vec<ratatui::text::Line<'static>> {
    use ratatui::{
        style::Style,
        text::{Line, Span},
    };

    const UNBOUNDED_WIDTH_THRESHOLD: usize = u16::MAX as usize;
    let wrap_and_pad = term_width < UNBOUNDED_WIDTH_THRESHOLD;
    let term_width = term_width.max(20);
    let (has_hunks, entries) = parse_diff_entries(diff);
    let mut out = Vec::new();

    let push_band = |out: &mut Vec<Line<'static>>,
                     fg: ratatui::style::Color,
                     bg: ratatui::style::Color,
                     sign: char,
                     line_num: usize,
                     content: &str| {
        let num_label = if has_hunks {
            format!("{:>5} ", line_num)
        } else {
            String::new()
        };
        let sign_prefix = format!("{sign} ");
        let prefix_visible_len = 2 + num_label.chars().count() + sign_prefix.chars().count();
        let available_width = term_width.saturating_sub(prefix_visible_len).max(1);
        let blank_num = " ".repeat(num_label.chars().count());

        let wrapped_lines = if wrap_and_pad {
            markdown::hard_wrap(content, available_width)
        } else {
            vec![content.to_owned()]
        };

        for (i, wrapped_line) in wrapped_lines.into_iter().enumerate() {
            let line_label = if i == 0 { &num_label } else { &blank_num };
            let sign_str = if i == 0 { &sign_prefix } else { "  " };
            let content_len = crate::interactive::string_visual_width(&wrapped_line);
            let pad_len = if wrap_and_pad {
                available_width.saturating_sub(content_len)
            } else {
                0
            };
            let mut spans = vec![Span::raw("  ")];
            if !line_label.is_empty() {
                spans.push(Span::styled(
                    line_label.to_owned(),
                    Style::default().fg(tokens.muted).bg(bg),
                ));
            }
            spans.push(Span::styled(
                format!("{sign_str}{wrapped_line}{}", " ".repeat(pad_len)),
                Style::default().fg(fg).bg(bg),
            ));
            out.push(Line::from(spans));
        }
    };

    for (kind, line_num, raw_content) in entries {
        match kind {
            DiffLineKind::Removed => push_band(
                &mut out,
                tokens.removed,
                tokens.removed_background,
                '-',
                line_num,
                raw_content,
            ),
            DiffLineKind::Added => push_band(
                &mut out,
                tokens.added,
                tokens.added_background,
                '+',
                line_num,
                raw_content,
            ),
            DiffLineKind::Context => {
                let content = raw_content.strip_prefix(' ').unwrap_or(raw_content);
                let num_label = if has_hunks {
                    format!("{:>5}   ", line_num)
                } else {
                    "  ".to_owned()
                };
                let prefix_visible_len = 2 + num_label.chars().count();
                let available_width = term_width.saturating_sub(prefix_visible_len).max(1);
                let blank_num = " ".repeat(num_label.chars().count());
                let wrapped_lines = if wrap_and_pad {
                    markdown::hard_wrap(content, available_width)
                } else {
                    vec![content.to_owned()]
                };
                for (i, wrapped_line) in wrapped_lines.into_iter().enumerate() {
                    let label = if i == 0 { &num_label } else { &blank_num };
                    out.push(Line::from(vec![
                        Span::raw("  "),
                        Span::styled(label.to_owned(), Style::default().fg(tokens.muted)),
                        Span::styled(wrapped_line, Style::default().fg(tokens.text)),
                    ]));
                }
            }
        }
    }
    out
}

pub(super) fn print_colored_diff(diff: &str) {
    let (term_width, _) = markdown::terminal_size_or_default();
    for line in format_colored_diff_lines(diff, term_width as usize) {
        println!("{line}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn render_diff_to_ratatui_lines_formats_hunks_at_requested_width() {
        let diff = "@@ -1,2 +1,2 @@\n-old line\n+new line\n context";
        let lines = render_diff_to_ratatui_lines(diff, 60);
        assert_eq!(lines.len(), 3);
    }
}
