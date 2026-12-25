use std::collections::BTreeMap;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::{LazyLock, Mutex};

use chrono::Utc;

use super::WikiError;

/// Process-wide lock for atomic wiki updates (index.md, log.md, page writes).
static WIKI_WRITE_LOCK: LazyLock<Mutex<()>> = LazyLock::new(|| Mutex::new(()));

pub(super) const DEFAULT_SCHEMA_MD: &str = r#"# Mint Agent LLM Wiki Schema

This directory is your persistent, Obsidian-ready **LLM Wiki** — the single source of truth for Mint Agent's long-term memory across CLI, Desktop, and Web.

## Layers

1. **`raw/`** — Immutable source documents dropped in for ingestion (articles, notes, exports). Never modified by the agent.
2. **Wiki Markdown (`profile.md`, `pages/`, `projects/<slug>/`)** — Structured, interlinked Markdown pages owned and maintained by the agent. Use `[[wikilinks]]` to cross-reference related pages and YAML frontmatter (`title`, `updated`, `tags`, `scope`, `sources`).
3. **`index.md` & `log.md`** —
   - `index.md` is the content-oriented catalog of every page with a one-line summary.
   - `log.md` is the chronological append-only timeline (`## [YYYY-MM-DD] <op> | <title>`).
4. **`inbox/`** — Lightweight notes auto-captured from conversations and subagent drafts (`inbox/subagents/<name>/`) awaiting compilation into main pages.

## Workflows

- **Ingest**: Read new notes in `inbox/` or files in `raw/`, integrate key facts into existing or new pages under `pages/` or `projects/<slug>/`, cross-link with `[[wikilinks]]`, note contradictions, update `index.md`, and append to `log.md`.
- **Query**: Start from `profile.md` and `index.md`, then read specific pages on demand via `memory_recall`. Valuable syntheses can be filed back into `pages/`.
- **Lint**: Periodically audit pages for contradictions, stale claims, orphan pages with no inbound links, and missing cross-references.
"#;

#[derive(Debug, Clone, Default)]
pub(super) struct Frontmatter {
    pub title: Option<String>,
    pub updated: Option<String>,
    pub tags: Vec<String>,
    pub scope: Option<String>,
    pub summary: Option<String>,
    pub name: Option<String>,
}

pub(super) fn today_utc() -> String {
    Utc::now().format("%Y-%m-%d").to_string()
}

pub(super) fn now_utc_iso() -> String {
    Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string()
}

pub(super) fn now_stamp_filename() -> String {
    Utc::now().format("%Y%m%d-%H%M%S-%3f").to_string()
}

/// Converts a workspace path or arbitrary label into a clean filesystem slug.
pub(super) fn slugify(input: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in input.chars() {
        if ch.is_alphanumeric() {
            for lc in ch.to_lowercase() {
                out.push(lc);
            }
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    let trimmed = out.trim_matches('-');
    if trimmed.is_empty() {
        "untitled".to_string()
    } else {
        trimmed.chars().take(64).collect()
    }
}

/// Derives a stable project slug from a workspace path (basename + short hash if needed).
pub(super) fn project_slug(workspace_path: &str) -> String {
    let normalized = workspace_path.trim().trim_end_matches(['/', '\\']);
    let base = Path::new(normalized)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(normalized);
    slugify(base)
}

/// Validates and normalizes a wiki-relative path (forward slashes, no `..`, no leading `/`).
pub(super) fn sanitize_rel_path(rel: &str) -> Result<String, WikiError> {
    let trimmed = rel.trim().replace('\\', "/");
    let trimmed = trimmed.trim_start_matches("./");
    if trimmed.is_empty() {
        return Err(WikiError::InvalidPath("empty wiki path".into()));
    }
    let path = Path::new(trimmed);
    let mut parts = Vec::new();
    for comp in path.components() {
        match comp {
            Component::Normal(seg) => {
                let s = seg.to_string_lossy();
                if s.is_empty() || s.starts_with('\0') {
                    return Err(WikiError::InvalidPath(rel.into()));
                }
                parts.push(s.into_owned());
            }
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(WikiError::InvalidPath(format!(
                    "path escapes wiki root: {rel}"
                )));
            }
        }
    }
    if parts.is_empty() {
        return Err(WikiError::InvalidPath(rel.into()));
    }
    let joined = parts.join("/");
    if !joined.ends_with(".md") {
        Ok(format!("{joined}.md"))
    } else {
        Ok(joined)
    }
}

/// Resolves a sanitized relative path under `root`, rejecting symlink escapes.
pub(super) fn resolve_sandboxed(root: &Path, rel: &str) -> Result<(String, PathBuf), WikiError> {
    let clean = sanitize_rel_path(rel)?;
    let target = root.join(&clean);
    if target.exists() {
        let canon_root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
        let canon_target = target.canonicalize().map_err(WikiError::Io)?;
        if !canon_target.starts_with(&canon_root) {
            return Err(WikiError::InvalidPath(format!(
                "resolved path escapes wiki root: {rel}"
            )));
        }
    }
    Ok((clean, target))
}

/// Atomically writes `content` to `path` via a sibling temp file + rename.
pub(super) fn write_atomic(path: &Path, content: &str) -> Result<(), WikiError> {
    let _guard = WIKI_WRITE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    write_atomic_unlocked(path, content)
}

pub(super) fn write_atomic_unlocked(path: &Path, content: &str) -> Result<(), WikiError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(WikiError::Io)?;
    }
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("wiki.md");
    let tmp_name = format!(".{file_name}.{}.tmp", std::process::id());
    let tmp_path = path.with_file_name(tmp_name);
    fs::write(&tmp_path, content).map_err(WikiError::Io)?;
    fs::rename(&tmp_path, path).map_err(|err| {
        let _ = fs::remove_file(&tmp_path);
        WikiError::Io(err)
    })
}

pub(super) fn with_write_lock<T>(f: impl FnOnce() -> Result<T, WikiError>) -> Result<T, WikiError> {
    let _guard = WIKI_WRITE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    f()
}

/// Parses optional YAML frontmatter (`--- ... ---`) and returns `(frontmatter, body)`.
pub(super) fn parse_frontmatter(raw: &str) -> (Frontmatter, String) {
    let mut fm = Frontmatter::default();
    let trimmed = raw.trim_start_matches('\u{feff}');
    if !trimmed.starts_with("---\n") && !trimmed.starts_with("---\r\n") {
        return (fm, trimmed.to_string());
    }
    let after_open = if let Some(rest) = trimmed.strip_prefix("---\r\n") {
        rest
    } else {
        trimmed.strip_prefix("---\n").unwrap_or(trimmed)
    };
    let Some(end_idx) = after_open.find("\n---").or_else(|| {
        if after_open.starts_with("---") {
            Some(0)
        } else {
            None
        }
    }) else {
        return (fm, trimmed.to_string());
    };
    let yaml_block = &after_open[..end_idx];
    let rest = &after_open[end_idx..];
    let body = rest
        .strip_prefix("\n---")
        .or_else(|| rest.strip_prefix("---"))
        .unwrap_or(rest)
        .trim_start_matches(['\r', '\n'])
        .to_string();

    for line in yaml_block.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, val)) = line.split_once(':') else {
            continue;
        };
        let key = key.trim();
        let val = val.trim().trim_matches('"').trim_matches('\'').trim();
        match key {
            "title" if !val.is_empty() => fm.title = Some(val.to_string()),
            "updated" if !val.is_empty() => fm.updated = Some(val.to_string()),
            "scope" if !val.is_empty() => fm.scope = Some(val.to_string()),
            "summary" if !val.is_empty() => fm.summary = Some(val.to_string()),
            "name" if !val.is_empty() => fm.name = Some(val.to_string()),
            "tags" => {
                let inner = val.trim_start_matches('[').trim_end_matches(']');
                fm.tags = inner
                    .split(',')
                    .map(|t| t.trim().trim_matches('"').trim_matches('\'').to_string())
                    .filter(|t| !t.is_empty())
                    .collect();
            }
            _ => {}
        }
    }

    (fm, body)
}

/// Serializes a wiki page with YAML frontmatter and Markdown body.
pub(super) fn render_page_markdown(
    title: &str,
    scope: &str,
    tags: &[String],
    summary: &str,
    body: &str,
) -> String {
    let mut lines = Vec::new();
    lines.push("---".to_string());
    lines.push(format!("title: \"{}\"", escape_yaml(title)));
    lines.push(format!("updated: {}", today_utc()));
    lines.push(format!("scope: {}", scope));
    if !tags.is_empty() {
        let formatted_tags = tags
            .iter()
            .map(|t| format!("\"{}\"", escape_yaml(t.trim())))
            .collect::<Vec<_>>()
            .join(", ");
        lines.push(format!("tags: [{formatted_tags}]"));
    }
    if !summary.trim().is_empty() {
        lines.push(format!("summary: \"{}\"", escape_yaml(summary.trim())));
    }
    lines.push("---".to_string());
    lines.push(String::new());
    let body_trimmed = body.trim();
    if !body_trimmed.starts_with("# ") {
        lines.push(format!("# {title}"));
        lines.push(String::new());
    }
    lines.push(body_trimmed.to_string());
    lines.push(String::new());
    lines.join("\n")
}

pub(super) fn render_profile_markdown(name: &str, preferences: &str) -> String {
    let mut out = String::new();
    out.push_str("---\n");
    out.push_str(&format!("name: \"{}\"\n", escape_yaml(name.trim())));
    out.push_str(&format!("updated: {}\n", today_utc()));
    out.push_str("---\n\n");
    out.push_str("# User Profile\n\n");
    if !preferences.trim().is_empty() {
        out.push_str(preferences.trim());
        out.push('\n');
    }
    out
}

pub(super) fn parse_profile_markdown(raw: &str) -> (String, String) {
    let (fm, body) = parse_frontmatter(raw);
    let name = fm.name.unwrap_or_default();
    let mut prefs = body.trim().to_string();
    if let Some(rest) = prefs.strip_prefix("# User Profile") {
        prefs = rest.trim().to_string();
    }
    (name, prefs)
}

/// Extracts a concise one-line summary from a Markdown body when none is explicitly provided.
pub(super) fn extract_one_line_summary(body: &str) -> String {
    for line in body.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty()
            || trimmed.starts_with('#')
            || trimmed.starts_with("---")
            || trimmed.starts_with("```")
        {
            continue;
        }
        let clean = trimmed
            .trim_start_matches("- ")
            .trim_start_matches("* ")
            .trim();
        if !clean.is_empty() {
            let truncated: String = clean.chars().take(120).collect();
            return truncated;
        }
    }
    String::new()
}

/// Rebuilds `index.md` cleanly from all pages in the wiki.
pub(super) fn render_index_markdown(entries: &[(String, String, String, String)]) -> String {
    // entries: (rel_path, title, summary, updated)
    let mut by_section: BTreeMap<&str, Vec<&(String, String, String, String)>> = BTreeMap::new();
    for entry in entries {
        let section = if entry.0.starts_with("projects/") {
            "Projects"
        } else if entry.0.starts_with("pages/") {
            "Pages"
        } else {
            "Other"
        };
        by_section.entry(section).or_default().push(entry);
    }

    let mut out = String::new();
    out.push_str("# Mint Agent Wiki Index\n\n");
    out.push_str("_Auto-maintained catalog of long-term memory pages. Open in Obsidian or browse with `/memory`._\n\n");

    for section in ["Pages", "Projects", "Other"] {
        let Some(items) = by_section.get(section) else {
            continue;
        };
        if items.is_empty() {
            continue;
        }
        out.push_str(&format!("## {section}\n\n"));
        for (rel_path, title, summary, updated) in items {
            let link_target = rel_path.trim_end_matches(".md");
            let date_tag = if updated.is_empty() {
                String::new()
            } else {
                format!(" _({updated})_")
            };
            if summary.trim().is_empty() {
                out.push_str(&format!("- [[{link_target}|{title}]]{date_tag}\n"));
            } else {
                out.push_str(&format!(
                    "- [[{link_target}|{title}]] — {}{date_tag}\n",
                    summary.trim()
                ));
            }
        }
        out.push('\n');
    }

    if entries.is_empty() {
        out.push_str(
            "_No wiki pages yet. Use `/remember <note>` or `/memory ingest` to build your wiki._\n",
        );
    }

    out
}

pub(super) fn format_log_entry(operation: &str, title: &str, detail: &str) -> String {
    let mut entry = format!("## [{}] {} | {}\n", today_utc(), operation, title.trim());
    if !detail.trim().is_empty() {
        entry.push_str(&format!("{}\n", detail.trim()));
    }
    entry.push('\n');
    entry
}

fn escape_yaml(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', " ")
}
