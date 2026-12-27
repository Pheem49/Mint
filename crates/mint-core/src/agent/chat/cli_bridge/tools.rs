//! Tool normalization, diff snapshots, and `ask_user` interception for CLI bridges.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

use serde_json::{Map, Value, json};

use super::parser::CliStreamChunk;

/// Normalized interactive question intercepted from a headless CLI subprocess's
/// native question tool (`question`, `AskUserQuestion`, `ask_question`,
/// `request_user_input`) so Mint can present its own `ask_user` picker.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct CliInterceptedQuestion {
    pub(crate) questions: Vec<Value>,
}

impl CliInterceptedQuestion {
    pub(crate) fn to_mint_ask_user_decision_json(&self) -> String {
        let input = if self.questions.len() == 1 {
            let q = &self.questions[0];
            let mut obj = Map::new();
            if let Some(text) = q.get("question").and_then(Value::as_str) {
                obj.insert("query".to_string(), Value::String(text.to_string()));
            }
            if let Some(header) = q.get("header").and_then(Value::as_str)
                && !header.trim().is_empty()
            {
                obj.insert("header".to_string(), Value::String(header.to_string()));
            }
            if q.get("multiSelect")
                .and_then(Value::as_bool)
                .unwrap_or(false)
            {
                obj.insert("multiSelect".to_string(), Value::Bool(true));
            }
            if let Some(opts) = q.get("options").and_then(Value::as_array)
                && !opts.is_empty()
            {
                obj.insert("options".to_string(), Value::Array(opts.clone()));
            }
            Value::Object(obj)
        } else {
            json!({ "questions": self.questions })
        };
        json!({
            "thought": "Asking the user for clarification before proceeding.",
            "action": "ask_user",
            "input": input,
        })
        .to_string()
    }
}

const CLI_QUESTION_MAX_OPTIONS: usize = 5;

fn is_cli_question_tool_name(raw_name: &str) -> bool {
    let lower = raw_name.trim().to_ascii_lowercase();
    let base = lower.rsplit(':').next().unwrap_or(&lower);
    let base = base.rsplit('/').next().unwrap_or(base);
    matches!(
        base,
        "question"
            | "askuserquestion"
            | "ask_user_question"
            | "ask_question"
            | "askquestion"
            | "request_user_input"
            | "requestuserinput"
            | "ask_user"
            | "askuser"
    )
}

fn normalize_cli_question_item(item: &Value) -> Option<Value> {
    let obj = item.as_object()?;
    let question_text = ["question", "query", "title", "prompt", "text"]
        .iter()
        .find_map(|k| {
            obj.get(*k)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
        })?;

    let header = ["header", "tag", "label"]
        .iter()
        .find_map(|k| {
            obj.get(*k)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
        })
        .map(str::to_string);

    let multi_select = [
        "multiSelect",
        "multi_select",
        "is_multi_select",
        "isMultiSelect",
        "multiple",
    ]
    .iter()
    .find_map(|k| obj.get(*k).and_then(Value::as_bool))
    .unwrap_or(false);

    let options: Vec<Value> = obj
        .get("options")
        .or_else(|| obj.get("choices"))
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|opt| {
                    if let Some(s) = opt.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                        let (clean, rec) = crate::AskUserOption::strip_recommended_tag(s);
                        if rec {
                            return Some(json!({ "label": clean, "recommended": true }));
                        }
                        return Some(json!({ "label": clean }));
                    }
                    let o = opt.as_object()?;
                    let label = ["label", "title", "text", "name", "value"]
                        .iter()
                        .find_map(|k| {
                            o.get(*k)
                                .and_then(Value::as_str)
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                        })?;
                    let description = ["description", "detail", "subtitle"].iter().find_map(|k| {
                        o.get(*k)
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                    });
                    let mut out = Map::new();
                    let explicit_rec = o
                        .get("recommended")
                        .or_else(|| o.get("isRecommended"))
                        .or_else(|| o.get("is_recommended"))
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    let (clean_label, inferred_rec) =
                        crate::AskUserOption::strip_recommended_tag(label);
                    out.insert("label".to_string(), Value::String(clean_label));
                    if let Some(desc) = description {
                        out.insert("description".to_string(), Value::String(desc.to_string()));
                    }
                    if explicit_rec || inferred_rec {
                        out.insert("recommended".to_string(), Value::Bool(true));
                    }
                    Some(Value::Object(out))
                })
                .take(CLI_QUESTION_MAX_OPTIONS)
                .collect()
        })
        .unwrap_or_default();

    let mut normalized = Map::new();
    normalized.insert(
        "question".to_string(),
        Value::String(question_text.to_string()),
    );
    if let Some(h) = header {
        normalized.insert("header".to_string(), Value::String(h));
    }
    if multi_select {
        normalized.insert("multiSelect".to_string(), Value::Bool(true));
    }
    if !options.is_empty() {
        normalized.insert("options".to_string(), Value::Array(options));
    }
    Some(Value::Object(normalized))
}

/// Extracts and normalizes a CLI native question tool payload (`question`,
/// `AskUserQuestion`, `ask_question`, `request_user_input`, `ask_user`) into a
/// [`CliInterceptedQuestion`]. Returns `None` for non-question tools or empty payloads.
pub(crate) fn extract_cli_question_request(
    raw_name: &str,
    raw_input: &Value,
) -> Option<CliInterceptedQuestion> {
    if !is_cli_question_tool_name(raw_name) {
        return None;
    }
    // Some CLIs stringify JSON tool arguments (e.g. OpenAI/Codex function calls).
    let parsed_owned;
    let effective_input = if let Some(s) = raw_input.as_str() {
        parsed_owned = serde_json::from_str::<Value>(s).ok()?;
        &parsed_owned
    } else {
        raw_input
    };

    let mut questions = Vec::new();
    if let Some(arr) = effective_input.get("questions").and_then(Value::as_array) {
        for item in arr {
            if let Some(norm) = normalize_cli_question_item(item) {
                questions.push(norm);
            }
        }
    } else if let Some(norm) = normalize_cli_question_item(effective_input) {
        questions.push(norm);
    }

    if questions.is_empty() {
        None
    } else {
        Some(CliInterceptedQuestion { questions })
    }
}

#[derive(Debug, Clone)]
struct PendingCliTool {
    action: String,
    input: Value,
    before_content: Option<String>,
}

const MAX_DIFF_SNAPSHOT_BYTES: u64 = 512 * 1024;
const MAX_CACHED_SNAPSHOTS: usize = 32;
const MAX_CACHED_SNAPSHOT_TOTAL_BYTES: usize = 4 * 1024 * 1024;

#[derive(Debug)]
enum RaceBaseline {
    Created,
    Modified(String),
    NoOp,
}

fn normalize_cache_path(path: &Path) -> PathBuf {
    if let Ok(canon) = std::fs::canonicalize(path) {
        return canon;
    }
    if let (Some(parent), Some(name)) = (path.parent(), path.file_name()) {
        if let Ok(canon_parent) = std::fs::canonicalize(parent) {
            return canon_parent.join(name);
        }
    }
    path.to_path_buf()
}

fn read_text_file_bounded(path: &Path) -> Option<String> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_DIFF_SNAPSHOT_BYTES {
        return None;
    }
    std::fs::read_to_string(path).ok()
}

/// Tracks in-flight CLI subprocess tool calls so repeated `ACTIVE` heartbeats are
/// deduplicated, `ToolEnd` always carries the matching normalized action/input,
/// file edits (`agy`, etc.) that omit diff payloads still surface inline diffs
/// (even when `ACTIVE` arrives after the file is already written on disk),
/// and per-step reasoning intervals are timed cleanly between tool calls.
#[derive(Debug)]
pub(crate) struct CliToolTracker {
    pending: HashMap<String, PendingCliTool>,
    workspace: Option<PathBuf>,
    git_root: Option<PathBuf>,
    initially_dirty_paths: HashSet<PathBuf>,
    last_known_content: HashMap<PathBuf, String>,
    last_known_bytes: usize,
    step_started_at: Instant,
    thought_seq: u64,
}

impl Default for CliToolTracker {
    fn default() -> Self {
        Self::with_workspace(None)
    }
}

impl CliToolTracker {
    pub(super) fn with_workspace(workspace: Option<PathBuf>) -> Self {
        let mut tracker = Self {
            pending: HashMap::new(),
            workspace: workspace.clone(),
            git_root: None,
            initially_dirty_paths: HashSet::new(),
            last_known_content: HashMap::new(),
            last_known_bytes: 0,
            step_started_at: Instant::now(),
            thought_seq: 0,
        };
        if let Some(ws) = workspace.as_deref() {
            tracker.seed_git_baseline(ws);
        }
        tracker
    }

    /// Detects the workspace's git root once per turn and snapshots any files
    /// that already have uncommitted changes so `HEAD` fallback never conflates
    /// pre-existing user edits with agent edits.
    fn seed_git_baseline(&mut self, workspace: &Path) {
        let top_out = match Command::new("git")
            .arg("-C")
            .arg(workspace)
            .args(["rev-parse", "--show-toplevel"])
            .output()
        {
            Ok(out) if out.status.success() => out,
            _ => return,
        };
        let top_str = String::from_utf8_lossy(&top_out.stdout).trim().to_string();
        if top_str.is_empty() {
            return;
        }
        let git_root = normalize_cache_path(Path::new(&top_str));
        self.git_root = Some(git_root.clone());

        let status_out = match Command::new("git")
            .arg("-C")
            .arg(&git_root)
            .args(["status", "--porcelain", "-z"])
            .output()
        {
            Ok(out) if out.status.success() => out,
            _ => return,
        };

        let mut entries = status_out.stdout.split(|&b| b == 0).peekable();
        while let Some(raw) = entries.next() {
            if raw.len() < 4 {
                continue;
            }
            let x = raw[0];
            let y = raw[1];
            let rel_bytes = &raw[3..];
            if matches!(x, b'R' | b'C') || matches!(y, b'R' | b'C') {
                // Rename/copy emits a second NUL-terminated path for the original name.
                let _ = entries.next();
            }
            let Ok(rel) = std::str::from_utf8(rel_bytes) else {
                continue;
            };
            let full = normalize_cache_path(&git_root.join(rel));
            self.initially_dirty_paths.insert(full.clone());
            if let Some(content) = read_text_file_bounded(&full) {
                self.remember_snapshot(full, content);
            }
        }
    }

    fn remember_snapshot(&mut self, path: PathBuf, content: String) {
        let new_len = content.len();
        if new_len as u64 > MAX_DIFF_SNAPSHOT_BYTES {
            return;
        }
        if let Some(prev) = self.last_known_content.get(&path) {
            let projected = self.last_known_bytes.saturating_sub(prev.len()) + new_len;
            if projected > MAX_CACHED_SNAPSHOT_TOTAL_BYTES {
                return;
            }
            self.last_known_bytes = projected;
            self.last_known_content.insert(path, content);
            return;
        }
        if self.last_known_content.len() >= MAX_CACHED_SNAPSHOTS
            || self.last_known_bytes + new_len > MAX_CACHED_SNAPSHOT_TOTAL_BYTES
        {
            return;
        }
        self.last_known_bytes += new_len;
        self.last_known_content.insert(path, content);
    }

    fn git_head_content(&self, norm_path: &Path) -> Option<String> {
        let git_root = self.git_root.as_deref()?;
        let rel = norm_path.strip_prefix(git_root).ok()?;
        let rel_posix = rel
            .components()
            .filter_map(|c| c.as_os_str().to_str())
            .collect::<Vec<_>>()
            .join("/");
        if rel_posix.is_empty() {
            return None;
        }
        let spec = format!("HEAD:{rel_posix}");
        let out = Command::new("git")
            .arg("-C")
            .arg(git_root)
            .args(["show", &spec])
            .output()
            .ok()?;
        if !out.status.success() || out.stdout.len() as u64 > MAX_DIFF_SNAPSHOT_BYTES {
            return None;
        }
        String::from_utf8(out.stdout).ok()
    }

    /// Resolves a baseline when `ACTIVE` arrived after the file was already written
    /// on disk (`before == after`) or when `ACTIVE` was omitted.
    fn resolve_race_baseline(
        &self,
        action: &str,
        norm_path: Option<&Path>,
        after: &str,
    ) -> RaceBaseline {
        let Some(norm_path) = norm_path else {
            return RaceBaseline::NoOp;
        };
        if let Some(cached) = self.last_known_content.get(norm_path) {
            return if cached != after {
                RaceBaseline::Modified(cached.clone())
            } else {
                RaceBaseline::NoOp
            };
        }
        let Some(git_root) = self.git_root.as_deref() else {
            return RaceBaseline::NoOp;
        };
        if !norm_path.starts_with(git_root) {
            return RaceBaseline::NoOp;
        }
        if self.initially_dirty_paths.contains(norm_path) {
            // Dirty before the turn and evicted/skipped from cache: do not fall back to HEAD.
            return RaceBaseline::NoOp;
        }
        if let Some(head) = self.git_head_content(norm_path) {
            return if head != after {
                RaceBaseline::Modified(head)
            } else {
                RaceBaseline::NoOp
            };
        }
        if action == "write_file" {
            RaceBaseline::Created
        } else {
            RaceBaseline::NoOp
        }
    }

    pub(super) fn next_thought_step(
        &mut self,
        prefix: &str,
        thought: String,
        explicit_elapsed_ms: Option<u64>,
    ) -> CliStreamChunk {
        self.thought_seq += 1;
        let elapsed_ms =
            explicit_elapsed_ms.or_else(|| Some(self.step_started_at.elapsed().as_millis() as u64));
        self.step_started_at = Instant::now();
        CliStreamChunk::ThoughtStep {
            id: format!("{prefix}-thought-{}", self.thought_seq),
            thought,
            elapsed_ms,
        }
    }

    fn resolve_tool_path(&self, input: &Value) -> Option<PathBuf> {
        let raw = input.get("path").and_then(Value::as_str)?.trim();
        if raw.is_empty() {
            return None;
        }
        let p = PathBuf::from(raw);
        if p.is_absolute() {
            Some(p)
        } else if let Some(ws) = &self.workspace {
            Some(ws.join(p))
        } else {
            Some(p)
        }
    }

    fn read_snapshot(&self, input: &Value) -> Option<String> {
        let path = self.resolve_tool_path(input)?;
        read_text_file_bounded(&path)
    }

    fn enrich_edit_diff(
        &mut self,
        action: &str,
        input: &mut Value,
        before_content: Option<String>,
        result: &mut String,
    ) {
        if !matches!(action, "edit_file" | "write_file") {
            return;
        }
        let already_has_diff = input.get("hunks").is_some()
            || input.get("fileContent").is_some()
            || input.get("target").is_some()
            || input.get("replacement").is_some();
        if already_has_diff {
            if let Some(path) = self.resolve_tool_path(input) {
                let norm = normalize_cache_path(&path);
                if let Some(after) = read_text_file_bounded(&norm) {
                    self.remember_snapshot(norm, after);
                }
            }
            return;
        }
        let Some(path) = self.resolve_tool_path(input) else {
            return;
        };
        let norm_path = normalize_cache_path(&path);
        let Some(after) = read_text_file_bounded(&norm_path) else {
            return;
        };
        let path_label = input
            .get("path")
            .and_then(Value::as_str)
            .unwrap_or("file")
            .to_string();

        let effective = match before_content {
            None if action == "write_file" => RaceBaseline::Created,
            None => self.resolve_race_baseline(action, Some(&norm_path), &after),
            Some(before) if before != after => RaceBaseline::Modified(before),
            Some(_) => self.resolve_race_baseline(action, Some(&norm_path), &after),
        };

        // Always update the in-turn cache with the post-tool content so subsequent
        // edits to the same file diff incrementally against this step.
        self.remember_snapshot(norm_path, after.clone());

        let before = match effective {
            RaceBaseline::Created => {
                if let Some(obj) = input.as_object_mut() {
                    obj.insert("fileContent".to_string(), Value::String(after.clone()));
                }
                let diff_str: String = after.lines().map(|l| format!("+{l}\n")).collect();
                if !diff_str.trim().is_empty() {
                    *result = diff_str.trim_end().to_string();
                }
                return;
            }
            RaceBaseline::NoOp => return,
            RaceBaseline::Modified(before) => before,
        };

        let diff = similar::TextDiff::from_lines(&before, &after);
        let mut hunks = Vec::new();
        let mut old_all = Vec::new();
        let mut new_all = Vec::new();
        for group in diff.grouped_ops(0) {
            let mut old_lines = Vec::new();
            let mut new_lines = Vec::new();
            for op in group {
                for change in diff.iter_changes(&op) {
                    let line = change.value().trim_end_matches(['\r', '\n']);
                    match change.tag() {
                        similar::ChangeTag::Delete => old_lines.push(line.to_string()),
                        similar::ChangeTag::Insert => new_lines.push(line.to_string()),
                        similar::ChangeTag::Equal => {}
                    }
                }
            }
            if !old_lines.is_empty() || !new_lines.is_empty() {
                let old_text = old_lines.join("\n");
                let new_text = new_lines.join("\n");
                if !old_text.is_empty() {
                    old_all.push(old_text.clone());
                }
                if !new_text.is_empty() {
                    new_all.push(new_text.clone());
                }
                hunks.push(json!({ "oldText": old_text, "newText": new_text }));
            }
        }

        if !hunks.is_empty() {
            if let Some(obj) = input.as_object_mut() {
                obj.insert("hunks".to_string(), Value::Array(hunks));
                if !old_all.is_empty() {
                    obj.insert("target".to_string(), Value::String(old_all.join("\n")));
                }
                if !new_all.is_empty() {
                    obj.insert("replacement".to_string(), Value::String(new_all.join("\n")));
                }
            }
            let unified = diff
                .unified_diff()
                .context_radius(2)
                .header(&path_label, &path_label)
                .to_string();
            if !unified.trim().is_empty() {
                *result = unified.trim_end().to_string();
            }
        }
    }

    pub(super) fn pending_action(&self, call_id: &str) -> Option<&str> {
        self.pending.get(call_id).map(|tool| tool.action.as_str())
    }

    pub(super) fn start(
        &mut self,
        call_id: String,
        action: String,
        input: Value,
    ) -> Option<CliStreamChunk> {
        if self.pending.contains_key(&call_id) {
            return None;
        }
        let before_content = if matches!(action.as_str(), "edit_file" | "write_file") {
            self.read_snapshot(&input)
        } else {
            if action == "read_file" {
                if let Some(path) = self.resolve_tool_path(&input) {
                    let norm = normalize_cache_path(&path);
                    if !self.last_known_content.contains_key(&norm) {
                        if let Some(content) = read_text_file_bounded(&norm) {
                            self.remember_snapshot(norm, content);
                        }
                    }
                }
            }
            None
        };
        self.pending.insert(
            call_id.clone(),
            PendingCliTool {
                action: action.clone(),
                input: input.clone(),
                before_content,
            },
        );
        Some(CliStreamChunk::ToolStart {
            call_id,
            action,
            input,
        })
    }

    pub(super) fn finish(
        &mut self,
        call_id: String,
        fallback_action: Option<String>,
        fallback_input: Option<Value>,
        mut result: String,
        success: bool,
        elapsed_ms: Option<u64>,
    ) -> Vec<CliStreamChunk> {
        let mut out = Vec::new();
        let (action, mut input, before_content) = if let Some(prev) = self.pending.remove(&call_id)
        {
            (prev.action, prev.input, prev.before_content)
        } else {
            let action = fallback_action.unwrap_or_else(|| "cli_tool".to_string());
            let input = fallback_input.unwrap_or_else(|| json!({}));
            out.push(CliStreamChunk::ToolStart {
                call_id: call_id.clone(),
                action: action.clone(),
                input: input.clone(),
            });
            (action, input, None)
        };
        if success {
            self.enrich_edit_diff(&action, &mut input, before_content, &mut result);
        }
        self.step_started_at = Instant::now();
        out.push(CliStreamChunk::ToolEnd {
            call_id,
            action,
            input,
            result,
            success,
            elapsed_ms,
        });
        out
    }

    pub(super) fn flush_unfinished(&mut self, exited_ok: bool) -> Vec<CliStreamChunk> {
        self.pending
            .drain()
            .map(|(call_id, tool)| CliStreamChunk::ToolEnd {
                call_id,
                action: tool.action,
                input: tool.input,
                result: if exited_ok {
                    "Completed".to_string()
                } else {
                    "error: CLI process exited before tool completed".to_string()
                },
                success: exited_ok,
                elapsed_ms: None,
            })
            .collect()
    }
}

pub(super) fn first_string_field<'a>(
    obj: &'a Map<String, Value>,
    keys: &[&str],
) -> Option<&'a str> {
    for &key in keys {
        if let Some(s) = obj.get(key).and_then(Value::as_str) {
            let trimmed = s.trim();
            if !trimmed.is_empty() {
                return Some(trimmed);
            }
        }
    }
    None
}

/// Returns true for raster image paths whose `read_file` / `view_file` events
/// should be normalized to Mint's canonical `view_image` action. `.svg` is
/// intentionally excluded because agents frequently read/edit SVG XML as text.
pub(crate) fn is_raster_image_path(path: &str) -> bool {
    let trimmed = path.trim();
    let without_query = trimmed.split(['?', '#']).next().unwrap_or(trimmed);
    let ext = std::path::Path::new(without_query)
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase());
    matches!(
        ext.as_deref(),
        Some("png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp")
    )
}

/// Normalizes external CLI tool names and parameter keys (`agy`, `claude`,
/// `codex`, `gemini`) into Mint's canonical tool schema so CLI TUI, Desktop UI,
/// and Web UI render them identically to native Mint tools.
pub(crate) fn normalize_cli_tool(raw_name: &str, raw_params: &Value) -> (String, Value) {
    let trimmed = raw_name.trim();
    let lower = trimmed.to_ascii_lowercase();
    let mut normalized = match raw_params {
        Value::Object(map) => map.clone(),
        _ => Map::new(),
    };

    let copy_first =
        |src: &Map<String, Value>, dst: &mut Map<String, Value>, dest: &str, keys: &[&str]| {
            if !dst.contains_key(dest) {
                if let Some(val) = first_string_field(src, keys) {
                    dst.insert(dest.to_string(), Value::String(val.to_string()));
                }
            }
        };

    let src_snapshot = normalized.clone();
    let action = match lower.as_str() {
        "view_image" => {
            copy_first(
                &src_snapshot,
                &mut normalized,
                "path",
                &[
                    "path",
                    "Path",
                    "AbsolutePath",
                    "file_path",
                    "File",
                    "target_file",
                ],
            );
            "view_image".to_string()
        }
        "read_file" | "view_file" | "read" | "view_file_outline" | "view_code_item" => {
            copy_first(
                &src_snapshot,
                &mut normalized,
                "path",
                &[
                    "path",
                    "Path",
                    "AbsolutePath",
                    "file_path",
                    "filePath",
                    "File",
                    "target_file",
                ],
            );
            let copy_line_num = |src: &Map<String, Value>,
                                 dst: &mut Map<String, Value>,
                                 dest: &str,
                                 keys: &[&str]| {
                if !dst.contains_key(dest) {
                    for &k in keys {
                        if let Some(n) = src.get(k).and_then(|v| {
                            v.as_u64()
                                .or_else(|| v.as_str().and_then(|s| s.trim().parse::<u64>().ok()))
                        }) {
                            dst.insert(dest.to_string(), Value::from(n));
                            break;
                        }
                    }
                }
            };
            copy_line_num(
                &src_snapshot,
                &mut normalized,
                "startLine",
                &["startLine", "start_line", "StartLine"],
            );
            copy_line_num(
                &src_snapshot,
                &mut normalized,
                "endLine",
                &["endLine", "end_line", "EndLine"],
            );
            let has_line_range = [
                "start_line",
                "end_line",
                "startLine",
                "endLine",
                "StartLine",
                "EndLine",
            ]
            .iter()
            .any(|key| src_snapshot.get(*key).is_some_and(|v| !v.is_null()));
            let is_image_read = matches!(lower.as_str(), "read_file" | "view_file" | "read")
                && !has_line_range
                && normalized
                    .get("path")
                    .and_then(Value::as_str)
                    .is_some_and(is_raster_image_path);
            if is_image_read {
                "view_image".to_string()
            } else {
                "read_file".to_string()
            }
        }
        "list_dir" | "list_directory" | "list_files" | "ls" | "list" => {
            copy_first(
                &src_snapshot,
                &mut normalized,
                "path",
                &[
                    "path",
                    "DirectoryPath",
                    "directory",
                    "dir",
                    "SearchDirectory",
                ],
            );
            "list_dir".to_string()
        }
        "find_by_name" | "find_files" | "glob" => {
            copy_first(
                &src_snapshot,
                &mut normalized,
                "path",
                &["path", "SearchDirectory", "directory"],
            );
            copy_first(
                &src_snapshot,
                &mut normalized,
                "pattern",
                &["pattern", "Pattern", "glob"],
            );
            "find_files".to_string()
        }
        "grep_search" | "grep" | "search_files" => {
            copy_first(
                &src_snapshot,
                &mut normalized,
                "query",
                &["query", "Query", "pattern", "Pattern"],
            );
            copy_first(
                &src_snapshot,
                &mut normalized,
                "path",
                &["path", "SearchPath", "directory"],
            );
            "grep_search".to_string()
        }
        "replace_file_content"
        | "multi_replace_file_content"
        | "edit_file"
        | "edit"
        | "multiedit"
        | "sed_file"
        | "notebook_edit"
        | "apply_patch"
        | "patch" => {
            copy_first(
                &src_snapshot,
                &mut normalized,
                "path",
                &[
                    "path",
                    "TargetFile",
                    "Path",
                    "file_path",
                    "filePath",
                    "target_file",
                    "NotebookPath",
                ],
            );
            // Normalize edit hunks so CLI TUI (`diff_text`) and Desktop/Web (`agentActivity.ts`)
            // can render colored inline diff previews and `+N -M` stats.
            let mut hunks = Vec::new();
            if let Some(chunks) = src_snapshot
                .get("ReplacementChunks")
                .or_else(|| src_snapshot.get("edits"))
                .and_then(Value::as_array)
            {
                for chunk in chunks {
                    let old_text = chunk
                        .get("TargetContent")
                        .or_else(|| chunk.get("old_string"))
                        .or_else(|| chunk.get("oldString"))
                        .or_else(|| chunk.get("oldText"))
                        .or_else(|| chunk.get("target"))
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    let new_text = chunk
                        .get("ReplacementContent")
                        .or_else(|| chunk.get("new_string"))
                        .or_else(|| chunk.get("newString"))
                        .or_else(|| chunk.get("newText"))
                        .or_else(|| chunk.get("replacement"))
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    if !old_text.is_empty() || !new_text.is_empty() {
                        hunks.push(json!({ "oldText": old_text, "newText": new_text }));
                    }
                }
            } else {
                let old_text = first_string_field(
                    &src_snapshot,
                    &[
                        "TargetContent",
                        "Target",
                        "target",
                        "old_string",
                        "oldString",
                        "oldText",
                        "old_text",
                    ],
                )
                .unwrap_or("");
                let new_text = first_string_field(
                    &src_snapshot,
                    &[
                        "ReplacementContent",
                        "Replacement",
                        "replacement",
                        "new_string",
                        "newString",
                        "newText",
                        "new_text",
                    ],
                )
                .unwrap_or("");
                if !old_text.is_empty() || !new_text.is_empty() {
                    hunks.push(json!({ "oldText": old_text, "newText": new_text }));
                }
            }
            if !hunks.is_empty() {
                let joined_old = hunks
                    .iter()
                    .filter_map(|h| h.get("oldText").and_then(Value::as_str))
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join("\n");
                let joined_new = hunks
                    .iter()
                    .filter_map(|h| h.get("newText").and_then(Value::as_str))
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join("\n");
                if !normalized.contains_key("hunks") {
                    normalized.insert("hunks".to_string(), Value::Array(hunks));
                }
                if !normalized.contains_key("target") && !joined_old.is_empty() {
                    normalized.insert("target".to_string(), Value::String(joined_old));
                }
                if !normalized.contains_key("replacement") && !joined_new.is_empty() {
                    normalized.insert("replacement".to_string(), Value::String(joined_new));
                }
            }
            "edit_file".to_string()
        }
        "write_to_file" | "write_file" | "write" => {
            copy_first(
                &src_snapshot,
                &mut normalized,
                "path",
                &[
                    "path",
                    "TargetFile",
                    "Path",
                    "file_path",
                    "filePath",
                    "target_file",
                ],
            );
            copy_first(
                &src_snapshot,
                &mut normalized,
                "fileContent",
                &[
                    "fileContent",
                    "file_content",
                    "CodeContent",
                    "Content",
                    "content",
                ],
            );
            "write_file".to_string()
        }
        "run_command" | "run_shell" | "run_shell_command" | "bash" | "shell"
        | "command_execution" => {
            copy_first(
                &src_snapshot,
                &mut normalized,
                "command",
                &["command", "CommandLine", "cmd", "script"],
            );
            "run_shell".to_string()
        }
        "search_web" | "web_search" | "websearch" => {
            copy_first(
                &src_snapshot,
                &mut normalized,
                "query",
                &["query", "Query", "search_term"],
            );
            "web_search".to_string()
        }
        _ => {
            copy_first(
                &src_snapshot,
                &mut normalized,
                "path",
                &["path", "Path", "TargetFile", "file_path", "DirectoryPath"],
            );
            copy_first(
                &src_snapshot,
                &mut normalized,
                "command",
                &["command", "CommandLine", "cmd"],
            );
            if trimmed.is_empty() {
                "cli_tool".to_string()
            } else {
                trimmed.to_string()
            }
        }
    };

    (action, Value::Object(normalized))
}

pub(super) fn summarize_cli_tool_result(
    action: &str,
    input: &Value,
    raw_output: Option<&str>,
    success: bool,
) -> String {
    if let Some(out) = raw_output.map(str::trim).filter(|s| !s.is_empty()) {
        return out.to_string();
    }
    let target = input
        .get("path")
        .or_else(|| input.get("command"))
        .or_else(|| input.get("query"))
        .and_then(Value::as_str)
        .unwrap_or("");
    if !success {
        return if target.is_empty() {
            format!("error: {action} failed")
        } else {
            format!("error: {action} failed on {target}")
        };
    }
    if target.is_empty() {
        format!("{action} completed")
    } else {
        format!("{action}: {target}")
    }
}
