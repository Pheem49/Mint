//! Persistent, Obsidian-ready **LLM Wiki** long-term memory store.
//!
//! `WikiStore` is a deep module that owns all Markdown layout, path sandboxing,
//! atomic writes, YAML frontmatter, `index.md` catalog maintenance, `log.md`
//! timeline logging, subagent inbox quarantine, optional repo-local `.mint/wiki/`
//! discovery, and one-time migration from legacy SQLite `facts` / `user_profile`.

use std::collections::{HashSet, VecDeque};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

use serde::{Deserialize, Serialize};
use thiserror::Error;

mod format;
pub mod migration;
#[cfg(test)]
mod tests;

use format::{
    DEFAULT_SCHEMA_MD, extract_one_line_summary, format_log_entry, now_stamp_filename, now_utc_iso,
    parse_frontmatter, parse_profile_markdown, project_slug, render_index_markdown,
    render_page_markdown, render_profile_markdown, resolve_sandboxed, sanitize_rel_path, slugify,
    today_utc, with_write_lock, write_atomic, write_atomic_unlocked,
};

pub use migration::{MigrationReport, migrate_from_sqlite_if_needed};

static MIGRATED_ROOTS: LazyLock<Mutex<HashSet<PathBuf>>> =
    LazyLock::new(|| Mutex::new(HashSet::new()));

#[derive(Debug, Error)]
pub enum WikiError {
    #[error("unable to determine the user config directory")]
    ConfigDirectoryUnavailable,
    #[error("invalid wiki path: {0}")]
    InvalidPath(String),
    #[error("wiki page not found: {0}")]
    NotFound(String),
    #[error("i/o error: {0}")]
    Io(#[from] std::io::Error),
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WikiProfile {
    pub name: String,
    pub preferences: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WikiPageSummary {
    pub path: String,
    pub title: String,
    pub summary: String,
    pub scope: String,
    pub tags: Vec<String>,
    pub updated_at: String,
    #[serde(default)]
    pub is_repo_local: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WikiPage {
    pub path: String,
    pub title: String,
    pub summary: String,
    pub scope: String,
    pub tags: Vec<String>,
    pub updated_at: String,
    /// Full raw Markdown content (including YAML frontmatter).
    pub raw_content: String,
    /// Markdown body without frontmatter.
    pub body: String,
    #[serde(default)]
    pub is_repo_local: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WikiInboxItem {
    /// Relative path inside `inbox/` (e.g. `20261223-note.md` or `subagents/coder/20261223-note.md`).
    pub id: String,
    pub agent_id: Option<String>,
    pub workspace: Option<String>,
    pub created_at: String,
    pub content: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct WikiSearchHit {
    pub path: String,
    pub title: String,
    pub snippet: String,
    pub score: f32,
    #[serde(default)]
    pub is_repo_local: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WikiOverview {
    pub wiki_path: String,
    pub repo_wiki_path: Option<String>,
    pub profile: WikiProfile,
    pub pages: Vec<WikiPageSummary>,
    pub inbox: Vec<WikiInboxItem>,
    pub recent_log: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WikiStructuralLint {
    pub orphan_pages: Vec<String>,
    pub broken_links: Vec<(String, String)>,
    pub empty_pages: Vec<String>,
    pub total_pages: usize,
    pub pending_inbox: usize,
}

#[derive(Debug, Clone)]
pub struct WikiStore {
    root: PathBuf,
}

pub fn default_wiki_path() -> Result<PathBuf, WikiError> {
    crate::mint_config_dir()
        .map(|dir| dir.join("wiki"))
        .ok_or(WikiError::ConfigDirectoryUnavailable)
}

pub fn resolve_wiki_path(config: &crate::MintConfig) -> Result<PathBuf, WikiError> {
    if let Some(custom) = config.wiki_path.as_deref().map(str::trim)
        && !custom.is_empty()
    {
        if let Some(rest) = custom.strip_prefix("~/")
            && let Some(home) = dirs::home_dir()
        {
            return Ok(home.join(rest));
        }
        return Ok(PathBuf::from(custom));
    }
    default_wiki_path()
}

/// Returns `<workspace>/.mint/wiki` only if the project explicitly created it.
pub fn detect_repo_wiki_path(workspace: Option<&str>) -> Option<PathBuf> {
    let ws = workspace?.trim();
    if ws.is_empty() {
        return None;
    }
    let candidate = Path::new(ws).join(".mint").join("wiki");
    candidate.is_dir().then_some(candidate)
}

impl WikiStore {
    /// Opens (and scaffolds if missing) a wiki at `root`.
    pub fn open(root: impl Into<PathBuf>) -> Result<Self, WikiError> {
        let store = Self { root: root.into() };
        store.ensure_scaffolded()?;
        Ok(store)
    }

    /// Opens the wiki configured in `config` and runs the one-time SQLite migration
    /// if the default `MemoryStore` has not yet been migrated.
    pub fn open_from_config(config: &crate::MintConfig) -> Result<Self, WikiError> {
        let root = resolve_wiki_path(config)?;
        let store = Self::open(root)?;
        store.maybe_migrate_default_sqlite();
        Ok(store)
    }

    /// Convenience opener that loads `MintConfig` (falling back to default path).
    pub fn open_default() -> Result<Self, WikiError> {
        let config = crate::load_config().unwrap_or_default();
        Self::open_from_config(&config)
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn maybe_migrate_default_sqlite(&self) {
        if cfg!(test) {
            return;
        }
        let mut guard = MIGRATED_ROOTS.lock().unwrap_or_else(|e| e.into_inner());
        if guard.contains(&self.root) {
            return;
        }
        if let Ok(memory) = crate::MemoryStore::open_default() {
            let _ = migrate_from_sqlite_if_needed(self, &memory);
        }
        guard.insert(self.root.clone());
    }

    fn ensure_scaffolded(&self) -> Result<(), WikiError> {
        for sub in ["", "raw", "inbox", "inbox/subagents", "pages", "projects"] {
            let dir = if sub.is_empty() {
                self.root.clone()
            } else {
                self.root.join(sub)
            };
            fs::create_dir_all(&dir)?;
        }

        let schema_path = self.root.join("SCHEMA.md");
        if !schema_path.exists() {
            write_atomic(&schema_path, DEFAULT_SCHEMA_MD)?;
        }
        let profile_path = self.root.join("profile.md");
        if !profile_path.exists() {
            write_atomic(&profile_path, &render_profile_markdown("", ""))?;
        }
        let index_path = self.root.join("index.md");
        if !index_path.exists() {
            write_atomic(&index_path, &render_index_markdown(&[]))?;
        }
        let log_path = self.root.join("log.md");
        if !log_path.exists() {
            write_atomic(
                &log_path,
                "# Mint Agent Wiki Log\n\n_Chronological append-only record of ingests, updates, and lints._\n\n",
            )?;
        }
        Ok(())
    }

    pub fn read_schema(&self) -> Result<String, WikiError> {
        let path = self.root.join("SCHEMA.md");
        if !path.exists() {
            return Ok(DEFAULT_SCHEMA_MD.to_string());
        }
        Ok(fs::read_to_string(path)?)
    }

    pub fn read_profile(&self) -> Result<WikiProfile, WikiError> {
        let path = self.root.join("profile.md");
        if !path.exists() {
            return Ok(WikiProfile::default());
        }
        let raw = fs::read_to_string(&path)?;
        let (fm, _) = parse_frontmatter(&raw);
        let (name, preferences) = parse_profile_markdown(&raw);
        Ok(WikiProfile {
            name,
            preferences,
            updated_at: fm.updated.unwrap_or_default(),
        })
    }

    pub fn write_profile(&self, name: &str, preferences: &str) -> Result<WikiProfile, WikiError> {
        let content = render_profile_markdown(name, preferences);
        write_atomic(&self.root.join("profile.md"), &content)?;
        self.append_log("profile", "Updated user profile", "")?;
        Ok(WikiProfile {
            name: name.trim().to_string(),
            preferences: preferences.trim().to_string(),
            updated_at: today_utc(),
        })
    }

    /// Reads `index.md` (and active repo-local `.mint/wiki/index.md` if present),
    /// truncated cleanly to `max_chars` for system prompt injection.
    pub fn read_index_for_prompt(&self, workspace: Option<&str>, max_chars: usize) -> String {
        let mut sections = Vec::new();
        if let Ok(global_index) = fs::read_to_string(self.root.join("index.md")) {
            let trimmed = global_index.trim();
            if !trimmed.is_empty() && !trimmed.contains("_No wiki pages yet.") {
                sections.push(trimmed.to_string());
            }
        }
        if let Some(repo_root) = detect_repo_wiki_path(workspace)
            && let Ok(repo_index) = fs::read_to_string(repo_root.join("index.md"))
        {
            let trimmed = repo_index.trim();
            if !trimmed.is_empty() {
                sections.push(format!("### Repo Wiki (.mint/wiki)\n{trimmed}"));
            }
        }
        let combined = sections.join("\n\n");
        if combined.chars().count() <= max_chars {
            combined
        } else {
            let mut out: String = combined
                .chars()
                .take(max_chars.saturating_sub(24))
                .collect();
            out.push_str("\n... (truncated)");
            out
        }
    }

    /// Lists all wiki pages in `pages/` and `projects/` (plus optional `.mint/wiki/`).
    pub fn list_pages(&self, workspace: Option<&str>) -> Result<Vec<WikiPageSummary>, WikiError> {
        let mut summaries = Vec::new();
        self.collect_pages_under(&self.root, "pages", false, &mut summaries)?;
        self.collect_pages_under(&self.root, "projects", false, &mut summaries)?;

        if let Some(repo_root) = detect_repo_wiki_path(workspace)
            && repo_root != self.root
        {
            self.collect_pages_under(&repo_root, "pages", true, &mut summaries)?;
            self.collect_pages_under(&repo_root, "", true, &mut summaries)?;
        }

        summaries.sort_by(|a, b| {
            b.updated_at
                .cmp(&a.updated_at)
                .then_with(|| a.path.cmp(&b.path))
        });
        // Deduplicate by (is_repo_local, path)
        let mut seen = HashSet::new();
        summaries.retain(|item| seen.insert((item.is_repo_local, item.path.clone())));
        Ok(summaries)
    }

    fn collect_pages_under(
        &self,
        base_root: &Path,
        subdir: &str,
        is_repo_local: bool,
        out: &mut Vec<WikiPageSummary>,
    ) -> Result<(), WikiError> {
        let start = if subdir.is_empty() {
            base_root.to_path_buf()
        } else {
            base_root.join(subdir)
        };
        if !start.is_dir() {
            return Ok(());
        }
        let mut queue = VecDeque::new();
        queue.push_back(start);
        while let Some(dir) = queue.pop_front() {
            let Ok(entries) = fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
                    if name.starts_with('.') || matches!(name, "raw" | "inbox") {
                        continue;
                    }
                    queue.push_back(path);
                } else if path.extension().and_then(|e| e.to_str()) == Some("md") {
                    let Ok(rel) = path.strip_prefix(base_root) else {
                        continue;
                    };
                    let rel_str = rel.to_string_lossy().replace('\\', "/");
                    if matches!(
                        rel_str.as_str(),
                        "index.md" | "log.md" | "SCHEMA.md" | "profile.md"
                    ) {
                        continue;
                    }
                    if let Ok(raw) = fs::read_to_string(&path) {
                        out.push(summarize_raw_page(&rel_str, &raw, is_repo_local));
                    }
                }
            }
        }
        Ok(())
    }

    /// Reads a single wiki page by relative path (supports `repo:<rel>` for `.mint/wiki/`).
    pub fn read_page(
        &self,
        rel_path: &str,
        workspace: Option<&str>,
    ) -> Result<WikiPage, WikiError> {
        let (base_root, clean_input, is_repo_local) =
            if let Some(rest) = rel_path.strip_prefix("repo:") {
                let repo_root = detect_repo_wiki_path(workspace)
                    .ok_or_else(|| WikiError::NotFound(rel_path.to_string()))?;
                (repo_root, rest, true)
            } else {
                (self.root.clone(), rel_path, false)
            };

        let (clean, full_path) = resolve_sandboxed(&base_root, clean_input)?;
        if !full_path.is_file() {
            return Err(WikiError::NotFound(clean));
        }
        let raw = fs::read_to_string(&full_path)?;
        let (fm, body) = parse_frontmatter(&raw);
        let summary_obj = summarize_raw_page(&clean, &raw, is_repo_local);
        Ok(WikiPage {
            path: if is_repo_local {
                format!("repo:{clean}")
            } else {
                clean
            },
            title: summary_obj.title,
            summary: summary_obj.summary,
            scope: fm.scope.unwrap_or(summary_obj.scope),
            tags: summary_obj.tags,
            updated_at: summary_obj.updated_at,
            raw_content: raw,
            body,
            is_repo_local,
        })
    }

    /// Writes a structured wiki page with YAML frontmatter, rebuilds `index.md`,
    /// and appends an entry to `log.md`.
    pub fn write_page(
        &self,
        rel_path: &str,
        title: &str,
        tags: &[String],
        summary: &str,
        body: &str,
        log_op: &str,
    ) -> Result<WikiPage, WikiError> {
        let (clean, full_path) = resolve_sandboxed(&self.root, rel_path)?;
        if matches!(clean.as_str(), "index.md" | "log.md" | "SCHEMA.md") {
            return Err(WikiError::InvalidPath(format!(
                "cannot overwrite managed system file directly: {clean}"
            )));
        }
        let scope = if clean.starts_with("projects/") {
            "project"
        } else {
            "user"
        };
        let resolved_title = if title.trim().is_empty() {
            title_from_path(&clean)
        } else {
            title.trim().to_string()
        };
        let resolved_summary = if summary.trim().is_empty() {
            extract_one_line_summary(body)
        } else {
            summary.trim().to_string()
        };
        let rendered = render_page_markdown(&resolved_title, scope, tags, &resolved_summary, body);

        with_write_lock(|| {
            write_atomic_unlocked(&full_path, &rendered)?;
            self.rebuild_index_unlocked()?;
            self.append_log_unlocked(log_op, &resolved_title, &format!("Updated `{clean}`"))?;
            Ok(())
        })?;

        self.read_page(&clean, None)
    }

    /// Saves raw Markdown directly (used by Desktop/Web/CLI inline editors),
    /// then refreshes `index.md` and `log.md`.
    pub fn write_raw_page(&self, rel_path: &str, raw_content: &str) -> Result<WikiPage, WikiError> {
        let (clean, full_path) = resolve_sandboxed(&self.root, rel_path)?;
        if matches!(clean.as_str(), "index.md" | "log.md") {
            return Err(WikiError::InvalidPath(format!(
                "cannot overwrite managed file: {clean}"
            )));
        }
        let title = summarize_raw_page(&clean, raw_content, false).title;
        with_write_lock(|| {
            write_atomic_unlocked(&full_path, raw_content)?;
            if clean != "profile.md" && clean != "SCHEMA.md" {
                self.rebuild_index_unlocked()?;
            }
            self.append_log_unlocked("edit", &title, &format!("Edited `{clean}`"))?;
            Ok(())
        })?;
        self.read_page(&clean, None)
    }

    /// Deletes a wiki page, refreshes `index.md`, and logs the removal.
    pub fn delete_page(&self, rel_path: &str) -> Result<(), WikiError> {
        let (clean, full_path) = resolve_sandboxed(&self.root, rel_path)?;
        if matches!(
            clean.as_str(),
            "index.md" | "log.md" | "SCHEMA.md" | "profile.md"
        ) {
            return Err(WikiError::InvalidPath(format!(
                "cannot delete system wiki file: {clean}"
            )));
        }
        if !full_path.is_file() {
            return Err(WikiError::NotFound(clean));
        }
        with_write_lock(|| {
            fs::remove_file(&full_path)?;
            self.rebuild_index_unlocked()?;
            self.append_log_unlocked("delete", &clean, "Removed wiki page")?;
            Ok(())
        })
    }

    /// Appends a lightweight note to `inbox/` (or `inbox/subagents/<agent>/` when
    /// `agent_id` is `Some`, enforcing subagent quarantine).
    pub fn append_inbox(
        &self,
        source_chat_id: &str,
        agent_id: Option<&str>,
        workspace: Option<&str>,
        note: &str,
    ) -> Result<PathBuf, WikiError> {
        let trimmed = note.trim();
        if trimmed.is_empty() {
            return Err(WikiError::InvalidPath("empty inbox note".into()));
        }
        let folder = match agent_id.map(str::trim).filter(|a| !a.is_empty()) {
            Some(agent) => self
                .root
                .join("inbox")
                .join("subagents")
                .join(slugify(agent)),
            None => self.root.join("inbox"),
        };
        let filename = format!("{}.md", now_stamp_filename());
        let target = folder.join(&filename);
        let mut content = String::new();
        content.push_str("---\n");
        content.push_str(&format!("created: {}\n", now_utc_iso()));
        content.push_str(&format!(
            "chat_id: \"{}\"\n",
            source_chat_id.replace('"', "")
        ));
        if let Some(agent) = agent_id.filter(|a| !a.trim().is_empty()) {
            content.push_str(&format!("agent_id: \"{}\"\n", agent.replace('"', "")));
        }
        if let Some(ws) = workspace.filter(|w| !w.trim().is_empty()) {
            content.push_str(&format!("workspace: \"{}\"\n", ws.replace('"', "")));
        }
        content.push_str("---\n\n");
        content.push_str(trimmed);
        content.push('\n');

        write_atomic(&target, &content)?;
        Ok(target)
    }

    /// Lists all pending inbox items (main inbox + subagent quarantined inbox).
    pub fn list_inbox(&self) -> Result<Vec<WikiInboxItem>, WikiError> {
        let inbox_root = self.root.join("inbox");
        if !inbox_root.is_dir() {
            return Ok(Vec::new());
        }
        let mut items = Vec::new();
        let mut queue = VecDeque::new();
        queue.push_back(inbox_root.clone());
        while let Some(dir) = queue.pop_front() {
            let Ok(entries) = fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    queue.push_back(path);
                } else if path.extension().and_then(|e| e.to_str()) == Some("md") {
                    let Ok(rel) = path.strip_prefix(&inbox_root) else {
                        continue;
                    };
                    let id = rel.to_string_lossy().replace('\\', "/");
                    let Ok(raw) = fs::read_to_string(&path) else {
                        continue;
                    };
                    let (agent_id, workspace, created_at, body) = parse_inbox_metadata(&id, &raw);
                    items.push(WikiInboxItem {
                        id,
                        agent_id,
                        workspace,
                        created_at,
                        content: body,
                    });
                }
            }
        }
        items.sort_by(|a, b| {
            b.created_at
                .cmp(&a.created_at)
                .then_with(|| b.id.cmp(&a.id))
        });
        Ok(items)
    }

    /// Count of non-subagent (main) inbox items awaiting auto-compile.
    pub fn main_inbox_count(&self) -> usize {
        self.list_inbox()
            .map(|items| items.into_iter().filter(|i| i.agent_id.is_none()).count())
            .unwrap_or(0)
    }

    /// Removes consumed inbox items by their `id` (relative path under `inbox/`).
    pub fn delete_inbox_items(&self, ids: &[String]) -> Result<usize, WikiError> {
        let inbox_root = self.root.join("inbox");
        let mut removed = 0usize;
        for id in ids {
            let (_, target) = resolve_sandboxed(&inbox_root, id)?;
            if target.is_file() {
                fs::remove_file(&target)?;
                removed += 1;
            }
        }
        Ok(removed)
    }

    /// Copies an immutable raw source document into `raw/` and returns the destination path.
    pub fn ingest_raw_file(&self, source: &Path) -> Result<PathBuf, WikiError> {
        if !source.is_file() {
            return Err(WikiError::NotFound(source.display().to_string()));
        }
        let file_name = source
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("source.txt");
        let dest = self.root.join("raw").join(file_name);
        fs::create_dir_all(self.root.join("raw"))?;
        fs::copy(source, &dest)?;
        self.append_log(
            "raw",
            file_name,
            &format!("Copied source to `raw/{file_name}`"),
        )?;
        Ok(dest)
    }

    /// Searches `profile.md` and all wiki pages (global + repo-local) using
    /// Unicode/Thai-aware token + substring scoring.
    pub fn search(
        &self,
        query: &str,
        workspace: Option<&str>,
        limit: usize,
    ) -> Result<Vec<WikiSearchHit>, WikiError> {
        let q = query.trim();
        if q.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }
        let q_lower = q.to_lowercase();
        let tokens: Vec<String> = q_lower
            .split(|c: char| !c.is_alphanumeric())
            .filter(|t| t.chars().count() >= 2)
            .map(ToString::to_string)
            .collect();

        let pages = self.list_pages(workspace)?;
        let active_slug = workspace.map(project_slug);
        let mut hits = Vec::new();

        for page_summary in pages {
            let Ok(page) = self.read_page(&page_summary.path, workspace) else {
                continue;
            };
            let title_lower = page.title.to_lowercase();
            let path_lower = page.path.to_lowercase();
            let body_lower = page.body.to_lowercase();
            let tags_lower = page.tags.join(" ").to_lowercase();

            let mut score = 0.0f32;
            if title_lower.contains(&q_lower) {
                score += 6.0;
            }
            if path_lower.contains(&q_lower) || tags_lower.contains(&q_lower) {
                score += 4.0;
            }
            if body_lower.contains(&q_lower) {
                score += 3.0;
            }
            for tok in &tokens {
                if title_lower.contains(tok) {
                    score += 2.5;
                }
                if tags_lower.contains(tok) || path_lower.contains(tok) {
                    score += 1.5;
                }
                if body_lower.contains(tok) {
                    score += 1.0;
                }
            }
            if score <= 0.0 {
                continue;
            }
            // Boost active project pages slightly
            if page.is_repo_local {
                score += 1.0;
            } else if let Some(ref slug) = active_slug
                && page.path.starts_with(&format!("projects/{slug}/"))
            {
                score += 0.75;
            }

            let snippet = extract_matching_snippet(&page.body, &q_lower, &tokens, 260);
            hits.push(WikiSearchHit {
                path: page.path,
                title: page.title,
                snippet,
                score,
                is_repo_local: page.is_repo_local,
            });
        }

        hits.sort_by(|a, b| {
            b.score
                .partial_cmp(&a.score)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.path.cmp(&b.path))
        });
        hits.truncate(limit);
        Ok(hits)
    }

    /// Reads the most recent `tail` entries from `log.md`.
    pub fn read_log(&self, tail: usize) -> Result<Vec<String>, WikiError> {
        let path = self.root.join("log.md");
        if !path.exists() {
            return Ok(Vec::new());
        }
        let raw = fs::read_to_string(path)?;
        let mut entries = Vec::new();
        for line in raw.lines() {
            if line.starts_with("## [") {
                entries.push(line.trim_start_matches("## ").to_string());
            }
        }
        if entries.len() > tail {
            entries = entries.split_off(entries.len() - tail);
        }
        entries.reverse();
        Ok(entries)
    }

    pub fn append_log(&self, operation: &str, title: &str, detail: &str) -> Result<(), WikiError> {
        with_write_lock(|| self.append_log_unlocked(operation, title, detail))
    }

    fn append_log_unlocked(
        &self,
        operation: &str,
        title: &str,
        detail: &str,
    ) -> Result<(), WikiError> {
        let path = self.root.join("log.md");
        let entry = format_log_entry(operation, title, detail);
        let mut file = OpenOptions::new().create(true).append(true).open(&path)?;
        file.write_all(entry.as_bytes())?;
        Ok(())
    }

    /// Rebuilds `index.md` from all current pages under `pages/` and `projects/`.
    pub fn rebuild_index(&self) -> Result<(), WikiError> {
        with_write_lock(|| self.rebuild_index_unlocked())
    }

    fn rebuild_index_unlocked(&self) -> Result<(), WikiError> {
        let mut summaries = Vec::new();
        self.collect_pages_under(&self.root, "pages", false, &mut summaries)?;
        self.collect_pages_under(&self.root, "projects", false, &mut summaries)?;
        summaries.sort_by(|a, b| a.path.cmp(&b.path));
        let entries: Vec<(String, String, String, String)> = summaries
            .into_iter()
            .map(|s| (s.path, s.title, s.summary, s.updated_at))
            .collect();
        let rendered = render_index_markdown(&entries);
        write_atomic_unlocked(&self.root.join("index.md"), &rendered)
    }

    /// Deterministic structural health check (orphans, broken `[[wikilinks]]`, empty pages).
    pub fn lint_structural(
        &self,
        workspace: Option<&str>,
    ) -> Result<WikiStructuralLint, WikiError> {
        let pages = self.list_pages(workspace)?;
        let inbox = self.list_inbox()?;
        let valid_targets: HashSet<String> = pages
            .iter()
            .flat_map(|p| {
                let no_ext = p.path.trim_end_matches(".md").to_string();
                let stem = Path::new(&no_ext)
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or(&no_ext)
                    .to_string();
                [no_ext, stem]
            })
            .collect();

        let mut inbound: HashSet<String> = HashSet::new();
        let mut broken_links = Vec::new();
        let mut empty_pages = Vec::new();

        for summary in &pages {
            let Ok(page) = self.read_page(&summary.path, workspace) else {
                continue;
            };
            if page.body.trim().is_empty() {
                empty_pages.push(page.path.clone());
            }
            for target in extract_wikilinks(&page.body) {
                if valid_targets.contains(&target) {
                    inbound.insert(target);
                } else {
                    broken_links.push((page.path.clone(), target));
                }
            }
        }

        let mut orphan_pages = Vec::new();
        if pages.len() > 1 {
            for summary in &pages {
                let no_ext = summary.path.trim_end_matches(".md");
                let stem = Path::new(no_ext)
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or(no_ext);
                if !inbound.contains(no_ext) && !inbound.contains(stem) {
                    orphan_pages.push(summary.path.clone());
                }
            }
        }

        Ok(WikiStructuralLint {
            orphan_pages,
            broken_links,
            empty_pages,
            total_pages: pages.len(),
            pending_inbox: inbox.len(),
        })
    }

    /// Returns the complete snapshot used by CLI TUI, Desktop, and Web Memory UIs.
    pub fn overview(&self, workspace: Option<&str>) -> Result<WikiOverview, WikiError> {
        Ok(WikiOverview {
            wiki_path: self.root.display().to_string(),
            repo_wiki_path: detect_repo_wiki_path(workspace).map(|p| p.display().to_string()),
            profile: self.read_profile()?,
            pages: self.list_pages(workspace)?,
            inbox: self.list_inbox()?,
            recent_log: self.read_log(25)?,
        })
    }

    /// Helper to compute a clean project page path for a workspace.
    pub fn project_page_path(workspace: &str, topic: &str) -> String {
        format!("projects/{}/{}.md", project_slug(workspace), slugify(topic))
    }

    /// Helper to compute a clean global page path.
    pub fn global_page_path(topic: &str) -> String {
        format!("pages/{}.md", slugify(topic))
    }

    /// Sanitizes any relative path to verify validity.
    pub fn normalize_rel_path(rel: &str) -> Result<String, WikiError> {
        sanitize_rel_path(rel)
    }
}

fn summarize_raw_page(rel_path: &str, raw: &str, is_repo_local: bool) -> WikiPageSummary {
    let (fm, body) = parse_frontmatter(raw);
    let title = fm
        .title
        .or_else(|| {
            body.lines()
                .find_map(|l| l.trim().strip_prefix("# ").map(|s| s.trim().to_string()))
        })
        .unwrap_or_else(|| title_from_path(rel_path));
    let summary = fm
        .summary
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| extract_one_line_summary(&body));
    let scope = fm.scope.unwrap_or_else(|| {
        if rel_path.starts_with("projects/") || is_repo_local {
            "project".to_string()
        } else {
            "user".to_string()
        }
    });
    WikiPageSummary {
        path: if is_repo_local {
            format!("repo:{rel_path}")
        } else {
            rel_path.to_string()
        },
        title,
        summary,
        scope,
        tags: fm.tags,
        updated_at: fm.updated.unwrap_or_default(),
        is_repo_local,
    }
}

fn title_from_path(rel_path: &str) -> String {
    let stem = Path::new(rel_path)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(rel_path);
    stem.split(['-', '_'])
        .filter(|part| !part.is_empty())
        .map(|part| {
            let mut chars = part.chars();
            match chars.next() {
                Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn parse_inbox_metadata(id: &str, raw: &str) -> (Option<String>, Option<String>, String, String) {
    let mut agent_id = None;
    let mut workspace = None;
    let mut created_at = String::new();
    let trimmed = raw.trim_start_matches('\u{feff}');
    let mut body = trimmed.to_string();

    if let Some(after_open) = trimmed
        .strip_prefix("---\r\n")
        .or_else(|| trimmed.strip_prefix("---\n"))
        && let Some(end_idx) = after_open.find("\n---")
    {
        let yaml = &after_open[..end_idx];
        body = after_open[end_idx + 4..]
            .trim_start_matches(['\r', '\n'])
            .to_string();
        for line in yaml.lines() {
            if let Some((k, v)) = line.split_once(':') {
                let k = k.trim();
                let v = v.trim().trim_matches('"').trim_matches('\'').trim();
                match k {
                    "agent_id" if !v.is_empty() => agent_id = Some(v.to_string()),
                    "workspace" if !v.is_empty() => workspace = Some(v.to_string()),
                    "created" if !v.is_empty() => created_at = v.to_string(),
                    _ => {}
                }
            }
        }
    }

    if agent_id.is_none()
        && let Some(rest) = id.strip_prefix("subagents/")
        && let Some((agent, _)) = rest.split_once('/')
    {
        agent_id = Some(agent.to_string());
    }

    (agent_id, workspace, created_at, body.trim().to_string())
}

fn extract_wikilinks(body: &str) -> Vec<String> {
    let mut links = Vec::new();
    let mut rest = body;
    while let Some(start) = rest.find("[[") {
        rest = &rest[start + 2..];
        let Some(end) = rest.find("]]") else {
            break;
        };
        let inner = &rest[..end];
        let target = inner
            .split('|')
            .next()
            .unwrap_or(inner)
            .split('#')
            .next()
            .unwrap_or(inner)
            .trim()
            .trim_end_matches(".md");
        if !target.is_empty() {
            links.push(target.to_string());
        }
        rest = &rest[end + 2..];
    }
    links
}

fn extract_matching_snippet(
    body: &str,
    q_lower: &str,
    tokens: &[String],
    max_chars: usize,
) -> String {
    for line in body.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let lower = trimmed.to_lowercase();
        if lower.contains(q_lower) || tokens.iter().any(|t| lower.contains(t)) {
            return trimmed.chars().take(max_chars).collect();
        }
    }
    extract_one_line_summary(body)
        .chars()
        .take(max_chars)
        .collect()
}
