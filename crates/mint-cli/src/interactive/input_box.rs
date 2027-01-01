use super::*;
use ansi_to_tui::IntoText;

/// Width, in raw characters, available for input text within the box —
/// shared by every function that needs to reason about row layout, so the
/// terminal-width query and margin/prefix math stay in one place.
pub(crate) fn input_content_width() -> usize {
    let (term_width, _) = crate::markdown::terminal_size_or_default();
    let width = term_width as usize;
    let prefix_len = "› ".chars().count();
    width.saturating_sub(2).saturating_sub(prefix_len).max(1)
}
/// Splits `input_chars` into visual rows — breaking both at `row_width`
/// characters (character-count, not visual-width, matching this module's
/// existing horizontal-scroll convention) and at any explicit `\n` the user
/// inserted (Alt+Enter) — and reports which row/column the cursor falls in.
/// A `\n` itself is consumed by the break and never appears in a row's text.
pub(crate) fn wrap_input_into_rows(
    input_chars: &[char],
    row_width: usize,
    cursor_pos: usize,
) -> (Vec<String>, usize, usize) {
    let row_width = row_width.max(1);
    if input_chars.is_empty() {
        return (vec![String::new()], 0, 0);
    }

    let mut rows: Vec<String> = Vec::new();
    let mut row_starts: Vec<usize> = Vec::new();
    let mut row_start = 0usize;
    let mut row_len = 0usize;

    for (i, &c) in input_chars.iter().enumerate() {
        if c == '\n' {
            rows.push(input_chars[row_start..i].iter().collect());
            row_starts.push(row_start);
            row_start = i + 1;
            row_len = 0;
            continue;
        }
        row_len += 1;
        if row_len == row_width {
            rows.push(input_chars[row_start..=i].iter().collect());
            row_starts.push(row_start);
            row_start = i + 1;
            row_len = 0;
        }
    }
    // Only a trailing `\n` should conjure up a fresh empty row after it —
    // reaching exactly `row_width` with no more input left should NOT (matches
    // this box's prior single-row behavior: the cursor just sits at the edge
    // of the full row until another character is actually typed).
    if row_start < input_chars.len() || input_chars[input_chars.len() - 1] == '\n' {
        rows.push(input_chars[row_start..].iter().collect());
        row_starts.push(row_start);
    }

    let cursor_pos = cursor_pos.min(input_chars.len());
    let mut cursor_row = rows.len() - 1;
    for (idx, &start) in row_starts.iter().enumerate() {
        let end = start + rows[idx].chars().count();
        if cursor_pos <= end {
            cursor_row = idx;
            break;
        }
    }
    let cursor_col = cursor_pos - row_starts[cursor_row];

    (rows, cursor_row, cursor_col)
}
/// Visual (1-indexed) terminal column for the cursor within its current row —
/// column 4 is the first content character (columns 1-3 are the leading
/// margin space plus the 2-visual-width `"› "`/`"  "` prefix).
pub(crate) fn cursor_visual_column(
    input_chars: &[char],
    cursor_pos: usize,
    content_width: usize,
) -> usize {
    let (_, _, col) = wrap_input_into_rows(input_chars, content_width, cursor_pos);
    let cursor_pos = cursor_pos.min(input_chars.len());
    let row_start = cursor_pos - col;
    let visual: usize = input_chars[row_start..cursor_pos]
        .iter()
        .copied()
        .map(char_visual_width)
        .sum();
    4 + visual
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MentionCandidate {
    pub label: String,
    pub description: String,
    pub kind: MentionKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MentionKind {
    Context,
    Mcp,
    File,
    Folder,
}

impl MentionKind {
    pub fn badge(&self) -> (&'static str, &'static str) {
        match self {
            MentionKind::Context => ("[Context]", crate::terminal_theme::ANSI_BLUE),
            MentionKind::Mcp => ("[MCP]", "\x1b[32m"),
            MentionKind::File => ("[File]", "\x1b[33m"),
            MentionKind::Folder => ("[Folder]", "\x1b[34m"),
        }
    }
}

pub fn collect_mention_candidates(query: &str, current_dir: &Path) -> Vec<MentionCandidate> {
    collect_mention_candidates_with_recents(query, current_dir, &[])
}

pub fn collect_mention_candidates_with_recents(
    query: &str,
    current_dir: &Path,
    recent_files: &[String],
) -> Vec<MentionCandidate> {
    let prefix = query.strip_prefix('@').unwrap_or(query).to_lowercase();
    let mut candidates = Vec::new();

    // 1. Configured MCP servers (on top)
    if let Ok(servers) = mint_core::list_mcp_servers() {
        for (name, srv) in servers {
            if srv.disabled {
                continue;
            }
            if name.to_lowercase().starts_with(&prefix) || prefix.is_empty() {
                candidates.push(MentionCandidate {
                    label: format!("@{name}"),
                    description: "Restrict this turn to this MCP server".to_string(),
                    kind: MentionKind::Mcp,
                });
            }
        }
    }

    // 2. Builtin contexts (matching GUI's BUILTIN_CONTEXTS in SlashSuggestions.tsx)
    let builtins = [
        ("@workspace", "Include workspace path & context"),
        ("@file", "Reference workspace file"),
        ("@docs", "Include documentation context"),
        ("@memory", "Include long-term memory store"),
    ];
    for (label, desc) in builtins {
        if label
            .strip_prefix('@')
            .unwrap()
            .to_lowercase()
            .starts_with(&prefix)
            || prefix.is_empty()
        {
            candidates.push(MentionCandidate {
                label: label.to_string(),
                description: desc.to_string(),
                kind: MentionKind::Context,
            });
        }
    }

    // 3. Recently modified/written session files (prioritized)
    let mut auto_recents = Vec::new();
    let effective_recents: &[String] = if !recent_files.is_empty() {
        recent_files
    } else {
        if let Ok(changes) = mint_core::git::diff::read_workspace_git_diff(current_dir) {
            for c in changes {
                auto_recents.push(c.path);
            }
        }
        &auto_recents
    };

    let mut seen_recents = std::collections::HashSet::new();
    for file in effective_recents {
        let clean = file.trim_start_matches('@').trim();
        if clean.is_empty() {
            continue;
        }
        let file_name = std::path::Path::new(clean)
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| clean.to_string());
        if file_name.to_lowercase().starts_with(&prefix)
            || clean.to_lowercase().starts_with(&prefix)
            || prefix.is_empty()
        {
            seen_recents.insert(file_name.clone());
            candidates.push(MentionCandidate {
                label: format!("@{file_name}"),
                description: "Recently edited in this session".into(),
                kind: MentionKind::File,
            });
        }
    }

    // 4. Workspace files and folders
    if let Ok(entries) = std::fs::read_dir(current_dir) {
        let mut file_entries = Vec::new();
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with('.')
                || name == "target"
                || name == "node_modules"
                || name == "dist"
                || name == "build"
                || seen_recents.contains(&name)
            {
                continue;
            }
            let is_dir = entry.file_type().map(|ft| ft.is_dir()).unwrap_or(false);
            if name.to_lowercase().starts_with(&prefix) || prefix.is_empty() {
                file_entries.push((name, is_dir));
            }
        }
        file_entries.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        for (name, is_dir) in file_entries.into_iter().take(20) {
            let (label, kind) = if is_dir {
                (format!("@{name}/"), MentionKind::Folder)
            } else {
                (format!("@{name}"), MentionKind::File)
            };
            candidates.push(MentionCandidate {
                label,
                description: if is_dir {
                    "Workspace directory".into()
                } else {
                    "Workspace file".into()
                },
                kind,
            });
        }
    }

    candidates
}

/// Builds the input box's full content as ANSI-formatted lines (composer
/// blank/input rows/blank/status/suggestions) plus where within those lines
/// the terminal's cursor should sit — everything one `ratatui` draw call
/// needs, computed without touching the screen so it's cheap to call on
/// every keystroke. Pure/testable by design: the old implementation
/// interleaved this math with `println!`s, which is why it used to need a
/// second pass (`position_input_cursor`) to re-derive the cursor's on-screen
/// position from "how many lines did I just print" — `ratatui`'s
/// `Frame::set_cursor_position` takes an (x, y) directly, so this can just
/// hand that over instead of recomputing it via up/down ANSI motion.
/// `pub(crate)`, not private: also reused by `agent::compose_queue_box` /
/// `agent::render_live_status`, which share this function's leading-space-
/// plus-prefix row layout (see `cursor_visual_column`'s doc) even though
/// they draw their own thin-divider box rather than calling this directly —
/// keeping both boxes on one style (see below) means whichever one is on
/// screen doesn't visually jump when the other replaces it.
///
/// Styled as a thin divider line plus plain (no filled background) text
/// rows — deliberately not a solid composer-background bar, to match the
/// queueing box `agent::render_live_status` pins under the live region
/// mid-turn (`agent::compose_queue_box`): the two boxes trade places at the
/// start/end of every turn, so keeping them visually identical avoids the
/// box appearing to "flip styles" right when a turn starts or ends.
pub(crate) fn compose_input_box(
    input_chars: &[char],
    cursor_pos: usize,
    placeholder: &str,
    model: &str,
    path_str: &str,
    tab_base_input: Option<&str>,
    tab_index: Option<usize>,
    current_dir: &Path,
    mode: TurnMode,
) -> (Vec<String>, u16, u16) {
    let (term_width, _) = crate::markdown::terminal_size_or_default();
    let width = term_width as usize;
    let prefix = "› ";
    let cont_prefix = "  ";
    let content_max_len = input_content_width();

    let mut lines: Vec<String> = Vec::new();
    lines.push(format!(
        "{DIM}{}{RESET}",
        "─".repeat(width.saturating_sub(2))
    ));

    let (cursor_row_idx, cursor_col);
    if input_chars.is_empty() {
        cursor_row_idx = 0;
        cursor_col = 0;
        lines.push(format!(
            " \x1b[1m{MINT}{prefix}{RESET}{DIM}{}{RESET}",
            placeholder
        ));
    } else {
        let (rows, c_row, c_col) = wrap_input_into_rows(input_chars, content_max_len, cursor_pos);
        cursor_row_idx = c_row;
        cursor_col = c_col;
        for (i, row) in rows.iter().enumerate() {
            let row_prefix = if i == 0 { prefix } else { cont_prefix };
            let display_row = format_placeholders(row);
            lines.push(format!(
                " \x1b[1m{MINT}{}{RESET}{}",
                row_prefix, display_row
            ));
        }
    }
    let _ = cursor_col; // visual column is derived below via `cursor_visual_column`

    lines.push(format!(
        "{DIM}{}{RESET}",
        "─".repeat(width.saturating_sub(2))
    ));

    // What runs without asking stays visible at a glance.
    let mode_label = mode.label();
    let yellow = crate::terminal_theme::ANSI_WARNING;
    let agent_str = format!(" {yellow}{mode_label}{RESET} {MINT}{}{RESET}", model);
    // Background shell jobs (run_shell(background: true)) still running —
    // shown so they're never invisible between the start and finish notice.
    let bg_running = mint_core::bg_shell::running_count_for(current_dir);
    let jobs_prefix = if bg_running > 0 {
        format!(
            "{bg_running} background terminal{} · /shells · ",
            if bg_running == 1 { "" } else { "s" }
        )
    } else {
        String::new()
    };
    // A `\0`-prefixed path_str is a status override (e.g. history browsing),
    // rendered as-is instead of the usual "path: ..." label.
    let agent_visible_len = format!(" {mode_label} ").chars().count() + model.chars().count();
    let path_max = width.saturating_sub(agent_visible_len + jobs_prefix.chars().count() + 2);
    let (path_rest, path_visible_len) = match path_str.strip_prefix('\0') {
        Some(status) => (format!("{DIM}{status}{RESET}"), status.chars().count()),
        None => {
            let segments = crate::interactive::footer_workspace_segments(path_str, path_max);
            let len = segments.iter().map(|(text, _)| text.chars().count()).sum();
            (
                crate::interactive::footer_workspace_ansi(path_str, path_max),
                len,
            )
        }
    };
    let path_visible_len: usize = jobs_prefix.chars().count() + path_visible_len;

    let status_pad_len = width
        .saturating_sub(1)
        .saturating_sub(agent_visible_len + path_visible_len);
    let status_padding = " ".repeat(status_pad_len);

    // The job-count prefix gets its own BLUE so it stands out from the DIM
    // path text next to it, instead of blending into the status line.
    let colored_jobs_prefix = if bg_running > 0 {
        format!("{BLUE}{jobs_prefix}{RESET}")
    } else {
        String::new()
    };

    if bg_running > 0 && agent_visible_len + path_visible_len >= width {
        lines.push(format!(
            "{BLUE}{bg_running} terminal{} · /shells{RESET} {yellow}{mode_label}{RESET}",
            if bg_running == 1 { "" } else { "s" }
        ));
    } else {
        lines.push(format!(
            "{}{}{}{}",
            agent_str, status_padding, colored_jobs_prefix, path_rest
        ));
    }

    // Compute and append suggestions
    let raw_input: String = input_chars.iter().collect();
    let search_query = tab_base_input.unwrap_or(&raw_input);
    if search_query.starts_with('/') {
        let matches: Vec<_> = SLASH_COMMANDS
            .iter()
            .filter(|c| c.token.starts_with(search_query))
            .collect();

        if !matches.is_empty() {
            let total_pages = matches.len().div_ceil(5);
            let highlight_idx = tab_index.map(|idx| idx % matches.len());
            let selected_idx = highlight_idx.unwrap_or(0);
            let current_page = selected_idx / 5;
            let s_start_idx = current_page * 5;
            let s_end_idx = std::cmp::min(s_start_idx + 5, matches.len());

            lines.push(String::new());
            lines.push(format!(
                " {BLUE}Suggestions ({}/{}){RESET}",
                current_page + 1,
                total_pages
            ));
            for i in s_start_idx..s_end_idx {
                let (cmd, desc) = (matches[i].token.as_str(), matches[i].description.as_str());
                if Some(i) == highlight_idx {
                    lines.push(format!(
                        "  {BLUE}▶ {:<16}{RESET} {DIM}- {}{RESET}",
                        cmd, desc
                    ));
                } else {
                    lines.push(format!("    {DIM}{:<16} - {}{RESET}", cmd, desc));
                }
            }
        }
    } else if search_query.starts_with('$') {
        // Parse skill name (excluding arguments)
        let skill_query = search_query
            .split_whitespace()
            .next()
            .unwrap_or(search_query);
        let prefix = &skill_query[1..].to_lowercase();
        let skills = load_all_available_skills(current_dir);
        let matches: Vec<_> = skills
            .iter()
            .filter(|skill| skill.name.to_lowercase().starts_with(prefix))
            .collect();

        if !matches.is_empty() {
            let total_pages = matches.len().div_ceil(5);
            let highlight_idx = tab_index.map(|idx| idx % matches.len());
            let selected_idx = highlight_idx.unwrap_or(0);
            let current_page = selected_idx / 5;
            let s_start_idx = current_page * 5;
            let s_end_idx = std::cmp::min(s_start_idx + 5, matches.len());

            lines.push(String::new());
            lines.push(format!(
                " {BLUE}Suggestions ({}/{}){RESET}",
                current_page + 1,
                total_pages
            ));
            for i in s_start_idx..s_end_idx {
                let skill = matches[i];
                let desc = skill
                    .description
                    .as_deref()
                    .unwrap_or("No description provided");
                let max_desc_len = width.saturating_sub(35);
                let truncated_desc = if desc.chars().count() > max_desc_len {
                    let mut s: String = desc.chars().take(max_desc_len.saturating_sub(3)).collect();
                    s.push_str("...");
                    s
                } else {
                    desc.to_string()
                };

                if Some(i) == highlight_idx {
                    lines.push(format!(
                        "  {BLUE}▶ ${:<20}{RESET} {MINT}[Skill]{RESET} {DIM}{}{RESET}",
                        skill.name, truncated_desc
                    ));
                } else {
                    lines.push(format!(
                        "    {DIM}${:<20} [Skill] {}{RESET}",
                        skill.name, truncated_desc
                    ));
                }
            }
        }
    } else if let Some(ref mention_word) = {
        let prefix_chars = &input_chars[..cursor_pos.min(input_chars.len())];
        let word_start = prefix_chars
            .iter()
            .rposition(|&c| c.is_whitespace())
            .map(|i| i + 1)
            .unwrap_or(0);
        let word: String = prefix_chars[word_start..].iter().collect();
        if word.starts_with('@') {
            Some(word)
        } else if search_query.starts_with('@') {
            Some(search_query.to_string())
        } else {
            None
        }
    } {
        let query_part = mention_word
            .split_whitespace()
            .next()
            .unwrap_or(mention_word);
        let matches = collect_mention_candidates(query_part, current_dir);

        if !matches.is_empty() {
            let total_pages = matches.len().div_ceil(5);
            let highlight_idx = tab_index.map(|idx| idx % matches.len());
            let selected_idx = highlight_idx.unwrap_or(0);
            let current_page = selected_idx / 5;
            let s_start_idx = current_page * 5;
            let s_end_idx = std::cmp::min(s_start_idx + 5, matches.len());

            lines.push(String::new());
            lines.push(format!(
                " {BLUE}Suggestions ({}/{}){RESET}",
                current_page + 1,
                total_pages
            ));
            for i in s_start_idx..s_end_idx {
                let candidate = &matches[i];
                let (badge, badge_color) = candidate.kind.badge();
                if Some(i) == highlight_idx {
                    lines.push(format!(
                        "  {BLUE}▶ {:<24}{RESET} {badge_color}{:<9}{RESET} {DIM}{}{RESET}",
                        candidate.label, badge, candidate.description
                    ));
                } else {
                    lines.push(format!(
                        "    {DIM}{:<24} {:<9} {}{RESET}",
                        candidate.label, badge, candidate.description
                    ));
                }
            }
        }
    }

    // Row 0 is the leading composer-background blank line, so input rows
    // start at y=1; `cursor_visual_column` already returns a 1-indexed
    // absolute column (it's what the old `\x1b[{}G` code used directly), so
    // subtracting 1 gives `ratatui`'s 0-indexed x.
    let cursor_y = 1 + cursor_row_idx as u16;
    let cursor_x =
        (cursor_visual_column(input_chars, cursor_pos, content_max_len) as u16).saturating_sub(1);

    (lines, cursor_x, cursor_y)
}

/// Start index of the word at or before `pos` — skips a run of whitespace
/// immediately left of the cursor first, then the word itself. Matches
/// readline's `backward-word` / `unix-word-rubout`.
fn prev_word_boundary(chars: &[char], pos: usize) -> usize {
    let mut i = pos.min(chars.len());
    while i > 0 && chars[i - 1].is_whitespace() {
        i -= 1;
    }
    while i > 0 && !chars[i - 1].is_whitespace() {
        i -= 1;
    }
    i
}

/// Index just past the end of the word at or after `pos` — skips whitespace
/// then the word. Matches readline's `forward-word`.
fn next_word_boundary(chars: &[char], pos: usize) -> usize {
    let len = chars.len();
    let mut i = pos.min(len);
    while i < len && chars[i].is_whitespace() {
        i += 1;
    }
    while i < len && !chars[i].is_whitespace() {
        i += 1;
    }
    i
}

pub fn read_line_interactive(
    _provider: &str,
    model: &str,
    path_str: &str,
    current_dir: &Path,
    history: &[String],
    jobs: &BackgroundJobs,
    mode: &std::cell::Cell<TurnMode>,
    initial_text: &str,
) -> Result<Option<InteractiveInput>> {
    use crossterm::event::{self, Event, KeyCode};
    use crossterm::terminal::{disable_raw_mode, enable_raw_mode};
    use crossterm::tty::IsTty;

    if !io::stdout().is_tty() || !io::stdin().is_tty() {
        let mut input = String::new();
        io::stdin().read_line(&mut input)?;
        let trimmed = input.trim().to_owned();
        if trimmed.is_empty() {
            return Ok(None);
        }
        return Ok(Some(InteractiveInput {
            text: trimmed,
            pasted_image: None,
            switch_mode: false,
        }));
    }

    // Seeded from `initial_text` so a draft the user was still typing when the
    // previous agent turn ended (see `run_code_agent_with_saved_image`'s
    // `draft_out`) reappears here instead of being silently dropped.
    let mut input_chars: Vec<char> = initial_text.chars().collect();
    let mut cursor_pos = input_chars.len();
    let placeholder = "Ask anything...";
    let mut ctrl_d_pressed = false;
    let mut ctrl_c_pressed = false;
    let mut pasted_images = PastedImages::default();
    let mut paste_contents: Vec<(String, String)> = Vec::new();
    let mut last_paste_time: Option<std::time::Instant> = None;

    // Track tab autocomplete state
    let mut tab_base_input: Option<String> = None;
    let mut tab_index: Option<usize> = None;

    // Track input-history browsing state (Up/Down over previously submitted lines).
    // `history_index` counts back from the most recent entry: Some(0) is the
    // newest, Some(len-1) the oldest. `tab_base_input` (above) doubles as the
    // saved in-progress draft to restore when navigating back past the newest entry.
    let mut history_index: Option<usize> = None;

    // The box's own `ratatui` inline terminal — lives only for this one call
    // (unlike `agent.rs`'s `InlineTui`, which is shared across a whole agent
    // turn), so it's just a local here rather than a struct field. Safe to
    // reconstruct on every height change (unlike the agent-turn code): this
    // never calls `insert_before`, which is what made repeated reconstruction
    // dangerous there — see the TUI migration plan's Phase 2 notes.
    //
    // Held in a `RefCell` (not plain locals) so both closures below can each
    // borrow it independently — two separate `FnMut` closures can't each
    // hold their own `&mut` to the same locals at once, but they can each
    // `borrow_mut()` the same `RefCell` at different times.
    type BoxTerminal = ratatui::Terminal<ratatui::backend::CrosstermBackend<io::Stdout>>;
    let tui_state: std::cell::RefCell<(Option<BoxTerminal>, u16)> =
        std::cell::RefCell::new((None, 0));

    // Shadows the free functions of the same name for the rest of this call,
    // so every existing `redraw_input_box(...)`/`clear_input_box(...)` call
    // site below keeps working unchanged — only what happens inside changed.
    let redraw_input_box = |input_chars: &[char],
                            cursor_pos: usize,
                            placeholder: &str,
                            model: &str,
                            path_str: &str,
                            tab_base_input: Option<&str>,
                            tab_index: Option<usize>,
                            current_dir: &Path,
                            _cursor_row: &mut usize| {
        let (lines, cursor_x, cursor_y) = compose_input_box(
            input_chars,
            cursor_pos,
            placeholder,
            model,
            path_str,
            tab_base_input,
            tab_index,
            current_dir,
            mode.get(),
        );
        let desired_height = lines.len() as u16;
        let mut state = tui_state.borrow_mut();
        let (terminal, viewport_height) = &mut *state;
        if terminal.is_none() || *viewport_height != desired_height {
            if let Some(mut old) = terminal.take() {
                let _ = old.clear();
            }
            let backend = ratatui::backend::CrosstermBackend::new(io::stdout());
            if let Ok(new_terminal) = agent::with_raw_mode_for_cursor_query(move || {
                ratatui::Terminal::with_options(
                    backend,
                    ratatui::TerminalOptions {
                        viewport: ratatui::Viewport::Inline(desired_height),
                    },
                )
            }) {
                *terminal = Some(new_terminal);
                *viewport_height = desired_height;
            }
        }
        if let Some(t) = terminal.as_mut()
            && let Ok(text) = lines.join("\n").into_text()
        {
            let _ = agent::with_raw_mode_for_cursor_query(|| {
                t.draw(|frame| {
                    let area = frame.area();
                    frame.render_widget(ratatui::widgets::Paragraph::new(text), area);
                    // `set_cursor_position` takes an *absolute* screen
                    // coordinate (it's passed straight through to the
                    // backend, unlike `render_widget`'s `area` which is
                    // already the viewport's real on-screen `Rect`) — so
                    // `cursor_x`/`cursor_y` (relative to the box's own top
                    // row) need `area`'s own offset added, or this places
                    // the cursor wherever the viewport happened to be at
                    // (0, 0) instead of where the box actually is.
                    frame.set_cursor_position(ratatui::layout::Position::new(
                        area.x + cursor_x,
                        area.y + cursor_y,
                    ));
                })
            });
        }
    };
    let clear_input_box = |_cursor_row: usize| {
        let mut state = tui_state.borrow_mut();
        if let Some(mut t) = state.0.take() {
            let _ = t.clear();
        }
        state.1 = 0;
    };

    let mut cursor_row: usize = 0;

    // Repaint after an edit: drop to cooked mode, redraw the box, re-arm raw
    // mode — the same three lines every key arm below would otherwise repeat.
    // Reads the surrounding `input_chars` / `cursor_pos` / … locals directly.
    macro_rules! redraw {
        () => {{
            disable_raw_mode()?;
            redraw_input_box(
                &input_chars,
                cursor_pos,
                placeholder,
                model,
                path_str,
                None,
                None,
                current_dir,
                &mut cursor_row,
            );
            enable_raw_mode()?;
        }};
    }

    redraw_input_box(
        &input_chars,
        cursor_pos,
        placeholder,
        model,
        path_str,
        None,
        None,
        current_dir,
        &mut cursor_row,
    );

    enable_raw_mode()?;
    let _ = crossterm::execute!(io::stdout(), crossterm::event::EnableBracketedPaste);

    let result = loop {
        if event::poll(std::time::Duration::from_millis(100))? {
            let ev = event::read()?;
            if let Event::Paste(text) = &ev {
                let clean_text = text.trim_end_matches(&['\r', '\n'][..]).to_string();
                let lines_count = clean_text.lines().count();
                if lines_count > 1 || clean_text.chars().count() > 100 {
                    let paste_id = paste_contents.len() + 1;
                    let placeholder_str = if lines_count > 1 {
                        format!("[Pasted text #{} +{} lines]", paste_id, lines_count - 1)
                    } else {
                        format!("[Pasted text #{}]", paste_id)
                    };
                    paste_contents.push((placeholder_str.clone(), clean_text));
                    for c in placeholder_str.chars() {
                        input_chars.insert(cursor_pos, c);
                        cursor_pos += 1;
                    }
                } else {
                    for c in clean_text.chars() {
                        input_chars.insert(cursor_pos, c);
                        cursor_pos += 1;
                    }
                }
                disable_raw_mode()?;
                redraw_input_box(
                    &input_chars,
                    cursor_pos,
                    placeholder,
                    model,
                    path_str,
                    None,
                    None,
                    current_dir,
                    &mut cursor_row,
                );
                enable_raw_mode()?;
                last_paste_time = Some(std::time::Instant::now());
                continue;
            }
            if let Event::Key(key_event) = ev
                && key_event.kind == event::KeyEventKind::Press
            {
                let ctrl = key_event
                    .modifiers
                    .contains(crossterm::event::KeyModifiers::CONTROL);
                let alt = key_event
                    .modifiers
                    .contains(crossterm::event::KeyModifiers::ALT);

                let is_ctrl_c = matches!(key_event.code, KeyCode::Char('c')) && ctrl;
                let is_ctrl_d = matches!(key_event.code, KeyCode::Char('d')) && ctrl;

                if !is_ctrl_c && !is_ctrl_d {
                    ctrl_c_pressed = false;
                    ctrl_d_pressed = false;
                }

                // Reset tab autocomplete / history-browsing state if any key other
                // than Tab, Up, or Down is pressed
                if key_event.code != KeyCode::Tab
                    && key_event.code != KeyCode::Up
                    && key_event.code != KeyCode::Down
                {
                    tab_base_input = None;
                    tab_index = None;
                    history_index = None;
                }

                match key_event.code {
                    KeyCode::BackTab => {
                        let mut next = mode.get();
                        if next.cycle(true).is_ok() {
                            mode.set(next);
                        }
                        redraw!();
                    }
                    KeyCode::F(6) => {
                        disable_raw_mode()?;
                        clear_input_box(cursor_row);
                        let mut text: String = input_chars.iter().collect();
                        for (placeholder, content) in &paste_contents {
                            text = text.replace(placeholder, content);
                        }
                        let pasted_image = pasted_images.collect_for_text(&text);
                        break Some(InteractiveInput {
                            text,
                            pasted_image,
                            switch_mode: true,
                        });
                    }
                    KeyCode::Char('c') if ctrl => {
                        if input_chars.is_empty() {
                            if ctrl_c_pressed || ctrl_d_pressed {
                                disable_raw_mode()?;
                                clear_input_box(cursor_row);
                                let _ = io::stdout().flush();
                                break Some(InteractiveInput {
                                    text: "/exit".to_string(),
                                    pasted_image: None,
                                    switch_mode: false,
                                });
                            } else {
                                ctrl_c_pressed = true;
                                disable_raw_mode()?;
                                let content_width = input_content_width();
                                let (rows, cursor_row_idx, _) =
                                    wrap_input_into_rows(&input_chars, content_width, cursor_pos);
                                let down_lines = rows.len() - cursor_row_idx + 2;
                                print!(
                                    "\r\x1b[{down_lines}B\r\x1b[2K{WARN}Press Ctrl+C again or Ctrl+D to exit{RESET}\x1b[{down_lines}A"
                                );
                                print!(
                                    "\x1b[{}G",
                                    cursor_visual_column(&input_chars, cursor_pos, content_width)
                                );
                                let _ = io::stdout().flush();
                                enable_raw_mode()?;
                            }
                        } else {
                            input_chars.clear();
                            cursor_pos = 0;
                            ctrl_c_pressed = false;
                            disable_raw_mode()?;
                            redraw_input_box(
                                &input_chars,
                                cursor_pos,
                                placeholder,
                                model,
                                path_str,
                                None,
                                None,
                                current_dir,
                                &mut cursor_row,
                            );
                            enable_raw_mode()?;
                        }
                    }
                    KeyCode::Char('d') if ctrl => {
                        if ctrl_d_pressed {
                            disable_raw_mode()?;
                            clear_input_box(cursor_row);
                            let _ = io::stdout().flush();
                            break Some(InteractiveInput {
                                text: "/exit".to_string(),
                                pasted_image: None,
                                switch_mode: false,
                            });
                        } else {
                            ctrl_d_pressed = true;
                            disable_raw_mode()?;
                            let content_width = input_content_width();
                            let (rows, cursor_row_idx, _) =
                                wrap_input_into_rows(&input_chars, content_width, cursor_pos);
                            let down_lines = rows.len() - cursor_row_idx + 2;
                            print!(
                                "\r\x1b[{down_lines}B\r\x1b[2K{WARN}Press Ctrl+D again to exit{RESET}\x1b[{down_lines}A"
                            );
                            print!(
                                "\x1b[{}G",
                                cursor_visual_column(&input_chars, cursor_pos, content_width)
                            );
                            let _ = io::stdout().flush();
                            enable_raw_mode()?;
                        }
                    }
                    KeyCode::Char('v')
                        if key_event
                            .modifiers
                            .contains(crossterm::event::KeyModifiers::CONTROL) =>
                    {
                        if let Ok(Some(uri)) = image::read_clipboard_image() {
                            pasted_images.insert(&mut input_chars, &mut cursor_pos, uri);

                            disable_raw_mode()?;
                            redraw_input_box(
                                &input_chars,
                                cursor_pos,
                                placeholder,
                                model,
                                path_str,
                                None,
                                None,
                                current_dir,
                                &mut cursor_row,
                            );
                            enable_raw_mode()?;
                        }
                    }
                    // ── Line editing: jump to start / end ──
                    KeyCode::Home => {
                        cursor_pos = 0;
                        redraw!();
                    }
                    KeyCode::Char('a') if ctrl => {
                        cursor_pos = 0;
                        redraw!();
                    }
                    KeyCode::End => {
                        cursor_pos = input_chars.len();
                        redraw!();
                    }
                    KeyCode::Char('e') if ctrl => {
                        cursor_pos = input_chars.len();
                        redraw!();
                    }
                    // ── Word-wise cursor movement ──
                    KeyCode::Left if ctrl || alt => {
                        cursor_pos = prev_word_boundary(&input_chars, cursor_pos);
                        redraw!();
                    }
                    KeyCode::Right if ctrl || alt => {
                        cursor_pos = next_word_boundary(&input_chars, cursor_pos);
                        redraw!();
                    }
                    KeyCode::Char('b') if alt => {
                        cursor_pos = prev_word_boundary(&input_chars, cursor_pos);
                        redraw!();
                    }
                    KeyCode::Char('f') if alt => {
                        cursor_pos = next_word_boundary(&input_chars, cursor_pos);
                        redraw!();
                    }
                    // ── Forward-delete one character ──
                    KeyCode::Delete if cursor_pos < input_chars.len() => {
                        let range = image_placeholder_range_at(&input_chars, cursor_pos)
                            .unwrap_or(cursor_pos..cursor_pos + 1);
                        cursor_pos = range.start;
                        input_chars.drain(range);
                        redraw!();
                    }
                    // ── Kill: word before cursor / to line start / to line end.
                    // Guard on the modifier only (never the range) so a no-op
                    // Ctrl+key is still swallowed rather than typed as a letter;
                    // an empty drain/truncate is harmless. ──
                    KeyCode::Char('w') if ctrl => {
                        let start = prev_word_boundary(&input_chars, cursor_pos);
                        input_chars.drain(start..cursor_pos);
                        cursor_pos = start;
                        redraw!();
                    }
                    KeyCode::Char('u') if ctrl => {
                        input_chars.drain(0..cursor_pos);
                        cursor_pos = 0;
                        redraw!();
                    }
                    KeyCode::Char('k') if ctrl => {
                        input_chars.truncate(cursor_pos);
                        redraw!();
                    }
                    KeyCode::Char('t') if ctrl => {
                        if let Some(record) = get_last_thought() {
                            clear_input_box(cursor_row);
                            disable_raw_mode()?;
                            let _ = show_thought_viewer(&record.thought, &record.elapsed_str);
                            redraw_input_box(
                                &input_chars,
                                cursor_pos,
                                placeholder,
                                model,
                                path_str,
                                None,
                                None,
                                current_dir,
                                &mut cursor_row,
                            );
                            enable_raw_mode()?;
                        }
                    }
                    KeyCode::Char(c) if input_chars.len() < 10000 => {
                        input_chars.insert(cursor_pos, c);
                        cursor_pos += 1;

                        disable_raw_mode()?;
                        redraw_input_box(
                            &input_chars,
                            cursor_pos,
                            placeholder,
                            model,
                            path_str,
                            None,
                            None,
                            current_dir,
                            &mut cursor_row,
                        );
                        enable_raw_mode()?;
                    }
                    KeyCode::Backspace if cursor_pos > 0 => {
                        let range = image_placeholder_range_at(&input_chars, cursor_pos - 1)
                            .unwrap_or(cursor_pos - 1..cursor_pos);
                        cursor_pos = range.start;
                        input_chars.drain(range);

                        disable_raw_mode()?;
                        redraw_input_box(
                            &input_chars,
                            cursor_pos,
                            placeholder,
                            model,
                            path_str,
                            None,
                            None,
                            current_dir,
                            &mut cursor_row,
                        );
                        enable_raw_mode()?;
                    }
                    KeyCode::Tab => {
                        let base = match &tab_base_input {
                            Some(b) => b.clone(),
                            None => {
                                let current_str: String = input_chars.iter().collect();
                                tab_base_input = Some(current_str.clone());
                                current_str
                            }
                        };

                        if base.starts_with('/') {
                            let matches: Vec<_> = SLASH_COMMANDS
                                .iter()
                                .filter(|c| c.token.starts_with(&base))
                                .collect();

                            if !matches.is_empty() {
                                let idx = tab_index.unwrap_or(0) % matches.len();
                                let completed = format!("{} ", matches[idx].token);
                                input_chars = completed.chars().collect();
                                cursor_pos = input_chars.len();

                                // Highlight currently completed item in suggestions
                                let current_highlight = Some(idx);
                                tab_index = Some(idx + 1);

                                disable_raw_mode()?;
                                redraw_input_box(
                                    &input_chars,
                                    cursor_pos,
                                    placeholder,
                                    model,
                                    path_str,
                                    Some(&base),
                                    current_highlight,
                                    current_dir,
                                    &mut cursor_row,
                                );
                                enable_raw_mode()?;
                            }
                        } else if base.starts_with('$') {
                            let skill_query = base.split_whitespace().next().unwrap_or(&base);
                            let prefix = &skill_query[1..].to_lowercase();
                            let skills = load_all_available_skills(current_dir);
                            let matches: Vec<_> = skills
                                .iter()
                                .filter(|s| s.name.to_lowercase().starts_with(prefix))
                                .collect();

                            if !matches.is_empty() {
                                let idx = tab_index.unwrap_or(0) % matches.len();
                                let completed = format!("${} ", matches[idx].name);
                                input_chars = completed.chars().collect();
                                cursor_pos = input_chars.len();

                                let current_highlight = Some(idx);
                                tab_index = Some(idx + 1);

                                disable_raw_mode()?;
                                redraw_input_box(
                                    &input_chars,
                                    cursor_pos,
                                    placeholder,
                                    model,
                                    path_str,
                                    Some(&base),
                                    current_highlight,
                                    current_dir,
                                    &mut cursor_row,
                                );
                                enable_raw_mode()?;
                            }
                        } else if let Some((word_start, mention_word)) = {
                            let prefix_chars = &input_chars[..cursor_pos.min(input_chars.len())];
                            let word_start = prefix_chars
                                .iter()
                                .rposition(|&c| c.is_whitespace())
                                .map(|i| i + 1)
                                .unwrap_or(0);
                            let word: String = prefix_chars[word_start..].iter().collect();
                            if word.starts_with('@') {
                                Some((word_start, word))
                            } else if base.starts_with('@') {
                                Some((0, base.clone()))
                            } else {
                                None
                            }
                        } {
                            let base_mention = tab_base_input.as_deref().unwrap_or(&mention_word);
                            let query_part = base_mention
                                .split_whitespace()
                                .next()
                                .unwrap_or(base_mention);
                            let matches = collect_mention_candidates(query_part, current_dir);

                            if !matches.is_empty() {
                                let idx = tab_index.unwrap_or(0) % matches.len();
                                let completed = format!("{} ", matches[idx].label);
                                input_chars.splice(word_start..cursor_pos, completed.chars());
                                cursor_pos = word_start + completed.chars().count();

                                let current_highlight = Some(idx);
                                tab_index = Some(idx + 1);
                                if tab_base_input.is_none() {
                                    tab_base_input = Some(mention_word);
                                }

                                disable_raw_mode()?;
                                redraw_input_box(
                                    &input_chars,
                                    cursor_pos,
                                    placeholder,
                                    model,
                                    path_str,
                                    tab_base_input.as_deref(),
                                    current_highlight,
                                    current_dir,
                                    &mut cursor_row,
                                );
                                enable_raw_mode()?;
                            }
                        }
                    }
                    KeyCode::Down => {
                        let base = match &tab_base_input {
                            Some(b) => b.clone(),
                            None => {
                                let current_str: String = input_chars.iter().collect();
                                tab_base_input = Some(current_str.clone());
                                current_str
                            }
                        };

                        if base.starts_with('/') {
                            let matches: Vec<_> = SLASH_COMMANDS
                                .iter()
                                .filter(|c| c.token.starts_with(&base))
                                .collect();

                            if !matches.is_empty() {
                                let new_idx = match tab_index {
                                    Some(idx) => (idx + 1) % matches.len(),
                                    None => 0,
                                };
                                tab_index = Some(new_idx);
                                let completed = format!("{} ", matches[new_idx].token);
                                input_chars = completed.chars().collect();
                                cursor_pos = input_chars.len();

                                disable_raw_mode()?;
                                redraw_input_box(
                                    &input_chars,
                                    cursor_pos,
                                    placeholder,
                                    model,
                                    path_str,
                                    Some(&base),
                                    Some(new_idx),
                                    current_dir,
                                    &mut cursor_row,
                                );
                                enable_raw_mode()?;
                            }
                        } else if base.starts_with('$') {
                            let skill_query = base.split_whitespace().next().unwrap_or(&base);
                            let prefix = &skill_query[1..].to_lowercase();
                            let skills = load_all_available_skills(current_dir);
                            let matches: Vec<_> = skills
                                .iter()
                                .filter(|s| s.name.to_lowercase().starts_with(prefix))
                                .collect();

                            if !matches.is_empty() {
                                let new_idx = match tab_index {
                                    Some(idx) => (idx + 1) % matches.len(),
                                    None => 0,
                                };
                                tab_index = Some(new_idx);
                                let completed = format!("${} ", matches[new_idx].name);
                                input_chars = completed.chars().collect();
                                cursor_pos = input_chars.len();

                                disable_raw_mode()?;
                                redraw_input_box(
                                    &input_chars,
                                    cursor_pos,
                                    placeholder,
                                    model,
                                    path_str,
                                    Some(&base),
                                    Some(new_idx),
                                    current_dir,
                                    &mut cursor_row,
                                );
                                enable_raw_mode()?;
                            }
                        } else if let Some((word_start, mention_word)) = {
                            let prefix_chars = &input_chars[..cursor_pos.min(input_chars.len())];
                            let word_start = prefix_chars
                                .iter()
                                .rposition(|&c| c.is_whitespace())
                                .map(|i| i + 1)
                                .unwrap_or(0);
                            let word: String = prefix_chars[word_start..].iter().collect();
                            if word.starts_with('@') {
                                Some((word_start, word))
                            } else if base.starts_with('@') {
                                Some((0, base.clone()))
                            } else {
                                None
                            }
                        } {
                            let base_mention = tab_base_input.as_deref().unwrap_or(&mention_word);
                            let query_part = base_mention
                                .split_whitespace()
                                .next()
                                .unwrap_or(base_mention);
                            let matches = collect_mention_candidates(query_part, current_dir);

                            if !matches.is_empty() {
                                let new_idx = match tab_index {
                                    Some(idx) => (idx + 1) % matches.len(),
                                    None => 0,
                                };
                                tab_index = Some(new_idx);
                                let completed = format!("{} ", matches[new_idx].label);
                                input_chars.splice(word_start..cursor_pos, completed.chars());
                                cursor_pos = word_start + completed.chars().count();
                                if tab_base_input.is_none() {
                                    tab_base_input = Some(mention_word);
                                }

                                disable_raw_mode()?;
                                redraw_input_box(
                                    &input_chars,
                                    cursor_pos,
                                    placeholder,
                                    model,
                                    path_str,
                                    tab_base_input.as_deref(),
                                    Some(new_idx),
                                    current_dir,
                                    &mut cursor_row,
                                );
                                enable_raw_mode()?;
                            }
                        } else if let Some(idx) = history_index {
                            // Down moves toward more recent entries, then back to the draft.
                            let status_path;
                            if idx == 0 {
                                history_index = None;
                                input_chars = base.chars().collect();
                                status_path = path_str.to_string();
                            } else {
                                let new_idx = idx - 1;
                                history_index = Some(new_idx);
                                input_chars =
                                    history[history.len() - 1 - new_idx].chars().collect();
                                status_path =
                                    format!("\0History {}/{}", new_idx + 1, history.len());
                            }
                            cursor_pos = input_chars.len();

                            disable_raw_mode()?;
                            redraw_input_box(
                                &input_chars,
                                cursor_pos,
                                placeholder,
                                model,
                                &status_path,
                                None,
                                None,
                                current_dir,
                                &mut cursor_row,
                            );
                            enable_raw_mode()?;
                        }
                    }
                    KeyCode::Up => {
                        let base = match &tab_base_input {
                            Some(b) => b.clone(),
                            None => {
                                let current_str: String = input_chars.iter().collect();
                                tab_base_input = Some(current_str.clone());
                                current_str
                            }
                        };

                        if base.starts_with('/') {
                            let matches: Vec<_> = SLASH_COMMANDS
                                .iter()
                                .filter(|c| c.token.starts_with(&base))
                                .collect();

                            if !matches.is_empty() {
                                let new_idx = match tab_index {
                                    Some(idx) => {
                                        if idx == 0 {
                                            matches.len() - 1
                                        } else {
                                            idx - 1
                                        }
                                    }
                                    None => matches.len() - 1,
                                };
                                tab_index = Some(new_idx);
                                let completed = format!("{} ", matches[new_idx].token);
                                input_chars = completed.chars().collect();
                                cursor_pos = input_chars.len();

                                disable_raw_mode()?;
                                redraw_input_box(
                                    &input_chars,
                                    cursor_pos,
                                    placeholder,
                                    model,
                                    path_str,
                                    Some(&base),
                                    Some(new_idx),
                                    current_dir,
                                    &mut cursor_row,
                                );
                                enable_raw_mode()?;
                            }
                        } else if base.starts_with('$') {
                            let skill_query = base.split_whitespace().next().unwrap_or(&base);
                            let prefix = &skill_query[1..].to_lowercase();
                            let skills = load_all_available_skills(current_dir);
                            let matches: Vec<_> = skills
                                .iter()
                                .filter(|s| s.name.to_lowercase().starts_with(prefix))
                                .collect();

                            if !matches.is_empty() {
                                let new_idx = match tab_index {
                                    Some(idx) => {
                                        if idx == 0 {
                                            matches.len() - 1
                                        } else {
                                            idx - 1
                                        }
                                    }
                                    None => matches.len() - 1,
                                };
                                tab_index = Some(new_idx);
                                let completed = format!("${} ", matches[new_idx].name);
                                input_chars = completed.chars().collect();
                                cursor_pos = input_chars.len();

                                disable_raw_mode()?;
                                redraw_input_box(
                                    &input_chars,
                                    cursor_pos,
                                    placeholder,
                                    model,
                                    path_str,
                                    Some(&base),
                                    Some(new_idx),
                                    current_dir,
                                    &mut cursor_row,
                                );
                                enable_raw_mode()?;
                            }
                        } else if let Some((word_start, mention_word)) = {
                            let prefix_chars = &input_chars[..cursor_pos.min(input_chars.len())];
                            let word_start = prefix_chars
                                .iter()
                                .rposition(|&c| c.is_whitespace())
                                .map(|i| i + 1)
                                .unwrap_or(0);
                            let word: String = prefix_chars[word_start..].iter().collect();
                            if word.starts_with('@') {
                                Some((word_start, word))
                            } else if base.starts_with('@') {
                                Some((0, base.clone()))
                            } else {
                                None
                            }
                        } {
                            let base_mention = tab_base_input.as_deref().unwrap_or(&mention_word);
                            let query_part = base_mention
                                .split_whitespace()
                                .next()
                                .unwrap_or(base_mention);
                            let matches = collect_mention_candidates(query_part, current_dir);

                            if !matches.is_empty() {
                                let new_idx = match tab_index {
                                    Some(idx) => {
                                        if idx == 0 {
                                            matches.len() - 1
                                        } else {
                                            idx - 1
                                        }
                                    }
                                    None => matches.len() - 1,
                                };
                                tab_index = Some(new_idx);
                                let completed = format!("{} ", matches[new_idx].label);
                                input_chars.splice(word_start..cursor_pos, completed.chars());
                                cursor_pos = word_start + completed.chars().count();
                                if tab_base_input.is_none() {
                                    tab_base_input = Some(mention_word);
                                }

                                disable_raw_mode()?;
                                redraw_input_box(
                                    &input_chars,
                                    cursor_pos,
                                    placeholder,
                                    model,
                                    path_str,
                                    tab_base_input.as_deref(),
                                    Some(new_idx),
                                    current_dir,
                                    &mut cursor_row,
                                );
                                enable_raw_mode()?;
                            }
                        } else if !history.is_empty() {
                            // Up moves toward older entries, saving the in-progress
                            // draft (`base`) the first time history browsing starts.
                            let new_idx = match history_index {
                                Some(idx) if idx + 1 < history.len() => idx + 1,
                                Some(idx) => idx,
                                None => 0,
                            };
                            history_index = Some(new_idx);
                            input_chars = history[history.len() - 1 - new_idx].chars().collect();
                            cursor_pos = input_chars.len();
                            let status_path =
                                format!("\0History {}/{}", new_idx + 1, history.len());

                            disable_raw_mode()?;
                            redraw_input_box(
                                &input_chars,
                                cursor_pos,
                                placeholder,
                                model,
                                &status_path,
                                None,
                                None,
                                current_dir,
                                &mut cursor_row,
                            );
                            enable_raw_mode()?;
                        }
                    }
                    KeyCode::Left => {
                        while cursor_pos > 0 {
                            cursor_pos -= 1;
                            if cursor_pos == 0 || !is_thai_zero_width(input_chars[cursor_pos]) {
                                break;
                            }
                        }
                        disable_raw_mode()?;
                        redraw_input_box(
                            &input_chars,
                            cursor_pos,
                            placeholder,
                            model,
                            path_str,
                            None,
                            None,
                            current_dir,
                            &mut cursor_row,
                        );
                        enable_raw_mode()?;
                    }
                    KeyCode::Right => {
                        while cursor_pos < input_chars.len() {
                            cursor_pos += 1;
                            if cursor_pos == input_chars.len()
                                || !is_thai_zero_width(input_chars[cursor_pos])
                            {
                                break;
                            }
                        }
                        disable_raw_mode()?;
                        redraw_input_box(
                            &input_chars,
                            cursor_pos,
                            placeholder,
                            model,
                            path_str,
                            None,
                            None,
                            current_dir,
                            &mut cursor_row,
                        );
                        enable_raw_mode()?;
                    }
                    KeyCode::Enter
                        if key_event
                            .modifiers
                            .contains(crossterm::event::KeyModifiers::ALT) =>
                    {
                        // Alt+Enter inserts a literal newline without submitting —
                        // Enter alone still submits. Backspace/wrap/echo all treat
                        // '\n' as just another character already, so no other
                        // handler needs to change to support this.
                        input_chars.insert(cursor_pos, '\n');
                        cursor_pos += 1;

                        disable_raw_mode()?;
                        redraw_input_box(
                            &input_chars,
                            cursor_pos,
                            placeholder,
                            model,
                            path_str,
                            None,
                            None,
                            current_dir,
                            &mut cursor_row,
                        );
                        enable_raw_mode()?;
                    }
                    KeyCode::Enter => {
                        if let Some(time) = last_paste_time
                            && time.elapsed() < std::time::Duration::from_millis(100)
                        {
                            continue;
                        }
                        disable_raw_mode()?;
                        clear_input_box(cursor_row);
                        let input_str: String = input_chars.iter().collect();

                        let mut expanded_str = input_str.clone();
                        for (placeholder_str, content) in &paste_contents {
                            expanded_str = expanded_str.replace(placeholder_str, content);
                        }

                        let (term_width, _) = crate::markdown::terminal_size_or_default();
                        let echo_divider = format!(
                            "{DIM}{}{RESET}",
                            "─".repeat((term_width as usize).saturating_sub(2))
                        );

                        let lines: Vec<&str> = expanded_str.lines().collect();
                        println!("{echo_divider}");
                        if lines.len() <= 1 {
                            println!("  {BLUE}You ›{RESET} {}", expanded_str);
                        } else {
                            for (idx, line) in lines.iter().enumerate() {
                                if idx == 0 {
                                    println!("  {BLUE}You ›{RESET} {}", line);
                                } else {
                                    println!("        {}", line);
                                }
                            }
                        }
                        println!("{echo_divider}");
                        let _ = io::stdout().flush();

                        let pasted_image = pasted_images.collect_for_text(&expanded_str);
                        break Some(InteractiveInput {
                            text: expanded_str,
                            pasted_image,
                            switch_mode: false,
                        });
                    }
                    KeyCode::Esc => {
                        disable_raw_mode()?;
                        clear_input_box(cursor_row);
                        let _ = io::stdout().flush();
                        break None;
                    }
                    _ => {}
                }
            }
        } else {
            // Idle tick (no key event within the poll window) — a good place
            // to surface any /bg job, a background shell job (started via
            // run_shell(background: true)), or a linked-folder note write,
            // that finished while the user was typing elsewhere, without
            // disturbing whatever they're mid-edit on.
            let mut notices = jobs.take_notices();
            notices.extend(mint_core::bg_shell::take_finished_notices());
            notices.extend(mint_core::take_linked_folder_notices());
            notices.extend(mint_core::live_sync::take_live_sync_notices());
            if !notices.is_empty() {
                disable_raw_mode()?;
                clear_input_box(cursor_row);
                for notice in &notices {
                    println!(" {DIM}{}{RESET}", notice);
                }
                redraw_input_box(
                    &input_chars,
                    cursor_pos,
                    placeholder,
                    model,
                    path_str,
                    tab_base_input.as_deref(),
                    tab_index,
                    current_dir,
                    &mut cursor_row,
                );
                enable_raw_mode()?;
            }
        }
    };

    let _ = crossterm::execute!(io::stdout(), crossterm::event::DisableBracketedPaste);
    Ok(result)
}
/// Tracks clipboard-pasted images bound 1:1 to their `[Image #N]` placeholders
/// in the composer. If the user deletes a placeholder, clears the composer, or
/// switches to a slash command / history entry, orphaned URIs are dropped
/// automatically so stale images can never accumulate and duplicate on submit.
#[derive(Debug, Default, Clone)]
pub struct PastedImages {
    entries: Vec<(usize, String)>,
}

impl PastedImages {
    /// Removes entries whose `[Image #N]` placeholder no longer appears in `text`.
    pub fn prune_for_text(&mut self, text: &str) {
        self.entries
            .retain(|(idx, _)| text.contains(&format!("[Image #{idx}]")));
    }

    /// Inserts a new `[Image #N]` placeholder at `cursor_pos` and binds `uri` to `N`.
    pub fn insert(&mut self, input_chars: &mut Vec<char>, cursor_pos: &mut usize, uri: String) {
        self.insert_with_reserved(input_chars, cursor_pos, uri, "");
    }

    /// Inserts a new `[Image #N]` placeholder at `cursor_pos` and binds `uri` to `N`,
    /// while preserving entries referenced by `extra_keep_text` (e.g. queued prompts)
    /// and avoiding placeholder index collisions with them.
    pub fn insert_with_reserved(
        &mut self,
        input_chars: &mut Vec<char>,
        cursor_pos: &mut usize,
        uri: String,
        extra_keep_text: &str,
    ) {
        let mut combined: String = input_chars.iter().collect();
        if !extra_keep_text.is_empty() {
            combined.push('\n');
            combined.push_str(extra_keep_text);
        }
        self.prune_for_text(&combined);
        let mut idx = 1;
        while combined.contains(&format!("[Image #{}]", idx)) {
            idx += 1;
        }
        let placeholder = format!("[Image #{}]", idx);
        let placeholder_chars: Vec<char> = placeholder.chars().collect();
        input_chars.splice(*cursor_pos..*cursor_pos, placeholder_chars.iter().copied());
        *cursor_pos += placeholder_chars.len();
        self.entries.retain(|(existing, _)| *existing != idx);
        self.entries.push((idx, uri));
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }

    /// Returns space-separated data URIs only for `[Image #N]` placeholders that
    /// still exist in `text`, in placeholder order.
    pub fn collect_for_text(&self, text: &str) -> Option<String> {
        let mut uris = Vec::new();
        for (idx, uri) in &self.entries {
            if text.contains(&format!("[Image #{idx}]")) {
                uris.push(uri.as_str());
            }
        }
        if uris.is_empty() {
            None
        } else {
            Some(uris.join(" "))
        }
    }
}

#[cfg(test)]
pub fn insert_image_placeholder(input_chars: &mut Vec<char>, cursor_pos: &mut usize) -> usize {
    let input: String = input_chars.iter().collect();
    let mut idx = 1;
    while input.contains(&format!("[Image #{}]", idx)) {
        idx += 1;
    }
    let placeholder = format!("[Image #{}]", idx);
    let placeholder_chars = placeholder.chars().collect::<Vec<_>>();
    input_chars.splice(*cursor_pos..*cursor_pos, placeholder_chars.iter().copied());
    *cursor_pos += placeholder_chars.len();
    idx
}

/// If `char_idx` falls anywhere inside an `[Image #N]` placeholder token in `chars`,
/// returns the full char range `start..end` of that token so Backspace/Delete can
/// remove it atomically in a single keypress.
pub fn image_placeholder_range_at(
    chars: &[char],
    char_idx: usize,
) -> Option<std::ops::Range<usize>> {
    const PREFIX: &[char] = &['[', 'I', 'm', 'a', 'g', 'e', ' ', '#'];
    if char_idx >= chars.len() {
        return None;
    }
    let mut i = 0;
    while i + PREFIX.len() + 2 <= chars.len() {
        if &chars[i..i + PREFIX.len()] == PREFIX {
            let mut j = i + PREFIX.len();
            let digits_start = j;
            while j < chars.len() && chars[j].is_ascii_digit() {
                j += 1;
            }
            if j > digits_start && j < chars.len() && chars[j] == ']' {
                let end = j + 1;
                if char_idx >= i && char_idx < end {
                    return Some(i..end);
                }
                i = end;
                continue;
            }
        }
        i += 1;
    }
    None
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inserts_one_image_placeholder_at_cursor() {
        let mut chars = "ask ".chars().collect::<Vec<_>>();
        let mut cursor = chars.len();

        let idx = insert_image_placeholder(&mut chars, &mut cursor);

        assert_eq!(idx, 1);
        assert_eq!(chars.iter().collect::<String>(), "ask [Image #1]");
        assert_eq!(cursor, "ask [Image #1]".chars().count());
    }

    #[test]
    fn pasted_images_does_not_duplicate_when_placeholder_was_deleted_or_cleared() {
        let mut images = PastedImages::default();
        let mut chars: Vec<char> = "check ".chars().collect();
        let mut cursor = chars.len();

        // First paste
        images.insert(&mut chars, &mut cursor, "data:image/png;base64,AAA".into());
        assert_eq!(chars.iter().collect::<String>(), "check [Image #1]");

        // User deletes [Image #1] (e.g. Backspace or Ctrl+C) and pastes again
        chars = "check again ".chars().collect();
        cursor = chars.len();
        images.insert(&mut chars, &mut cursor, "data:image/png;base64,AAA".into());

        let final_text: String = chars.iter().collect();
        assert_eq!(final_text, "check again [Image #1]");
        assert_eq!(
            images.collect_for_text(&final_text).as_deref(),
            Some("data:image/png;base64,AAA")
        );
    }

    #[test]
    fn pasted_images_drops_orphans_on_slash_command_or_selective_delete() {
        let mut images = PastedImages::default();
        let mut chars: Vec<char> = Vec::new();
        let mut cursor = 0;

        images.insert(&mut chars, &mut cursor, "data:image/png;base64,ONE".into());
        chars.push(' ');
        cursor += 1;
        images.insert(&mut chars, &mut cursor, "data:image/png;base64,TWO".into());

        // Switching to a slash command leaves no placeholder -> no leaked image
        assert_eq!(images.collect_for_text("/resume"), None);

        // Deleting [Image #1] keeps only [Image #2]
        assert_eq!(
            images.collect_for_text("look at [Image #2]").as_deref(),
            Some("data:image/png;base64,TWO")
        );
    }

    #[test]
    fn image_placeholder_range_at_matches_atomic_token_with_unicode_around_it() {
        let chars: Vec<char> = "ดูรูป [Image #12] หน่อย".chars().collect();
        let start = "ดูรูป ".chars().count();
        let end = start + "[Image #12]".chars().count();

        // Backspace on `]` (end - 1) or Delete on `[` (start) selects the whole token
        assert_eq!(
            image_placeholder_range_at(&chars, end - 1),
            Some(start..end)
        );
        assert_eq!(image_placeholder_range_at(&chars, start), Some(start..end));
        assert_eq!(
            image_placeholder_range_at(&chars, start + 5),
            Some(start..end)
        );

        // Adjacent spaces outside the token return None
        assert_eq!(image_placeholder_range_at(&chars, start - 1), None);
        assert_eq!(image_placeholder_range_at(&chars, end), None);
    }

    #[test]
    fn classic_status_keeps_background_count_visible_during_history_browsing() {
        let root = std::env::temp_dir().join(format!(
            "mint-classic-bg-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&root).unwrap();
        let config = mint_core::MintConfig {
            safety_enabled: false,
            sandbox_mode: "off".into(),
            ..Default::default()
        };
        let job = mint_core::bg_shell::start_background(&root, &config, "sleep 30").unwrap();
        struct Cleanup(String, std::path::PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = mint_core::bg_shell::kill_job(&self.0);
                let _ = std::fs::remove_dir(&self.1);
            }
        }
        let _cleanup = Cleanup(job.id, root.clone());
        let (lines, _, _) = compose_input_box(
            &[],
            0,
            "",
            &"model".repeat(100),
            "\0history browsing",
            None,
            None,
            &root,
            TurnMode::default(),
        );
        assert!(
            lines
                .iter()
                .any(|line| line.contains("1 terminal · /shells"))
        );
    }

    #[test]
    fn empty_input_wraps_to_a_single_empty_row() {
        let (rows, row, col) = wrap_input_into_rows(&[], 10, 0);
        assert_eq!(rows, vec![String::new()]);
        assert_eq!((row, col), (0, 0));
    }

    #[test]
    fn short_input_stays_on_one_row() {
        let chars: Vec<char> = "hello".chars().collect();
        let (rows, row, col) = wrap_input_into_rows(&chars, 10, 3);
        assert_eq!(rows, vec!["hello".to_string()]);
        assert_eq!((row, col), (0, 3));
    }

    #[test]
    fn input_longer_than_row_width_splits_into_multiple_rows() {
        let chars: Vec<char> = "0123456789ABCDE".chars().collect(); // 15 chars
        let (rows, _, _) = wrap_input_into_rows(&chars, 10, 0);
        assert_eq!(rows, vec!["0123456789".to_string(), "ABCDE".to_string()]);
    }

    #[test]
    fn cursor_in_second_row_reports_correct_row_and_column() {
        let chars: Vec<char> = "0123456789ABCDE".chars().collect();
        let (_, row, col) = wrap_input_into_rows(&chars, 10, 12);
        assert_eq!((row, col), (1, 2));
    }

    #[test]
    fn cursor_at_exact_row_boundary_clamps_to_the_last_existing_row() {
        // 10 chars with row_width 10 makes exactly one full row; a cursor at
        // the end (pos 10) must not index a nonexistent second row.
        let chars: Vec<char> = "0123456789".chars().collect();
        let (rows, row, col) = wrap_input_into_rows(&chars, 10, 10);
        assert_eq!(rows.len(), 1);
        assert_eq!((row, col), (0, 10));
    }

    #[test]
    fn up_lines_for_a_single_row_matches_the_original_hardcoded_constants() {
        // Before wrapping existed this was hard-coded to 2 (no suggestions)
        // or 4+match_count (with suggestions); the generalized formula in
        // `position_input_cursor` must reduce to exactly those values when
        // there's only one input row.
        let chars: Vec<char> = "hi".chars().collect();
        let content_width = 50;
        let (rows, row_idx, _) = wrap_input_into_rows(&chars, content_width, 2);
        let row = row_idx + 1;
        let row_count = rows.len();

        let up_lines_no_suggestions = 0 + 2 + (row_count - row);
        assert_eq!(up_lines_no_suggestions, 2);

        let match_count = 3;
        let base = 2 + match_count;
        let up_lines_with_suggestions = base + 2 + (row_count - row);
        assert_eq!(up_lines_with_suggestions, 4 + match_count);
    }

    #[test]
    fn explicit_newline_forces_a_row_break_even_under_the_width_limit() {
        let chars: Vec<char> = "ab\ncd".chars().collect();
        let (rows, _, _) = wrap_input_into_rows(&chars, 10, 0);
        assert_eq!(rows, vec!["ab".to_string(), "cd".to_string()]);
    }

    #[test]
    fn cursor_right_before_a_newline_stays_on_the_preceding_row() {
        let chars: Vec<char> = "ab\ncd".chars().collect(); // indices: a=0 b=1 \n=2 c=3 d=4
        let (_, row, col) = wrap_input_into_rows(&chars, 10, 2);
        assert_eq!((row, col), (0, 2));
    }

    #[test]
    fn cursor_right_after_a_newline_starts_the_next_row() {
        let chars: Vec<char> = "ab\ncd".chars().collect();
        let (_, row, col) = wrap_input_into_rows(&chars, 10, 3);
        assert_eq!((row, col), (1, 0));
    }

    #[test]
    fn a_long_logical_line_still_wraps_by_width_between_newlines() {
        let chars: Vec<char> = "0123456789ABCDE\nxyz".chars().collect();
        let (rows, _, _) = wrap_input_into_rows(&chars, 10, 0);
        assert_eq!(
            rows,
            vec![
                "0123456789".to_string(),
                "ABCDE".to_string(),
                "xyz".to_string()
            ]
        );
    }

    #[test]
    fn trailing_newline_produces_an_extra_empty_row() {
        let chars: Vec<char> = "hi\n".chars().collect();
        let (rows, row, col) = wrap_input_into_rows(&chars, 10, 3);
        assert_eq!(rows, vec!["hi".to_string(), String::new()]);
        assert_eq!((row, col), (1, 0));
    }

    #[test]
    fn cursor_visual_column_accounts_for_row_start_after_a_newline() {
        let chars: Vec<char> = "hello\nworld".chars().collect();
        let content_width = 20;
        // cursor after "wor" on the second row (index 5 for '\n' + 1 + 3 = 9)
        let col = cursor_visual_column(&chars, 9, content_width);
        assert_eq!(col, 4 + 3);
    }

    #[test]
    fn mention_candidates_include_builtins() {
        let temp_dir = std::env::current_dir().unwrap();
        let candidates = collect_mention_candidates("@", &temp_dir);
        assert!(
            candidates
                .iter()
                .any(|c| c.label == "@workspace" && c.kind == MentionKind::Context)
        );
        assert!(
            candidates
                .iter()
                .any(|c| c.label == "@file" && c.kind == MentionKind::Context)
        );
        assert!(
            candidates
                .iter()
                .any(|c| c.label == "@docs" && c.kind == MentionKind::Context)
        );
        assert!(
            candidates
                .iter()
                .any(|c| c.label == "@memory" && c.kind == MentionKind::Context)
        );
    }

    #[test]
    fn mention_candidates_filter_by_prefix() {
        let temp_dir = std::env::current_dir().unwrap();
        let candidates = collect_mention_candidates("@work", &temp_dir);
        assert!(candidates.iter().any(|c| c.label == "@workspace"));
        assert!(!candidates.iter().any(|c| c.label == "@file"));
    }

    #[test]
    fn mention_candidates_include_workspace_files() {
        let temp_dir = std::env::current_dir().unwrap();
        let candidates = collect_mention_candidates("@Cargo", &temp_dir);
        assert!(
            candidates
                .iter()
                .any(|c| c.label == "@Cargo.toml" && c.kind == MentionKind::File)
        );
    }

    #[test]
    fn mention_candidates_order_mcp_servers_before_builtins() {
        let temp_dir = std::env::current_dir().unwrap();
        let candidates = collect_mention_candidates("@", &temp_dir);
        let first_mcp_idx = candidates.iter().position(|c| c.kind == MentionKind::Mcp);
        let first_context_idx = candidates
            .iter()
            .position(|c| c.kind == MentionKind::Context);
        if let (Some(m_idx), Some(c_idx)) = (first_mcp_idx, first_context_idx) {
            assert!(
                m_idx < c_idx,
                "MCP servers should appear before Builtin Contexts"
            );
        }
    }

    #[test]
    fn mention_candidates_prioritize_recently_edited_files() {
        let temp_dir = std::env::current_dir().unwrap();
        let recents = vec![
            "generate_harness_pdf.py".to_string(),
            "CalculationCard.tsx".to_string(),
        ];
        let candidates = collect_mention_candidates_with_recents("@Calc", &temp_dir, &recents);
        assert!(
            candidates
                .iter()
                .any(|c| c.label == "@CalculationCard.tsx" && c.description.contains("Recent"))
        );
    }
}
