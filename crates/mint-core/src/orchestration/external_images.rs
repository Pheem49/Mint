//! Brings images made inside an external CLI (`claude`, `codex`, `agy`,
//! `opencode`) back into the conversation as Mint artifacts.
//!
//! A CLI drives its own browser, so Mint only sees tool events. An image counts
//! when the CLI opened it, returned it inline, or named a file written during
//! this step. Each picture is delivered once.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64_STANDARD};
use serde_json::Value;

use crate::chat::{ChatRequest, ChatStreamEvent};
use crate::mcp_result::McpArtifact;
use crate::media::tool_images;

use super::AgentProgress;

/// Artifact source for images the CLI produced, as opposed to ones it viewed.
const PRODUCED: &str = "cli_image";
const MAX_IMAGES_PER_STEP: usize = 12;
/// File timestamps come from a coarser clock than `SystemTime::now`.
const CLOCK_SLACK: Duration = Duration::from_millis(20);

pub(super) struct ExternalImages {
    chat: String,
    workspace: Option<PathBuf>,
    started: SystemTime,
    seen: HashSet<String>,
    /// Calls that already returned their picture inline.
    inline_calls: HashSet<String>,
    delivered: usize,
    /// Set once a CLI reports activity; API providers never do.
    active: bool,
}

impl ExternalImages {
    pub(super) fn new(request: &ChatRequest) -> Self {
        let started = SystemTime::now();
        Self {
            chat: request.chat_id.clone().unwrap_or_else(|| "cli".into()),
            workspace: request
                .workspace_path
                .as_deref()
                .map(str::trim)
                .filter(|path| !path.is_empty())
                .map(PathBuf::from),
            started: started.checked_sub(CLOCK_SLACK).unwrap_or(started),
            seen: HashSet::new(),
            inline_calls: HashSet::new(),
            delivered: 0,
            active: false,
        }
    }

    /// The artifacts `event` brings in, to publish before the event itself.
    pub(super) fn observe(&mut self, event: &ChatStreamEvent) -> Option<AgentProgress> {
        match event {
            ChatStreamEvent::ExternalToolStart { .. }
            | ChatStreamEvent::ExternalSubagentStarted { .. } => {
                self.active = true;
                None
            }
            ChatStreamEvent::ExternalToolImages { call_id, data_uris } => {
                self.active = true;
                self.inline_calls.insert(call_id.clone());
                let found = data_uris
                    .iter()
                    .enumerate()
                    .filter_map(|(index, uri)| {
                        let (_, data) = uri.split_once(";base64,")?;
                        let bytes = BASE64_STANDARD.decode(data.trim()).ok()?;
                        self.save(&bytes, &format!("image-{}", index + 1), call_id, PRODUCED)
                    })
                    .collect();
                progress(call_id, found)
            }
            ChatStreamEvent::ExternalToolEnd {
                call_id,
                action,
                input,
                result,
                success,
                subagent,
                ..
            } => {
                self.active = true;
                if action == "view_image" {
                    let path = input.get("path").and_then(Value::as_str)?;
                    let path = self.resolve(path.trim())?;
                    // A subagent's own reading stays private unless it made the image.
                    if !success || (subagent.is_some() && !self.is_fresh(&path)) {
                        return None;
                    }
                    let source = if subagent.is_some() {
                        PRODUCED
                    } else {
                        "view_image"
                    };
                    let found = self.save_file(&path, call_id, source);
                    return progress(call_id, found.into_iter().collect());
                }
                let text = capture_text(action, input, result)?;
                if self.inline_calls.contains(call_id) {
                    // The same capture, saved to disk as well.
                    for path in self.fresh_files(&text) {
                        if let Some(bytes) = read_image(&path) {
                            self.seen.insert(tool_images::content_key(&bytes));
                        }
                    }
                    return None;
                }
                self.collect(&text, call_id)
            }
            ChatStreamEvent::ExternalSubagentFinished {
                subagent,
                summary_preview,
                ..
            } => self.collect(summary_preview, subagent),
            _ => None,
        }
    }

    /// Images the CLI's final reply names that no tool event revealed, such as
    /// files written by a script.
    pub(super) fn finish(&mut self, reply: &str) -> Option<AgentProgress> {
        if !self.active {
            return None;
        }
        self.collect(reply, "cli-reply")
    }

    fn collect(&mut self, text: &str, call_id: &str) -> Option<AgentProgress> {
        let found = self
            .fresh_files(text)
            .iter()
            .filter_map(|path| self.save_file(path, call_id, PRODUCED))
            .collect();
        progress(call_id, found)
    }

    fn fresh_files(&self, text: &str) -> Vec<PathBuf> {
        let mut files = Vec::new();
        for candidate in image_paths(text) {
            if let Some(path) = self.resolve(&candidate)
                && self.is_fresh(&path)
                && !is_attachment_copy(&path)
                && !files.contains(&path)
            {
                files.push(path);
            }
        }
        files
    }

    fn resolve(&self, raw: &str) -> Option<PathBuf> {
        if raw.is_empty() {
            return None;
        }
        if let Some(rest) = raw.strip_prefix("~/") {
            return Some(dirs::home_dir()?.join(rest));
        }
        let path = Path::new(raw);
        Some(match &self.workspace {
            Some(workspace) if path.is_relative() => workspace.join(path),
            _ => path.to_path_buf(),
        })
    }

    fn is_fresh(&self, path: &Path) -> bool {
        path.metadata()
            .and_then(|meta| meta.modified())
            .is_ok_and(|modified| modified >= self.started)
    }

    fn save_file(&mut self, path: &Path, call_id: &str, source: &str) -> Option<McpArtifact> {
        let name = path.file_name()?.to_str()?;
        self.save(&read_image(path)?, name, call_id, source)
    }

    fn save(
        &mut self,
        bytes: &[u8],
        name: &str,
        call_id: &str,
        source: &str,
    ) -> Option<McpArtifact> {
        let key = tool_images::content_key(bytes);
        if self.delivered >= MAX_IMAGES_PER_STEP || self.seen.contains(&key) {
            return None;
        }
        // The content decides the type: tools do write JPEG data into `.png` files.
        let format = image::guess_format(bytes).ok()?;
        let name = if Path::new(name).extension().is_some() {
            name.to_owned()
        } else {
            format!("{name}.{}", format.extensions_str().first()?)
        };
        let artifact = tool_images::save(
            bytes,
            format.to_mime_type(),
            &name,
            &self.chat,
            call_id,
            source,
            None,
        )
        .ok()?
        .artifacts
        .pop()?;
        self.seen.insert(key);
        self.delivered += 1;
        Some(artifact)
    }
}

fn progress(call_id: &str, artifacts: Vec<McpArtifact>) -> Option<AgentProgress> {
    (!artifacts.is_empty()).then(|| AgentProgress::ToolArtifacts {
        call_id: call_id.to_owned(),
        artifacts,
        warnings: Vec::new(),
    })
}

/// The part of a finished tool call that can name an image it captured. Output
/// is read for browser commands only: a build also lists the images it copied.
fn capture_text(action: &str, input: &Value, result: &str) -> Option<String> {
    if action == "run_shell" {
        let command = input.get("command").and_then(Value::as_str)?;
        let lower = command.to_ascii_lowercase();
        let mut text = command.to_owned();
        if ["chrom", "msedge", "playwright", "puppeteer", "screenshot"]
            .iter()
            .any(|word| lower.contains(word))
            || lower.contains("browser run")
        {
            text.push('\n');
            text.push_str(result);
        }
        // Chrome's default file name.
        if lower.contains("--screenshot") && !lower.contains("--screenshot=") {
            text.push_str("\nscreenshot.png");
        }
        return Some(text);
    }
    action
        .to_ascii_lowercase()
        .contains("screenshot")
        .then(|| format!("{input}\n{result}"))
}

/// Every local path in `text` with an image extension. Quoted text and links are
/// tried whole first, so paths containing spaces work.
fn image_paths(text: &str) -> Vec<String> {
    let mut paths = Vec::new();
    for segment in text.split([
        '"', '\'', '`', '(', ')', '<', '>', '[', ']', '=', '\n', '\r',
    ]) {
        for part in std::iter::once(segment).chain(segment.split([' ', '\t', ',', ';', '|'])) {
            let part = part.trim();
            let part = part.strip_prefix("file://").unwrap_or(part);
            let part = part.trim_end_matches(['.', ',', ':', ';', '!', '?', '*', '\\']);
            let part = part.trim_start_matches(['*', '@']);
            if !part.contains("://")
                && crate::chat::is_raster_image_path(part)
                && !paths.iter().any(|known| known == part)
            {
                paths.push(part.to_owned());
            }
        }
    }
    paths
}

fn read_image(path: &Path) -> Option<Vec<u8>> {
    let meta = path.metadata().ok()?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > tool_images::ORIGINAL_LIMIT as u64 {
        return None;
    }
    std::fs::read(path).ok()
}

/// Temporary copies of the user's own attachments, already shown on their message.
fn is_attachment_copy(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.starts_with("mint-cli-img-"))
}
