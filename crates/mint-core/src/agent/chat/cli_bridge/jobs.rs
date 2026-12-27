//! Lists the shell commands a provider CLI is running in Background tasks.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use serde_json::Value;

use super::process_guard::CliProcessSlot;
use crate::ChatRequest;
use crate::bg_shell::{ForegroundJob, JobContext, JobStatus, chat_context, clean_title};

/// Every CLI's tool events pass through here already normalized, so this needs
/// no per-provider parsing. Dropped with the turn, which closes what is left.
pub(super) struct CliJobs {
    context: JobContext,
    source: &'static str,
    process: CliProcessSlot,
    running: HashMap<String, (Instant, ForegroundJob)>,
}

impl CliJobs {
    pub(super) fn new(request: &ChatRequest, provider: &str, process: CliProcessSlot) -> Self {
        let workspace = request
            .workspace_path
            .as_deref()
            .filter(|path| !path.trim().is_empty())
            .map(PathBuf::from)
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_default();
        Self {
            context: chat_context(&workspace, request.chat_id.as_deref().unwrap_or_default()),
            source: match provider {
                "anthropic" => "Claude",
                "openai" => "Codex",
                "gemini" => "Antigravity",
                "opencode" => "OpenCode",
                _ => "CLI",
            },
            process,
            running: HashMap::new(),
        }
    }

    pub(super) fn started(&mut self, call_id: &str, action: &str, input: &Value) {
        if !self.running.contains_key(call_id)
            && let Some(job) = self.job(action, input, Duration::ZERO)
        {
            self.running
                .insert(call_id.to_owned(), (Instant::now(), job));
        }
    }

    pub(super) fn ended(
        &mut self,
        call_id: &str,
        action: &str,
        input: &Value,
        result: &str,
        success: bool,
        elapsed_ms: Option<u64>,
    ) {
        let Some((started, mut job)) = self.running.remove(call_id) else {
            return;
        };
        // OpenCode reports a command only once it is over, with its duration.
        let elapsed = Duration::from_millis(elapsed_ms.unwrap_or_default());
        if elapsed > started.elapsed() + Duration::from_secs(1)
            && let Some(earlier) = self.job(action, input, elapsed)
        {
            job = earlier;
        }
        let status = if success {
            JobStatus::Exited(0)
        } else {
            exit_code(result).map_or_else(
                || JobStatus::Failed(format!("{} reported a failure", self.source)),
                JobStatus::Exited,
            )
        };
        job.finish(result, status);
    }

    fn job(&self, action: &str, input: &Value, ago: Duration) -> Option<ForegroundJob> {
        let command = input
            .get("command")
            .and_then(Value::as_str)
            .filter(|command| action == "run_shell" && !command.trim().is_empty())
            .map(unwrap_shell)?;
        let process = self.process.clone();
        let stopped = command.clone();
        Some(ForegroundJob::start_earlier(
            JobContext {
                title: clean_title(input.get("description").and_then(Value::as_str)),
                ..self.context.clone()
            },
            &command,
            Some(self.source),
            Box::new(move || process.kill_command(&stopped)),
            ago,
        ))
    }
}

/// Codex reports `/usr/bin/bash -lc '<command>'`; show only the command.
fn unwrap_shell(command: &str) -> String {
    match shlex::split(command).as_deref() {
        Some([shell, flag, inner])
            if shell.ends_with("sh") && matches!(flag.as_str(), "-c" | "-lc") =>
        {
            inner.clone()
        }
        _ => command.to_owned(),
    }
}

/// Claude starts a failed command's result with `Exit code N`.
fn exit_code(result: &str) -> Option<i32> {
    result
        .strip_prefix("Exit code ")?
        .split_whitespace()
        .next()?
        .parse()
        .ok()
}
