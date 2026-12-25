use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};
use unicode_width::UnicodeWidthStr;

const SKILLS_SUGGESTION_TTL: Duration = Duration::from_secs(3);
const MENTIONS_SUGGESTION_TTL: Duration = Duration::from_secs(2);

#[derive(Default)]
struct ComposerSuggestionCache {
    skills: Option<(PathBuf, Instant, Vec<(String, String)>)>,
    mentions: Option<(PathBuf, String, Instant, Vec<(String, String)>)>,
}

static COMPOSER_SUGGESTION_CACHE: LazyLock<Mutex<ComposerSuggestionCache>> =
    LazyLock::new(|| Mutex::new(ComposerSuggestionCache::default()));

fn cached_skills_for_dir(current_dir: &Path) -> Vec<(String, String)> {
    if let Ok(guard) = COMPOSER_SUGGESTION_CACHE.lock()
        && let Some((dir, ts, items)) = &guard.skills
        && dir == current_dir
        && ts.elapsed() < SKILLS_SUGGESTION_TTL
    {
        return items.clone();
    }
    let items: Vec<(String, String)> = super::load_all_available_skills(current_dir)
        .into_iter()
        .map(|skill| (skill.name, skill.description.unwrap_or_default()))
        .collect();
    if let Ok(mut guard) = COMPOSER_SUGGESTION_CACHE.lock() {
        guard.skills = Some((current_dir.to_path_buf(), Instant::now(), items.clone()));
    }
    items
}

fn cached_mentions_for_query(query: &str, current_dir: &Path) -> Vec<(String, String)> {
    if let Ok(guard) = COMPOSER_SUGGESTION_CACHE.lock()
        && let Some((dir, q, ts, items)) = &guard.mentions
        && dir == current_dir
        && q == query
        && ts.elapsed() < MENTIONS_SUGGESTION_TTL
    {
        return items.clone();
    }
    let items: Vec<(String, String)> = super::collect_mention_candidates(query, current_dir)
        .into_iter()
        .map(|candidate| (candidate.label, candidate.description))
        .collect();
    if let Ok(mut guard) = COMPOSER_SUGGESTION_CACHE.lock() {
        guard.mentions = Some((
            current_dir.to_path_buf(),
            query.to_string(),
            Instant::now(),
            items.clone(),
        ));
    }
    items
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CollapsedPaste {
    pub range: Range<usize>,
    pub text: String,
}

pub(crate) fn normalize_prompt_newlines(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

pub(crate) fn input_row_start(chars: &[char], rows: &[String], row_index: usize) -> usize {
    let mut start = 0;
    for row in rows.iter().take(row_index) {
        start += row.chars().count();
        if chars.get(start) == Some(&'\n') {
            start += 1;
        }
    }
    start
}

pub(crate) fn wrap_input_visual_into_rows(
    input_chars: &[char],
    row_width: usize,
    cursor_pos: usize,
) -> (Vec<String>, usize, usize) {
    let row_width = row_width.max(1);
    let mut rows: Vec<String> = Vec::new();
    let mut row_starts = Vec::new();
    let mut row_start = 0usize;
    let mut visual_width = 0usize;

    for (index, character) in input_chars.iter().copied().enumerate() {
        if character == '\n' {
            rows.push(input_chars[row_start..index].iter().collect());
            row_starts.push(row_start);
            row_start = index + 1;
            visual_width = 0;
            continue;
        }

        let character_width = UnicodeWidthStr::width(character.to_string().as_str());
        if visual_width > 0 && visual_width + character_width > row_width {
            rows.push(input_chars[row_start..index].iter().collect());
            row_starts.push(row_start);
            row_start = index;
            visual_width = 0;
        }
        visual_width += character_width;
    }

    if row_start < input_chars.len() || input_chars.last() == Some(&'\n') || rows.is_empty() {
        rows.push(input_chars[row_start..].iter().collect());
        row_starts.push(row_start);
    }

    let cursor_pos = cursor_pos.min(input_chars.len());
    let mut cursor_row = rows.len().saturating_sub(1);
    for (index, start) in row_starts.iter().copied().enumerate() {
        let end = start + rows[index].chars().count();
        let next_starts_here = row_starts.get(index + 1) == Some(&cursor_pos);
        if cursor_pos < end || (cursor_pos == end && !next_starts_here) {
            cursor_row = index;
            break;
        }
        if cursor_pos == start {
            cursor_row = index;
            break;
        }
    }
    let cursor_col = cursor_pos.saturating_sub(row_starts[cursor_row]);
    (rows, cursor_row, cursor_col)
}

/// Shared `/`, `$`, and `@` completion matcher used across Full-Screen TUI and Classic CLI.
pub(crate) fn match_composer_suggestions(
    chars: &[char],
    cursor: usize,
    current_dir: &Path,
) -> Vec<(String, String)> {
    let cursor = cursor.min(chars.len());
    let before: String = chars[..cursor].iter().collect();
    if before.starts_with('/') {
        let prefix = before.to_lowercase();
        let has_space = before.contains(char::is_whitespace);
        let query = &prefix[1..];
        let mut matches: Vec<_> = super::SLASH_COMMANDS
            .iter()
            .filter(|command| {
                if !command.on_cli() || !command.token.starts_with('/') {
                    return false;
                }
                let token_lower = command.token.to_lowercase();
                if has_space {
                    token_lower.starts_with(&prefix)
                } else {
                    token_lower.starts_with(&prefix)
                        || command.description.to_lowercase().contains(query)
                }
            })
            .collect();
        if !matches.is_empty() {
            matches.sort_by_key(|command| !command.token.to_lowercase().starts_with(&prefix));
            return matches
                .into_iter()
                .map(|command| (command.token.clone(), command.description.clone()))
                .collect();
        }
    }
    if before.starts_with('$') && !before.contains(char::is_whitespace) {
        let prefix = before[1..].to_lowercase();
        return cached_skills_for_dir(current_dir)
            .into_iter()
            .filter(|(name, _)| name.to_lowercase().starts_with(&prefix))
            .map(|(name, desc)| (format!("${name}"), desc))
            .collect();
    }
    let start = chars[..cursor]
        .iter()
        .rposition(|c| c.is_whitespace())
        .map_or(0, |index| index + 1);
    if chars.get(start) == Some(&'@') {
        let query: String = chars[start..cursor].iter().collect();
        return cached_mentions_for_query(&query, current_dir);
    }
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrap_input_visual_handles_newlines_and_thai_marks() {
        let chars: Vec<char> = "สวัสดี\nโลก".chars().collect();
        let (rows, row, col) = wrap_input_visual_into_rows(&chars, 20, chars.len());
        assert_eq!(rows, vec!["สวัสดี".to_string(), "โลก".to_string()]);
        assert_eq!(row, 1);
        assert_eq!(col, 3);
    }

    #[test]
    fn match_composer_suggestions_matches_slash_commands() {
        let chars: Vec<char> = "/res".chars().collect();
        let results = match_composer_suggestions(&chars, chars.len(), Path::new("."));
        assert!(results.iter().any(|(token, _)| token == "/resume"));

        let chars_r: Vec<char> = "/r".chars().collect();
        let results_r = match_composer_suggestions(&chars_r, chars_r.len(), Path::new("."));
        let resume_pos = results_r.iter().position(|(t, _)| t == "/resume");
        let retry_pos = results_r.iter().position(|(t, _)| t == "/retry");
        assert!(resume_pos.is_some() && retry_pos.is_some());
        assert!(resume_pos.unwrap() < retry_pos.unwrap());
    }

    #[test]
    fn match_composer_suggestions_matches_plan_list_order_and_subcommand() {
        let chars_p: Vec<char> = "/p".chars().collect();
        let results_p = match_composer_suggestions(&chars_p, chars_p.len(), Path::new("."));
        let plan_idx = results_p.iter().position(|(t, _)| t == "/plan");
        let plan_list_idx = results_p.iter().position(|(t, _)| t == "/plan list");
        assert!(plan_idx.is_some());
        assert!(plan_list_idx.is_some());
        assert_eq!(plan_list_idx.unwrap(), plan_idx.unwrap() + 1);

        let chars_plan_space: Vec<char> = "/plan ".chars().collect();
        let results_plan =
            match_composer_suggestions(&chars_plan_space, chars_plan_space.len(), Path::new("."));
        assert_eq!(
            results_plan.first().map(|(t, _)| t.as_str()),
            Some("/plan list")
        );
    }
}
