use std::{
    collections::BTreeMap,
    fs,
    io::Write as _,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
};

use grep_regex::RegexMatcherBuilder;
use grep_searcher::{SearcherBuilder, Sink, SinkMatch};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use similar::{ChangeTag, TextDiff};
use thiserror::Error;

use crate::{Capability, MintConfig, SafetyError, assert_path_capability};

const IGNORED_DIRECTORIES: &[&str] = &[
    // VCS
    ".git",
    // Build outputs
    "build",
    "dist",
    "out",
    "target",
    // Dependencies
    "node_modules",
    ".cargo",
    ".rustup",
    // Caches
    ".cache",
    ".npm",
    ".yarn",
    ".pnpm-store",
    ".gem",
    ".bundle",
    ".gradle",
    ".m2",
    "__pycache__",
    ".mypy_cache",
    ".pytest_cache",
    ".ruff_cache",
    // Virtual environments
    ".venv",
    "venv",
    ".env",
    ".conda",
    // Media / personal folders (common in home dir)
    "Pictures",
    "Videos",
    "Music",
    "Downloads",
    "Trash",
    // Toolchains / runtimes
    ".local",
    ".nvm",
    ".rbenv",
    ".pyenv",
    ".asdf",
    "snap",
    ".steam",
    ".wine",
    // IDE / editor state
    ".idea",
    ".vscode",
];

/// File extensions that are almost certainly binary or media — not worth
/// regex-searching for text patterns. Skipping them early avoids wasting
/// time opening large blobs and burning CPU on backtracking.
const BINARY_EXTENSIONS: &[&str] = &[
    // Images (binary raster — SVG is XML text and intentionally excluded)
    "png", "jpg", "jpeg", "gif", "webp", "bmp", "ico", "tiff", "avif", // Video / audio
    "mp4", "avi", "mkv", "mov", "webm", "mp3", "wav", "flac", "ogg", "m4a", // Archives
    "zip", "tar", "gz", "bz2", "xz", "7z", "rar", // Compiled / binary
    "so", "dylib", "dll", "exe", "bin", "o", "a", "wasm", // Documents (non-text)
    "pdf", "docx", "xlsx", "pptx", "odt", // Databases / blobs
    "db", "sqlite", "sqlite3", "rdb", // Fonts
    "ttf", "otf", "woff",
    "woff2",
    // NOTE: .lock files (Cargo.lock, package-lock.json) are plain text and
    // intentionally NOT skipped — agents may need to verify dependency versions.
];

/// Maximum file size to regex-search. Files larger than this are skipped
/// to avoid spending CPU on minified bundles, generated assets, or large
/// data files that are unlikely to contain meaningful source patterns.
/// Set to 2 MB (not 1 MB) so that large-but-legitimate text files such as
/// Cargo.lock or package-lock.json are still searchable.
const MAX_SEARCHABLE_FILE_BYTES: u64 = 2_000_000; // 2 MB

#[derive(Debug, Error)]
pub enum CodeInspectionError {
    #[error(transparent)]
    Safety(#[from] SafetyError),
    #[error("unable to read {path}: {source}")]
    Read {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("path is not a file: {0}")]
    NotAFile(PathBuf),
    #[error("unable to write {path}: {source}")]
    Write {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("edit request must contain at least one file")]
    EmptyEditRequest,
    #[error("approval token does not match the proposed edit")]
    InvalidApprovalToken,
    #[error("file changed after approval proposal: {0}")]
    StaleProposal(PathBuf),
    #[error("patch hunk {index} old text was not found in {path}")]
    PatchTextNotFound { path: PathBuf, index: usize },
    #[error(
        "patch hunk {index} old text matches {occurrences} locations in {path}; \
         supply more surrounding context to make it unique, or set replaceAll to replace all of them"
    )]
    AmbiguousPatchText {
        path: PathBuf,
        index: usize,
        occurrences: usize,
    },
    #[error("edit path escapes workspace root: {0}")]
    OutsideWorkspace(PathBuf),
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CodeFile {
    pub path: PathBuf,
    pub size: u64,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CodeSearchHit {
    pub path: PathBuf,
    pub line: usize,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RepositorySummary {
    pub root: PathBuf,
    pub file_count: usize,
    pub total_bytes: u64,
    pub extensions: BTreeMap<String, usize>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CodePlan {
    pub task: String,
    pub root: PathBuf,
    pub inspect_files: Vec<PathBuf>,
    pub steps: Vec<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CodeEdit {
    pub path: PathBuf,
    pub content: String,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CodePatchHunk {
    pub old_text: String,
    pub new_text: String,
    /// Replace every occurrence of `old_text` instead of requiring it to be
    /// unique. Defaults to `false`, matching the safer default of rejecting
    /// ambiguous matches rather than silently editing the wrong one.
    #[serde(default)]
    pub replace_all: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CodeEditPreview {
    pub path: PathBuf,
    pub existed: bool,
    pub before_sha256: String,
    pub after_sha256: String,
    pub diff: String,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CodeEditProposal {
    pub approval_required: bool,
    pub approval_token: String,
    pub edits: Vec<CodeEditPreview>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AppliedCodeEdit {
    pub path: PathBuf,
    pub created: bool,
    pub bytes_written: usize,
}

pub fn list_code_files(
    root: &Path,
    limit: usize,
    config: &MintConfig,
) -> Result<Vec<CodeFile>, CodeInspectionError> {
    let root = assert_path_capability(root, Capability::Read, config)?;
    let root_buf = root.clone();
    let mut files = Vec::new();
    let walker = ignore::WalkBuilder::new(&root)
        .hidden(false)
        .git_ignore(true)
        .ignore(true)
        .filter_entry(move |entry| !contains_ignored_directory(entry.path(), &root_buf))
        .build();

    for result in walker {
        if files.len() >= limit.max(1) {
            break;
        }
        let entry = match result {
            Ok(e) => e,
            Err(_) => continue,
        };
        let path = entry.path();
        if path.is_file() {
            if let Ok(metadata) = path.metadata() {
                files.push(CodeFile {
                    path: path.to_path_buf(),
                    size: metadata.len(),
                });
            }
        }
    }
    Ok(files)
}

pub fn read_code_file(
    path: &Path,
    start_line: usize,
    end_line: usize,
    config: &MintConfig,
) -> Result<String, CodeInspectionError> {
    let path = assert_path_capability(path, Capability::Read, config)?;
    if !path.is_file() {
        return Err(CodeInspectionError::NotAFile(path));
    }
    let raw = fs::read_to_string(&path).map_err(|source| CodeInspectionError::Read {
        path: path.clone(),
        source,
    })?;
    let total_lines = raw.lines().count();
    let first = start_line.max(1);
    let last = end_line.max(first);
    let body = raw
        .lines()
        .enumerate()
        .filter(|(index, _)| {
            let line = index + 1;
            line >= first && line <= last
        })
        .map(|(index, line)| format!("{:>6} | {line}", index + 1))
        .collect::<Vec<_>>()
        .join("\n");

    // Without this, a truncated read looks identical to "this is the whole
    // file" — the caller (model or human) has no signal that more content
    // exists, or what range to ask for next.
    if last < total_lines {
        let chunk_size = (last - first + 1).max(240);
        let next_end = (last + chunk_size).min(total_lines);
        Ok(format!(
            "{body}\n\n[Showing lines {first}-{last} of {total_lines} total lines — the rest of \
             the file was NOT included. To continue reading, call read_file again with \
             startLine={}, endLine={next_end}.]",
            last + 1,
        ))
    } else {
        Ok(body)
    }
}

struct SearchHitSink<'a> {
    path: &'a Path,
    hits: &'a mut Vec<CodeSearchHit>,
    limit: usize,
}

impl<'a> Sink for SearchHitSink<'a> {
    type Error = std::io::Error;

    fn matched(
        &mut self,
        _searcher: &grep_searcher::Searcher,
        mat: &SinkMatch<'_>,
    ) -> Result<bool, Self::Error> {
        let line = mat.line_number().unwrap_or(0) as usize;
        let text = String::from_utf8_lossy(mat.bytes()).trim().to_owned();
        self.hits.push(CodeSearchHit {
            path: self.path.to_path_buf(),
            line,
            text,
        });
        Ok(self.hits.len() < self.limit)
    }
}

pub fn search_code(
    root: &Path,
    query: &str,
    limit: usize,
    config: &MintConfig,
) -> Result<Vec<CodeSearchHit>, CodeInspectionError> {
    let root = assert_path_capability(root, Capability::Read, config)?;
    if query.trim().is_empty() || limit == 0 {
        return Ok(Vec::new());
    }
    let escaped = regex::escape(query);
    let matcher = match RegexMatcherBuilder::new()
        .case_insensitive(true)
        .build(&escaped)
    {
        Ok(m) => m,
        Err(_) => return Ok(Vec::new()),
    };

    let root_buf = root.clone();
    let mut builder = ignore::WalkBuilder::new(&root);
    builder
        .hidden(false)
        .git_ignore(true)
        .ignore(true)
        .filter_entry(move |entry| !contains_ignored_directory(entry.path(), &root_buf));

    let stop = Arc::new(AtomicBool::new(false));
    let hit_count = Arc::new(AtomicUsize::new(0));
    let hits = Arc::new(Mutex::new(Vec::new()));

    builder.build_parallel().run(|| {
        let stop = Arc::clone(&stop);
        let hit_count = Arc::clone(&hit_count);
        let hits = Arc::clone(&hits);
        let matcher = matcher.clone();
        let mut searcher = SearcherBuilder::new().build();

        Box::new(move |entry_result| {
            if stop.load(Ordering::Relaxed) {
                return ignore::WalkState::Quit;
            }

            let entry = match entry_result {
                Ok(e) => e,
                Err(_) => return ignore::WalkState::Continue,
            };

            if entry.file_type().map_or(false, |ft| ft.is_file()) {
                let path = entry.path();

                // Skip binary/media files by extension — opening them and
                // running regex matching would waste CPU with zero benefit.
                if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
                    if BINARY_EXTENSIONS.contains(&ext.to_ascii_lowercase().as_str()) {
                        return ignore::WalkState::Continue;
                    }
                }

                // Skip files that are too large (minified bundles, generated
                // assets, etc.) to avoid unnecessary I/O and regex work.
                if let Ok(metadata) = std::fs::metadata(path) {
                    if metadata.len() > MAX_SEARCHABLE_FILE_BYTES {
                        return ignore::WalkState::Continue;
                    }
                }

                let current = hit_count.load(Ordering::Relaxed);
                if current >= limit {
                    stop.store(true, Ordering::Relaxed);
                    return ignore::WalkState::Quit;
                }

                let mut file_hits = Vec::new();
                let remaining = limit.saturating_sub(current);
                let mut sink = SearchHitSink {
                    path,
                    hits: &mut file_hits,
                    limit: remaining,
                };

                let _ = searcher.search_path(&matcher, path, &mut sink);

                if !file_hits.is_empty() {
                    let mut guard = hits.lock().unwrap();
                    for hit in file_hits {
                        if guard.len() < limit {
                            guard.push(hit);
                        }
                    }
                    let total = guard.len();
                    hit_count.store(total, Ordering::Relaxed);
                    if total >= limit {
                        stop.store(true, Ordering::Relaxed);
                        return ignore::WalkState::Quit;
                    }
                }
            }

            ignore::WalkState::Continue
        })
    });

    let mut final_hits = match Arc::try_unwrap(hits) {
        Ok(mutex) => mutex.into_inner().unwrap(),
        Err(arc) => arc.lock().unwrap().clone(),
    };
    final_hits.truncate(limit);
    final_hits.sort_by(|a, b| a.path.cmp(&b.path).then_with(|| a.line.cmp(&b.line)));
    Ok(final_hits)
}

pub fn repository_summary(
    root: &Path,
    config: &MintConfig,
) -> Result<RepositorySummary, CodeInspectionError> {
    let root = assert_path_capability(root, Capability::Read, config)?;
    let files = list_code_files(&root, usize::MAX, config)?;
    let mut extensions = BTreeMap::new();
    for file in &files {
        let extension = file
            .path
            .extension()
            .and_then(|value| value.to_str())
            .unwrap_or("<none>")
            .to_lowercase();
        *extensions.entry(extension).or_insert(0) += 1;
    }
    Ok(RepositorySummary {
        root,
        file_count: files.len(),
        total_bytes: files.iter().map(|file| file.size).sum(),
        extensions,
    })
}

pub fn inspect_code_plan(
    task: impl Into<String>,
    root: &Path,
    inspect_files: Vec<PathBuf>,
    config: &MintConfig,
) -> Result<CodePlan, CodeInspectionError> {
    let root = assert_path_capability(root, Capability::Read, config)?;
    let inspect_files = inspect_files
        .into_iter()
        .map(|path| workspace_path(&root, &path, Capability::Read, config))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(CodePlan {
        task: task.into(),
        root,
        inspect_files,
        steps: vec![
            "Inspect repository summary and relevant files".into(),
            "Search for affected symbols and behavior contracts".into(),
            "Propose scoped edits and verification commands".into(),
            "Require explicit approval before shell execution or file writes".into(),
        ],
    })
}

pub fn build_code_patch(
    root: &Path,
    path: PathBuf,
    hunks: &[CodePatchHunk],
    config: &MintConfig,
) -> Result<CodeEdit, CodeInspectionError> {
    let root = assert_path_capability(root, Capability::Write, config)?;
    let path = workspace_path(&root, &path, Capability::Write, config)?;
    let mut content = read_existing_content(&path)?;
    for (index, hunk) in hunks.iter().enumerate() {
        content = apply_patch_hunk(&content, hunk, &path, index + 1)?;
    }
    Ok(CodeEdit { path, content })
}

#[derive(Debug, Clone)]
struct FileLineSpan<'a> {
    start: usize,
    content_end: usize,
    full_end: usize,
    text: &'a str,
}

fn split_file_line_spans(content: &str) -> Vec<FileLineSpan<'_>> {
    let mut spans = Vec::new();
    let mut pos = 0;
    let bytes = content.as_bytes();
    while pos < bytes.len() {
        if let Some(rel_nl) = content[pos..].find('\n') {
            let nl_idx = pos + rel_nl;
            let content_end = if nl_idx > pos && bytes[nl_idx - 1] == b'\r' {
                nl_idx - 1
            } else {
                nl_idx
            };
            spans.push(FileLineSpan {
                start: pos,
                content_end,
                full_end: nl_idx + 1,
                text: &content[pos..content_end],
            });
            pos = nl_idx + 1;
        } else {
            let content_end = if bytes.last() == Some(&b'\r') {
                bytes.len() - 1
            } else {
                bytes.len()
            };
            spans.push(FileLineSpan {
                start: pos,
                content_end,
                full_end: bytes.len(),
                text: &content[pos..content_end],
            });
            break;
        }
    }
    spans
}

fn split_patch_lines(text: &str) -> (Vec<&str>, bool) {
    let stripped = text
        .strip_suffix("\r\n")
        .or_else(|| text.strip_suffix('\n'));
    let has_trailing_newline = stripped.is_some();
    let body = stripped.unwrap_or(text);
    if body.is_empty() {
        return (Vec::new(), has_trailing_newline);
    }
    let lines = body
        .split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
        .collect();
    (lines, has_trailing_newline)
}

fn leading_indent_width(s: &str) -> usize {
    s.chars()
        .take_while(|c| *c == ' ' || *c == '\t')
        .map(|c| if c == '\t' { 4 } else { 1 })
        .sum()
}

fn leading_whitespace_prefix(s: &str) -> &str {
    let byte_len: usize = s
        .chars()
        .take_while(|c| *c == ' ' || *c == '\t')
        .map(char::len_utf8)
        .sum();
    &s[..byte_len]
}

fn reindent_replacement_lines(
    matched_spans: &[FileLineSpan<'_>],
    old_lines: &[&str],
    new_lines: &[&str],
) -> Vec<String> {
    // Find the first non-empty line pair to anchor the indentation delta
    let anchor = matched_spans
        .iter()
        .zip(old_lines.iter())
        .find(|(span, old)| !span.text.trim().is_empty() && !old.trim().is_empty());

    let Some((anchor_span, anchor_old)) = anchor else {
        return new_lines.iter().map(|s| (*s).to_string()).collect();
    };

    let file_prefix = leading_whitespace_prefix(anchor_span.text);
    let old_prefix = leading_whitespace_prefix(anchor_old);
    if file_prefix == old_prefix {
        return new_lines.iter().map(|s| (*s).to_string()).collect();
    }

    let file_width = leading_indent_width(anchor_span.text);
    let old_width = leading_indent_width(anchor_old);
    let uses_tabs = file_prefix.contains('\t');

    new_lines
        .iter()
        .map(|line| {
            if line.trim().is_empty() {
                return String::new();
            }
            if !uses_tabs
                && !old_prefix.contains('\t')
                && let Some(rest) = line.strip_prefix(old_prefix)
            {
                return format!("{file_prefix}{rest}");
            }
            let line_prefix = leading_whitespace_prefix(line);
            let rest = &line[line_prefix.len()..];
            let line_width = leading_indent_width(line);
            let target_width = if file_width >= old_width {
                line_width + (file_width - old_width)
            } else {
                line_width.saturating_sub(old_width - file_width)
            };
            let new_prefix = if uses_tabs {
                let tabs = target_width / 4;
                let spaces = target_width % 4;
                format!("{}{}", "\t".repeat(tabs), " ".repeat(spaces))
            } else {
                " ".repeat(target_width)
            };
            format!("{new_prefix}{rest}")
        })
        .collect()
}

fn replace_matched_line_windows<F>(
    content: &str,
    spans: &[FileLineSpan<'_>],
    matches: &[usize],
    window_len: usize,
    replace_all: bool,
    old_has_trailing_nl: bool,
    new_has_trailing_nl: bool,
    line_sep: &str,
    path: &Path,
    hunk_index: usize,
    mut build_lines: F,
) -> Result<String, CodeInspectionError>
where
    F: FnMut(&[FileLineSpan<'_>]) -> Vec<String>,
{
    if matches.len() > 1 && !replace_all {
        return Err(CodeInspectionError::AmbiguousPatchText {
            path: path.to_path_buf(),
            index: hunk_index,
            occurrences: matches.len(),
        });
    }
    let mut out = content.to_string();
    let targets = if replace_all { matches } else { &matches[..1] };
    for &start_idx in targets.iter().rev() {
        let end_idx = start_idx + window_len - 1;
        let matched_slice = &spans[start_idx..=end_idx];
        let replacement_lines = build_lines(matched_slice);
        let byte_start = spans[start_idx].start;
        let (byte_end, append_trailing_sep) = if old_has_trailing_nl {
            let has_nl_in_file = spans[end_idx].full_end > spans[end_idx].content_end;
            (
                spans[end_idx].full_end,
                new_has_trailing_nl || has_nl_in_file,
            )
        } else {
            (spans[end_idx].content_end, false)
        };
        let mut replacement = replacement_lines.join(line_sep);
        if append_trailing_sep && !replacement_lines.is_empty() {
            replacement.push_str(line_sep);
        }
        out.replace_range(byte_start..byte_end, &replacement);
    }
    Ok(out)
}

/// Applies a single `CodePatchHunk` using a 3-Tier fallback strategy (Claude Code / Cursor pattern):
/// 1. Tier 1: Exact substring match.
/// 2. Tier 2: Line-trimmed & CRLF-normalized match (exact leading indentation required, ignores trailing whitespace & `\r\n` vs `\n`).
/// 3. Tier 3: Indentation-flexible block match (preserves relative indentation structure and auto-reindents `new_text` to match the file).
fn apply_patch_hunk(
    content: &str,
    hunk: &CodePatchHunk,
    path: &Path,
    hunk_index: usize,
) -> Result<String, CodeInspectionError> {
    // Tier 1: Exact byte-for-byte substring match
    let exact_occurrences = if hunk.old_text.is_empty() {
        0
    } else {
        content.matches(hunk.old_text.as_str()).count()
    };
    if exact_occurrences == 1 || (exact_occurrences > 1 && hunk.replace_all) {
        return Ok(if hunk.replace_all {
            content.replace(&hunk.old_text, &hunk.new_text)
        } else {
            content.replacen(&hunk.old_text, &hunk.new_text, 1)
        });
    }
    if exact_occurrences > 1 {
        return Err(CodeInspectionError::AmbiguousPatchText {
            path: path.to_path_buf(),
            index: hunk_index,
            occurrences: exact_occurrences,
        });
    }

    let spans = split_file_line_spans(content);
    let (old_lines, old_has_trailing_nl) = split_patch_lines(&hunk.old_text);
    if old_lines.is_empty() || spans.len() < old_lines.len() {
        return Err(CodeInspectionError::PatchTextNotFound {
            path: path.to_path_buf(),
            index: hunk_index,
        });
    }

    let (new_lines, new_has_trailing_nl) = split_patch_lines(&hunk.new_text);
    let line_sep = if content.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let window_len = old_lines.len();

    // Tier 2: Line-trimmed & CRLF-normalized match (exact leading whitespace preserved)
    let mut tier2_matches: Vec<usize> = Vec::new();
    let mut i = 0;
    while i + window_len <= spans.len() {
        let matched = spans[i..i + window_len]
            .iter()
            .zip(old_lines.iter())
            .all(|(span, old)| span.text.trim_end() == old.trim_end());
        if matched {
            tier2_matches.push(i);
            i += window_len;
        } else {
            i += 1;
        }
    }

    if !tier2_matches.is_empty() {
        return replace_matched_line_windows(
            content,
            &spans,
            &tier2_matches,
            window_len,
            hunk.replace_all,
            old_has_trailing_nl,
            new_has_trailing_nl,
            line_sep,
            path,
            hunk_index,
            |_| new_lines.iter().map(|s| (*s).to_string()).collect(),
        );
    }

    // Tier 3: Indentation-flexible match (requires at least one non-empty line and consistent relative indent)
    let has_non_empty = old_lines.iter().any(|l| !l.trim().is_empty());
    if has_non_empty {
        let mut tier3_matches: Vec<usize> = Vec::new();
        let mut idx = 0;
        while idx + window_len <= spans.len() {
            let candidate = &spans[idx..idx + window_len];
            let text_matches = candidate
                .iter()
                .zip(old_lines.iter())
                .all(|(span, old)| span.text.trim() == old.trim());
            if text_matches {
                // Verify consistent relative indentation across non-empty lines
                let mut deltas: Vec<isize> = Vec::new();
                for (span, old) in candidate.iter().zip(old_lines.iter()) {
                    if !span.text.trim().is_empty() {
                        let fw = leading_indent_width(span.text) as isize;
                        let ow = leading_indent_width(old) as isize;
                        deltas.push(fw - ow);
                    }
                }
                let relative_indent_consistent = deltas
                    .first()
                    .is_some_and(|first| deltas.iter().all(|d| *d == *first));
                if relative_indent_consistent {
                    tier3_matches.push(idx);
                    idx += window_len;
                    continue;
                }
            }
            idx += 1;
        }

        if !tier3_matches.is_empty() {
            return replace_matched_line_windows(
                content,
                &spans,
                &tier3_matches,
                window_len,
                hunk.replace_all,
                old_has_trailing_nl,
                new_has_trailing_nl,
                line_sep,
                path,
                hunk_index,
                |matched_slice| reindent_replacement_lines(matched_slice, &old_lines, &new_lines),
            );
        }
    }

    Err(CodeInspectionError::PatchTextNotFound {
        path: path.to_path_buf(),
        index: hunk_index,
    })
}

pub fn propose_code_edits(
    root: &Path,
    edits: &[CodeEdit],
    config: &MintConfig,
) -> Result<CodeEditProposal, CodeInspectionError> {
    if edits.is_empty() {
        return Err(CodeInspectionError::EmptyEditRequest);
    }
    let root = assert_path_capability(root, Capability::Write, config)?;
    let previews = prepare_edits(&root, edits, config)?;
    Ok(CodeEditProposal {
        approval_required: true,
        approval_token: approval_token(&root, &previews),
        edits: previews,
    })
}

pub fn apply_code_edits(
    root: &Path,
    edits: &[CodeEdit],
    approval_token_value: &str,
    config: &MintConfig,
) -> Result<Vec<AppliedCodeEdit>, CodeInspectionError> {
    let proposal = propose_code_edits(root, edits, config)?;
    if proposal.approval_token != approval_token_value {
        return Err(CodeInspectionError::InvalidApprovalToken);
    }
    let root = assert_path_capability(root, Capability::Write, config)?;
    let prepared = prepare_edits(&root, edits, config)?;
    for preview in &prepared {
        let current = read_optional_content(&preview.path)?;
        if sha256(&current) != preview.before_sha256 {
            return Err(CodeInspectionError::StaleProposal(preview.path.clone()));
        }
    }
    let mut applied = Vec::new();
    for (edit, preview) in edits.iter().zip(prepared) {
        let pending = crate::system::workspace_history::begin_edit(&root, &preview.path).map_err(
            |message| CodeInspectionError::Write {
                path: preview.path.clone(),
                source: std::io::Error::other(message),
            },
        )?;
        if sha256(&read_optional_content(&preview.path)?) != preview.before_sha256 {
            return Err(CodeInspectionError::StaleProposal(preview.path.clone()));
        }
        if let Some(parent) = preview.path.parent() {
            fs::create_dir_all(parent).map_err(|source| CodeInspectionError::Write {
                path: parent.to_path_buf(),
                source,
            })?;
        }
        write_atomic(&preview.path, &edit.content)?;
        pending
            .commit()
            .map_err(|message| CodeInspectionError::Write {
                path: preview.path.clone(),
                source: std::io::Error::other(message),
            })?;
        applied.push(AppliedCodeEdit {
            path: preview.path,
            created: !preview.existed,
            bytes_written: edit.content.len(),
        });
    }
    Ok(applied)
}

fn prepare_edits(
    root: &Path,
    edits: &[CodeEdit],
    config: &MintConfig,
) -> Result<Vec<CodeEditPreview>, CodeInspectionError> {
    edits
        .iter()
        .map(|edit| {
            let path = workspace_path(root, &edit.path, Capability::Write, config)?;
            let existed = path.exists();
            let previous = read_optional_content(&path)?;
            Ok(CodeEditPreview {
                path: path.clone(),
                existed,
                before_sha256: sha256(&previous),
                after_sha256: sha256(&edit.content),
                diff: full_file_diff(&path, &previous, &edit.content),
            })
        })
        .collect()
}

fn workspace_path(
    root: &Path,
    path: &Path,
    capability: Capability,
    config: &MintConfig,
) -> Result<PathBuf, CodeInspectionError> {
    let path = assert_path_capability(&root.join(path), capability, config)?;
    if !path.starts_with(root) {
        return Err(CodeInspectionError::OutsideWorkspace(path));
    }
    Ok(path)
}

/// Writes `content` to `path` atomically: writes to a temp file in the same
/// directory (guaranteeing the same filesystem, required for an atomic rename),
/// `fsync`s it for durability, then renames it onto `path`. A crash or power
/// loss mid-write leaves either the old file or the new file intact, never a
/// truncated/corrupted one. Best-effort cleans up the temp file on failure.
fn write_atomic(path: &Path, content: &str) -> Result<(), CodeInspectionError> {
    let write_error = |source: std::io::Error| CodeInspectionError::Write {
        path: path.to_path_buf(),
        source,
    };
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let file_name = path
        .file_name()
        .ok_or_else(|| {
            write_error(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "path has no file name",
            ))
        })?
        .to_string_lossy();
    let tmp_path = parent.join(format!(".{file_name}.mint-tmp-{}", std::process::id()));

    let result = (|| -> std::io::Result<()> {
        let mut file = fs::File::create(&tmp_path)?;
        file.write_all(content.as_bytes())?;
        file.sync_all()
    })();

    match result {
        Ok(()) => fs::rename(&tmp_path, path).map_err(write_error),
        Err(source) => {
            let _ = fs::remove_file(&tmp_path);
            Err(write_error(source))
        }
    }
}

fn read_existing_content(path: &Path) -> Result<String, CodeInspectionError> {
    if !path.is_file() {
        return Err(CodeInspectionError::NotAFile(path.to_path_buf()));
    }
    fs::read_to_string(path).map_err(|source| CodeInspectionError::Read {
        path: path.to_path_buf(),
        source,
    })
}

fn read_optional_content(path: &Path) -> Result<String, CodeInspectionError> {
    if path.exists() {
        read_existing_content(path)
    } else {
        Ok(String::new())
    }
}

fn approval_token(root: &Path, edits: &[CodeEditPreview]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"mint-code-edit-approval-v1\0");
    hasher.update(root.to_string_lossy().as_bytes());
    for edit in edits {
        hasher.update(b"\0");
        hasher.update(edit.path.to_string_lossy().as_bytes());
        hasher.update(b"\0");
        hasher.update(edit.before_sha256.as_bytes());
        hasher.update(b"\0");
        hasher.update(edit.after_sha256.as_bytes());
    }
    format!("{:x}", hasher.finalize())
}

fn sha256(content: &str) -> String {
    format!("{:x}", Sha256::digest(content.as_bytes()))
}

fn full_file_diff(path: &Path, previous: &str, next: &str) -> String {
    let label = path.display();
    let diff = TextDiff::from_lines(previous, next);
    let mut lines = vec![format!("--- a/{label}"), format!("+++ b/{label}")];

    for group in diff.grouped_ops(3) {
        let mut first = true;
        for op in group {
            if first {
                let old_start = op.old_range().start + 1;
                let old_len = op.old_range().len();
                let new_start = op.new_range().start + 1;
                let new_len = op.new_range().len();
                lines.push(format!(
                    "@@ -{old_start},{old_len} +{new_start},{new_len} @@"
                ));
                first = false;
            }
            for change in diff.iter_changes(&op) {
                let sign = match change.tag() {
                    ChangeTag::Delete => "-",
                    ChangeTag::Insert => "+",
                    ChangeTag::Equal => " ",
                };
                let content = change.value().trim_end_matches(&['\r', '\n'][..]);
                lines.push(format!("{sign}{content}"));
            }
        }
    }

    lines.join("\n")
}

fn contains_ignored_directory(path: &Path, root: &Path) -> bool {
    let relative = path.strip_prefix(root).unwrap_or(path);
    for component in relative.components() {
        if let std::path::Component::Normal(name) = component {
            if let Some(name_str) = name.to_str() {
                if IGNORED_DIRECTORIES.contains(&name_str) {
                    return true;
                }
            }
        }
    }
    false
}

pub fn parse_github_url(url: &str) -> Option<(String, String)> {
    let cleaned = url
        .trim()
        .trim_start_matches("https://")
        .trim_start_matches("http://")
        .trim_start_matches("www.")
        .trim_start_matches("github.com/");

    let parts: Vec<&str> = cleaned.split('/').collect();
    if parts.len() >= 2 {
        let owner = parts[0].to_string();
        let mut repo = parts[1].to_string();
        if repo.ends_with(".git") {
            repo = repo[..repo.len() - 4].to_string();
        }
        Some((owner, repo))
    } else {
        None
    }
}

pub async fn fetch_github_repo_summary(owner: &str, repo: &str) -> Result<String, String> {
    let client = crate::HTTP_CLIENT.clone();

    // 1. Fetch Repository Info
    let repo_url = format!("https://api.github.com/repos/{}/{}", owner, repo);
    let repo_resp = client
        .get(&repo_url)
        .header("User-Agent", "mint-core")
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !repo_resp.status().is_success() {
        return Err(format!(
            "Failed to fetch repository metadata: {}",
            repo_resp.status()
        ));
    }
    let repo_info: serde_json::Value = repo_resp.json().await.map_err(|e| e.to_string())?;

    let description = repo_info["description"]
        .as_str()
        .unwrap_or("No description provided.");
    let language = repo_info["language"].as_str().unwrap_or("Unknown");
    let stars = repo_info["stargazers_count"].as_u64().unwrap_or(0);
    let forks = repo_info["forks_count"].as_u64().unwrap_or(0);

    let mut topics_list = Vec::new();
    if let Some(topics) = repo_info["topics"].as_array() {
        for t in topics {
            if let Some(t_str) = t.as_str() {
                topics_list.push(t_str.to_string());
            }
        }
    }
    let topics_str = if topics_list.is_empty() {
        "None".to_string()
    } else {
        topics_list.join(", ")
    };

    // 2. Fetch Directory contents (top level)
    let contents_url = format!("https://api.github.com/repos/{}/{}/contents", owner, repo);
    let contents_resp = client
        .get(&contents_url)
        .header("User-Agent", "mint-core")
        .send()
        .await
        .map_err(|e| e.to_string())?;
    let mut file_tree = String::from("Unavailable");
    if contents_resp.status().is_success()
        && let Ok(contents_info) = contents_resp.json::<serde_json::Value>().await
        && let Some(arr) = contents_info.as_array()
    {
        let mut files = Vec::new();
        for item in arr {
            let name = item["name"].as_str().unwrap_or("");
            let r#type = item["type"].as_str().unwrap_or("");
            files.push(format!("- {} ({})", name, r#type));
        }
        file_tree = files.join("\n");
    }

    // 3. Fetch README.md
    let readme_url = format!("https://api.github.com/repos/{}/{}/readme", owner, repo);
    let readme_resp = client
        .get(&readme_url)
        .header("User-Agent", "mint-core")
        .send()
        .await
        .map_err(|e| e.to_string())?;
    let mut readme_text = String::from("No README available.");
    if readme_resp.status().is_success()
        && let Ok(readme_info) = readme_resp.json::<serde_json::Value>().await
        && let Some(content_b64) = readme_info["content"].as_str()
    {
        let cleaned_b64 = content_b64.replace(['\n', '\r'], "");
        use base64::{Engine as _, engine::general_purpose::STANDARD};
        if let Ok(decoded_bytes) = STANDARD.decode(cleaned_b64) {
            readme_text = String::from_utf8_lossy(&decoded_bytes).to_string();
        }
    }

    let summary = format!(
        "Repository: {}/{}\nDescription: {}\nPrimary Language: {}\nStars: {}\nForks: {}\nTopics: {}\n\nTop-level File Directory:\n{}\n\nREADME.md:\n{}",
        owner, repo, description, language, stars, forks, topics_str, file_tree, readme_text
    );

    Ok(summary)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config_for(root: &Path) -> MintConfig {
        MintConfig {
            allowed_read_paths: vec![root.to_path_buf()],
            allowed_write_paths: vec![root.to_path_buf()],
            blocked_paths: vec![],
            ..MintConfig::default()
        }
    }

    #[test]
    fn read_code_file_has_no_truncation_note_when_whole_file_fits() {
        let root = std::env::temp_dir().join("mint-code-tools-read-full");
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("small.txt"), "one\ntwo\nthree\n").unwrap();
        let content = read_code_file(&root.join("small.txt"), 1, 240, &config_for(&root)).unwrap();
        assert!(content.contains("one"));
        assert!(content.contains("three"));
        assert!(!content.contains("Showing lines"));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn read_code_file_notes_truncation_and_the_exact_next_range() {
        let root = std::env::temp_dir().join("mint-code-tools-read-truncated");
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let lines: Vec<String> = (1..=500).map(|n| format!("line{n}")).collect();
        fs::write(root.join("big.txt"), lines.join("\n") + "\n").unwrap();

        let content = read_code_file(&root.join("big.txt"), 1, 240, &config_for(&root)).unwrap();
        assert!(content.contains("line240"));
        assert!(
            !content.contains("line241"),
            "must not leak past the requested range"
        );
        assert!(content.contains("Showing lines 1-240 of 500 total lines"));
        assert!(content.contains("startLine=241, endLine=480"));

        // Following that exact guidance should reach the end without another
        // truncation note.
        let rest = read_code_file(&root.join("big.txt"), 241, 480, &config_for(&root)).unwrap();
        assert!(rest.contains("line480"));
        assert!(rest.contains("Showing lines 241-480 of 500 total lines"));
        let final_chunk =
            read_code_file(&root.join("big.txt"), 481, 500, &config_for(&root)).unwrap();
        assert!(final_chunk.contains("line500"));
        assert!(!final_chunk.contains("Showing lines"));

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn read_code_file_single_line_request_still_suggests_healthy_chunk() {
        let root = std::env::temp_dir().join("mint-code-tools-read-single-line");
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let lines: Vec<String> = (1..=500).map(|n| format!("line{n}")).collect();
        fs::write(root.join("big.txt"), lines.join("\n") + "\n").unwrap();

        // If a caller requests just 1 line, the guidance should still offer a healthy chunk (240 lines)
        let content = read_code_file(&root.join("big.txt"), 241, 241, &config_for(&root)).unwrap();
        assert!(content.contains("Showing lines 241-241 of 500 total lines"));
        assert!(content.contains("startLine=242, endLine=481"));

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn searches_text_files_and_skips_build_directories() {
        let root = std::env::temp_dir().join("mint-code-tools-search");
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("target")).unwrap();
        fs::write(root.join("main.rs"), "fn mint_tool() {}\n").unwrap();
        fs::write(root.join("target/generated.rs"), "mint_tool\n").unwrap();
        let hits = search_code(&root, "mint_tool", 10, &config_for(&root)).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].line, 1);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn lists_explicitly_requested_build_directory() {
        let root = std::env::temp_dir().join("mint-code-tools-explicit-out");
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("out")).unwrap();
        fs::write(root.join("out/index.html"), "<div>built</div>\n").unwrap();
        fs::write(root.join("main.rs"), "fn main() {}\n").unwrap();

        let config = config_for(&root);
        let repo_files = list_code_files(&root, 10, &config).unwrap();
        assert_eq!(repo_files.len(), 1);
        assert_eq!(repo_files[0].path, root.join("main.rs"));

        let out_files = list_code_files(&root.join("out"), 10, &config).unwrap();
        assert_eq!(out_files.len(), 1);
        assert_eq!(out_files[0].path, root.join("out/index.html"));

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn blocks_plan_files_outside_allowed_root() {
        let root = std::env::temp_dir().join("mint-code-tools-plan");
        fs::create_dir_all(&root).unwrap();
        let result = inspect_code_plan(
            "test",
            &root,
            vec![PathBuf::from("../../etc/passwd")],
            &config_for(&root),
        );
        assert!(matches!(result, Err(CodeInspectionError::Safety(_))));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn requires_matching_approval_token_before_writing() {
        let root = std::env::temp_dir().join("mint-code-tools-approval");
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let edit = CodeEdit {
            path: PathBuf::from("note.txt"),
            content: "approved\n".into(),
        };
        let config = config_for(&root);
        assert!(matches!(
            apply_code_edits(&root, std::slice::from_ref(&edit), "wrong", &config),
            Err(CodeInspectionError::InvalidApprovalToken)
        ));
        assert!(!root.join("note.txt").exists());
        let proposal = propose_code_edits(&root, std::slice::from_ref(&edit), &config).unwrap();
        apply_code_edits(&root, &[edit], &proposal.approval_token, &config).unwrap();
        assert_eq!(
            fs::read_to_string(root.join("note.txt")).unwrap(),
            "approved\n"
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn rejects_approved_edit_after_source_changes() {
        let root = std::env::temp_dir().join("mint-code-tools-stale");
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("note.txt"), "before\n").unwrap();
        let edit = CodeEdit {
            path: PathBuf::from("note.txt"),
            content: "after\n".into(),
        };
        let config = config_for(&root);
        let proposal = propose_code_edits(&root, std::slice::from_ref(&edit), &config).unwrap();
        fs::write(root.join("note.txt"), "changed elsewhere\n").unwrap();
        assert!(matches!(
            apply_code_edits(&root, &[edit], &proposal.approval_token, &config),
            Err(CodeInspectionError::InvalidApprovalToken)
                | Err(CodeInspectionError::StaleProposal(_))
        ));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn patch_replaces_unique_text_once() {
        let root = std::env::temp_dir().join("mint-code-tools-patch-unique");
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("note.txt"), "one two\n").unwrap();
        let edit = build_code_patch(
            &root,
            PathBuf::from("note.txt"),
            &[CodePatchHunk {
                old_text: "one".into(),
                new_text: "three".into(),
                replace_all: false,
            }],
            &config_for(&root),
        )
        .unwrap();
        assert_eq!(edit.content, "three two\n");
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn patch_rejects_ambiguous_old_text_by_default() {
        let root = std::env::temp_dir().join("mint-code-tools-patch-ambiguous");
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("note.txt"), "one one\n").unwrap();
        let error = build_code_patch(
            &root,
            PathBuf::from("note.txt"),
            &[CodePatchHunk {
                old_text: "one".into(),
                new_text: "two".into(),
                replace_all: false,
            }],
            &config_for(&root),
        )
        .unwrap_err();
        assert!(matches!(
            error,
            CodeInspectionError::AmbiguousPatchText { occurrences: 2, .. }
        ));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn patch_replace_all_replaces_every_occurrence() {
        let root = std::env::temp_dir().join("mint-code-tools-patch-replace-all");
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("note.txt"), "one one\n").unwrap();
        let edit = build_code_patch(
            &root,
            PathBuf::from("note.txt"),
            &[CodePatchHunk {
                old_text: "one".into(),
                new_text: "two".into(),
                replace_all: true,
            }],
            &config_for(&root),
        )
        .unwrap();
        assert_eq!(edit.content, "two two\n");
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn blocks_edit_paths_outside_workspace_even_when_policy_allows_them() {
        let root = std::env::temp_dir().join("mint-code-tools-workspace");
        fs::create_dir_all(&root).unwrap();
        let config = MintConfig {
            allowed_write_paths: vec![std::env::temp_dir()],
            blocked_paths: vec![],
            ..MintConfig::default()
        };
        let result = propose_code_edits(
            &root,
            &[CodeEdit {
                path: PathBuf::from("../outside.txt"),
                content: "blocked".into(),
            }],
            &config,
        );
        assert!(matches!(
            result,
            Err(CodeInspectionError::OutsideWorkspace(_))
        ));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn search_code_respects_limit_and_finds_across_files() {
        let root = std::env::temp_dir().join("mint-code-tools-search-multi");
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("src")).unwrap();
        fs::write(
            root.join("src/a.rs"),
            "let keyword = 1;\nlet keyword = 2;\n",
        )
        .unwrap();
        fs::write(
            root.join("src/b.rs"),
            "let keyword = 3;\nlet keyword = 4;\n",
        )
        .unwrap();

        let config = config_for(&root);
        let hits = search_code(&root, "keyword", 3, &config).unwrap();
        assert_eq!(hits.len(), 3);

        let hits_all = search_code(&root, "keyword", 10, &config).unwrap();
        assert_eq!(hits_all.len(), 4);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn patch_matches_with_trailing_whitespace_and_crlf_differences() {
        let root = std::env::temp_dir().join("mint-code-tools-patch-tier2");
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        // File has CRLF line endings and trailing spaces on line 2
        fs::write(
            root.join("app.rs"),
            "fn compute() {\r\n    let x = 10;   \r\n    let y = 20;\r\n}\r\n",
        )
        .unwrap();

        let edit = build_code_patch(
            &root,
            PathBuf::from("app.rs"),
            &[CodePatchHunk {
                old_text: "    let x = 10;\n    let y = 20;".into(),
                new_text: "    let x = 100;\n    let y = 200;".into(),
                replace_all: false,
            }],
            &config_for(&root),
        )
        .unwrap();

        assert_eq!(
            edit.content,
            "fn compute() {\r\n    let x = 100;\r\n    let y = 200;\r\n}\r\n"
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn patch_matches_with_indentation_shift_and_reindents_new_text() {
        let root = std::env::temp_dir().join("mint-code-tools-patch-tier3");
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        // File is indented by 8 spaces inside an impl block
        fs::write(
            root.join("service.rs"),
            "impl Service {\n    fn run(&self) {\n        if self.ready {\n            self.execute();\n        }\n    }\n}\n",
        )
        .unwrap();

        // Model supplied hunk with only 2-space base indent instead of 8-space base indent
        let edit = build_code_patch(
            &root,
            PathBuf::from("service.rs"),
            &[CodePatchHunk {
                old_text: "  if self.ready {\n      self.execute();\n  }".into(),
                new_text: "  if self.ready {\n      self.prepare();\n      self.execute();\n  }"
                    .into(),
                replace_all: false,
            }],
            &config_for(&root),
        )
        .unwrap();

        assert_eq!(
            edit.content,
            "impl Service {\n    fn run(&self) {\n        if self.ready {\n            self.prepare();\n            self.execute();\n        }\n    }\n}\n"
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn patch_fuzzy_tiers_still_reject_ambiguous_matches() {
        let root = std::env::temp_dir().join("mint-code-tools-patch-tier3-ambiguous");
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        fs::write(
            root.join("dup.rs"),
            "fn a() {\n    let val = 1;\n}\nfn b() {\n        let val = 1;\n}\n",
        )
        .unwrap();

        let err = build_code_patch(
            &root,
            PathBuf::from("dup.rs"),
            &[CodePatchHunk {
                old_text: "  let val = 1;".into(),
                new_text: "  let val = 2;".into(),
                replace_all: false,
            }],
            &config_for(&root),
        )
        .unwrap_err();

        assert!(matches!(
            err,
            CodeInspectionError::AmbiguousPatchText { occurrences: 2, .. }
        ));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn patch_reindents_pure_tabs_cleanly_when_hunk_uses_spaces() {
        let root = std::env::temp_dir().join("mint-code-tools-patch-tabs");
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        fs::write(
            root.join("tabs.go"),
            "func run() {\n\tif ready {\n\t\texecute()\n\t}\n}\n",
        )
        .unwrap();

        let edit = build_code_patch(
            &root,
            PathBuf::from("tabs.go"),
            &[CodePatchHunk {
                old_text: "    if ready {\n        execute()\n    }".into(),
                new_text: "    if ready {\n        prepare()\n        execute()\n    }".into(),
                replace_all: false,
            }],
            &config_for(&root),
        )
        .unwrap();

        assert_eq!(
            edit.content,
            "func run() {\n\tif ready {\n\t\tprepare()\n\t\texecute()\n\t}\n}\n"
        );
        let _ = fs::remove_dir_all(root);
    }
}
