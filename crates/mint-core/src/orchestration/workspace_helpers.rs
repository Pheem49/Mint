use std::path::{Path, PathBuf};

use super::*;

pub(super) fn validate_workspace_file_write(
    root: &Path,
    config: &MintConfig,
    path: &Path,
) -> Result<(), OrchestrationError> {
    let root = assert_path_capability(root, Capability::Write, config)
        .map_err(|e| OrchestrationError::Agent(e.to_string()))?;
    let target = assert_path_capability(&root.join(path), Capability::Write, config)
        .map_err(|e| OrchestrationError::Agent(e.to_string()))?;
    if !target.starts_with(&root) {
        return Err(OrchestrationError::Agent(format!(
            "write_file path escapes workspace root: {}",
            target.display()
        )));
    }
    if target.exists() {
        if target.is_dir() {
            return Err(OrchestrationError::Agent(format!(
                "write_file target is a directory: {}",
                target.display()
            )));
        }
        if !reliability::has_read_file(&target) {
            return Err(OrchestrationError::Agent(format!(
                "Cannot overwrite existing file '{}' with write_file before reading it in this turn. \
                 Call read_file on '{}' first to inspect its current contents, or use apply_patch for targeted edits.",
                target.display(),
                path.display()
            )));
        }
    }
    Ok(())
}

pub(super) fn run_git(root: &Path, args: &[&str]) -> Result<String, OrchestrationError> {
    let output = Command::new("git")
        .args(args)
        .current_dir(root)
        .output()
        .map_err(|e| OrchestrationError::Agent(format!("unable to run git: {e}")))?;
    Ok(format!(
        "exit: {}\nstdout:\n{}\nstderr:\n{}",
        output.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    ))
}

pub(super) fn detect_project(root: &Path) -> Value {
    let deep = crate::system::project_detector::detect_project_deep(root);
    serde_json::to_value(&deep).unwrap_or_else(|_| {
        serde_json::json!({
            "root": root,
            "summarySentence": deep.summary_sentence,
            "languages": deep.languages,
            "packageManagers": deep.package_managers,
            "frameworks": deep.frameworks,
            "testRunners": deep.test_runners,
            "diagnostics": deep.diagnostics,
            "workspacePackages": deep.workspace_packages,
            "testFilesCount": deep.test_files_count,
        })
    })
}

pub(super) fn list_tests(root: &Path, config: &MintConfig) -> Result<Value, OrchestrationError> {
    let files = list_code_files(root, usize::MAX, config)
        .map_err(|e| OrchestrationError::Agent(e.to_string()))?;
    let test_files = files
        .into_iter()
        .filter(|file| {
            let path = file.path.to_string_lossy();
            path.contains("/tests/")
                || path.ends_with("_test.rs")
                || path.ends_with(".test.ts")
                || path.ends_with(".test.tsx")
                || path.ends_with(".spec.ts")
                || path.ends_with(".spec.tsx")
                || path.ends_with("_test.py")
        })
        .map(|file| file.path)
        .collect::<Vec<_>>();
    let package_scripts = package_test_scripts(root);
    Ok(serde_json::json!({
        "testFiles": test_files,
        "packageScripts": package_scripts,
        "cargo": root.join("Cargo.toml").exists(),
    }))
}

pub(super) fn package_test_scripts(root: &Path) -> BTreeMap<String, String> {
    let path = root.join("package.json");
    let Ok(raw) = std::fs::read_to_string(path) else {
        return BTreeMap::new();
    };
    let Ok(value) = serde_json::from_str::<Value>(&raw) else {
        return BTreeMap::new();
    };
    value
        .get("scripts")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter(|(name, _)| {
            let lower = name.to_ascii_lowercase();
            lower.contains("test")
                || lower.contains("check")
                || lower.contains("lint")
                || lower.contains("build")
                || lower.contains("type")
        })
        .filter_map(|(name, command)| Some((name.clone(), command.as_str()?.to_owned())))
        .collect()
}

pub(super) async fn read_diagnostics(
    root: &Path,
    config: &MintConfig,
    chat_id: &str,
) -> Result<String, OrchestrationError> {
    let command = if root.join("Cargo.toml").exists() {
        Some("cargo check")
    } else {
        let scripts = package_test_scripts(root);
        if scripts.contains_key("typecheck") {
            Some("npm run -s typecheck")
        } else if scripts.contains_key("check") {
            Some("npm run -s check")
        } else if scripts.contains_key("build") {
            Some("npm run -s build")
        } else {
            None
        }
    };
    match command {
        Some(command) => run_shell(root, config, chat_id, command, "", None).await,
        None => Ok("No diagnostics command detected.".into()),
    }
}

pub(super) fn view_image(path: &Path, config: &MintConfig) -> Result<String, OrchestrationError> {
    let path = assert_path_capability(path, Capability::Read, config)
        .map_err(|e| OrchestrationError::Agent(e.to_string()))?;
    let extension = path
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let mime = match extension.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        _ => {
            return Err(OrchestrationError::Agent(format!(
                "unsupported image type: {}",
                path.display()
            )));
        }
    };
    let metadata = std::fs::metadata(&path)
        .map_err(|e| OrchestrationError::Agent(format!("cannot stat image: {e}")))?;
    if metadata.len() > crate::media::tool_images::ORIGINAL_LIMIT as u64 {
        return Err(OrchestrationError::Agent(
            "Image exceeds 20 MiB; use a smaller capture.".into(),
        ));
    }
    let bytes = std::fs::read(&path)
        .map_err(|e| OrchestrationError::Agent(format!("cannot read image: {e}")))?;
    crate::media::tool_images::prepare(&bytes, mime)
        .map(|image| image.data_uri)
        .map_err(OrchestrationError::Agent)
}

#[cfg(test)]
mod image_size_regressions {
    use super::*;
    #[test]
    fn a_large_valid_image_is_prepared_for_the_model_instead_of_discarded() {
        let path =
            std::env::temp_dir().join(format!("mint-large-image-{}.png", uuid::Uuid::new_v4()));
        let mut seed = 123456789u32;
        let image = image::RgbImage::from_fn(1400, 900, |_, _| {
            let mut p = [0; 3];
            for v in &mut p {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                *v = seed as u8;
            }
            image::Rgb(p)
        });
        image.save(&path).unwrap();
        assert!(std::fs::metadata(&path).unwrap().len() > 2_000_000);
        let mut config = MintConfig::default();
        config.allowed_read_paths.push(std::env::temp_dir());
        let result = view_image(&path, &config);
        let _ = std::fs::remove_file(path);
        let image = result.unwrap();
        assert!(image.starts_with("data:image/"));
        assert!(image.len() < 2_700_000);
    }
}

// `async` and dispatched onto tokio's blocking-thread-pool via
// `spawn_blocking` (not called synchronously in place) because
// `run_shell_command` is a plain blocking `std::process::Command` call —
// possibly for as long as the command itself runs (`du -xhd1 /`, a build,
// a sleep, ...). `execute_tool`'s caller races this whole future against
// `wait_for_escape_interrupt` inside one `tokio::select!` in `mint-cli`,
// which only *interleaves* futures on the current task rather than giving
// each its own OS thread — a blocking call left in place here would never
// yield control back to the executor, so the Esc-watcher (and, in the CLI,
// keystrokes typed into the mid-turn input box) would starve for the
// command's entire duration, not just get delayed. `spawn_blocking` moves
// the actual blocking work to a dedicated thread so this task's `.await`
// point here is a real yield.
pub(super) async fn run_shell(
    root: &Path,
    config: &MintConfig,
    chat_id: &str,
    command: &str,
    retry_reason: &str,
    title: Option<String>,
) -> Result<String, OrchestrationError> {
    run_shell_in(root, config, chat_id, command, retry_reason, title, false).await
}

/// Runs a command nobody approved, so it is confined to the workspace with no
/// network, and never falls back to running without the sandbox.
pub(super) async fn run_shell_restricted(
    root: &Path,
    config: &MintConfig,
    chat_id: &str,
    command: &str,
    retry_reason: &str,
    title: Option<String>,
) -> Result<String, OrchestrationError> {
    run_shell_in(root, config, chat_id, command, retry_reason, title, true).await
}

async fn run_shell_in(
    root: &Path,
    config: &MintConfig,
    chat_id: &str,
    command: &str,
    retry_reason: &str,
    title: Option<String>,
    restricted: bool,
) -> Result<String, OrchestrationError> {
    run_control::check()?;
    if let Err(reason) = reliability::before_shell(command, retry_reason) {
        return Ok(format!("Skipped: {reason}"));
    }
    let root = root.to_path_buf();
    let config = config.clone();
    let chat_id = chat_id.to_owned();
    let command = command.to_owned();
    let turn = run_control::token();
    // Stopping this command alone leaves the turn running.
    let cancellation = turn
        .as_ref()
        .map_or_else(Default::default, |turn| turn.child_token());
    let job = crate::bg_shell::ForegroundJob::start(
        crate::bg_shell::JobContext {
            title,
            ..crate::bg_shell::chat_context(&root, &chat_id)
        },
        &command,
        None,
        Box::new({
            let cancellation = cancellation.clone();
            move || {
                cancellation.cancel();
                Ok(())
            }
        }),
    );
    let context = job.promotable_context();
    let output = {
        let command = command.clone();
        tokio::task::spawn_blocking(move || {
            crate::bg_shell::with_context(context, || {
                if restricted {
                    return crate::shell::run_restricted(&command, &root, &config, &cancellation);
                }
                crate::shell::run_shell_command_cancellable(
                    &command,
                    &root,
                    true,
                    &config,
                    Some(&chat_id),
                    Some(&cancellation),
                )
            })
        })
        .await
        .map_err(|e| OrchestrationError::Agent(format!("shell command task panicked: {e}")))?
        .map_err(|e| OrchestrationError::Agent(e.to_string()))?
    };
    if output.job_id.is_some() {
        job.promoted();
    } else {
        job.finish(
            "",
            match output.status {
                _ if output.cancelled => crate::bg_shell::JobStatus::Killed,
                Some(code) => crate::bg_shell::JobStatus::Exited(code),
                None => crate::bg_shell::JobStatus::Failed("Ended without an exit code".into()),
            },
        );
    }
    let status_str = if let Some(job_id) = &output.job_id {
        format!("running_in_background (job_id: {job_id})")
    } else {
        output
            .status
            .map_or_else(|| "unknown".into(), |status| status.to_string())
    };

    reliability::record_shell(&output);

    let warning_line = output
        .sandbox_warning
        .as_deref()
        .map(|warning| format!("\n[Warning] {warning}"))
        .unwrap_or_default();

    let notice = if let Some(job_id) = &output.job_id {
        format!(
            "\n[SYSTEM NOTICE] The command exceeded 180s and is STILL RUNNING in the background (job_id: {job_id}). \
             DO NOT retry or run an alternative script. Use shell_output(job_id: \"{job_id}\") to monitor its progress.\n"
        )
    } else if output.cancelled && !run_control::cancelled() {
        "\n[SYSTEM NOTICE] The user stopped this command. Do not run it again unless they ask.\n"
            .into()
    } else if restricted && output.status != Some(0) {
        "\n[SYSTEM NOTICE] This ran without asking the user, inside a sandbox with no network and \
         no writes outside the workspace. If that is why it failed, run it once more with \
         \"unsandboxed\": true and the user will be asked.\n"
            .into()
    } else {
        String::new()
    };

    Ok(format!(
        "exit: {}\nmode: {}\nsandboxed: {}{}{}\nstdout:\n{}\nstderr:\n{}",
        status_str,
        output.mode,
        output.sandboxed,
        warning_line,
        notice,
        output.stdout,
        output.stderr
    ))
}

pub(super) fn workspace_context(root: &Path) -> String {
    let deep = crate::system::project_detector::detect_project_deep(root);
    let mut context = String::from("Automatic workspace context:\n");
    context.push_str(&format!(
        "Project Architecture: {}\n",
        deep.summary_sentence
    ));
    context.push_str(&format!(
        "Git status:\n{}\n",
        command_output(root, "git", &["status", "--short"])
    ));
    context.push_str(&format!(
        "Diff summary:\n{}\n",
        command_output(root, "git", &["diff", "--stat"])
    ));
    let plan_path = root.join(".agents").join("plans").join("active_plan.json");
    if let Ok(content) = std::fs::read_to_string(plan_path) {
        if let Ok(plan) = serde_json::from_str::<ActivePlan>(&content) {
            let done = plan
                .tasks
                .iter()
                .filter(|t| t.status == "completed")
                .count();
            context.push_str(&format!(
                "Active Plan Checklist: \"{}\" ({}/{} steps completed)\n",
                plan.objective,
                done,
                plan.tasks.len()
            ));
            for task in &plan.tasks {
                let mark = if task.status == "completed" {
                    "[✓]"
                } else if task.status == "in_progress" {
                    "[>]"
                } else {
                    "[ ]"
                };
                context.push_str(&format!("  {} {}\n", mark, task.title));
            }
        }
    }
    context.push_str(&format!("Package scripts:\n{}\n", package_scripts(root)));
    context
}

pub(super) fn command_output(root: &Path, program: &str, args: &[&str]) -> String {
    use std::process::Command;
    match Command::new(program).args(args).current_dir(root).output() {
        Ok(output) if output.status.success() => {
            let value = String::from_utf8_lossy(&output.stdout);
            if value.trim().is_empty() {
                "(none)".into()
            } else {
                truncate(&value).trim().into()
            }
        }
        _ => "(unavailable)".into(),
    }
}

pub(super) fn package_scripts(root: &Path) -> String {
    let Ok(raw) = std::fs::read_to_string(root.join("package.json")) else {
        return "(none)".into();
    };
    let Ok(value) = serde_json::from_str::<Value>(&raw) else {
        return "(invalid package.json)".into();
    };
    let Some(scripts) = value.get("scripts").and_then(Value::as_object) else {
        return "(none)".into();
    };
    scripts
        .iter()
        .map(|(name, command)| format!("{name}: {}", command.as_str().unwrap_or_default()))
        .collect::<Vec<_>>()
        .join("\n")
}

pub(super) fn list_directory_entries(
    path: &Path,
    limit: usize,
    config: &MintConfig,
) -> Result<Vec<AgentDirectoryEntry>, OrchestrationError> {
    let path = assert_path_capability(path, Capability::Read, config)
        .map_err(|e| OrchestrationError::Agent(e.to_string()))?;
    if !path.is_dir() {
        return Err(OrchestrationError::Agent(format!(
            "path is not a directory: {}",
            path.display()
        )));
    }

    let mut entries = Vec::new();
    let read_dir = std::fs::read_dir(&path).map_err(|e| {
        OrchestrationError::Agent(format!(
            "unable to read directory {}: {}",
            path.display(),
            e
        ))
    })?;
    for entry in read_dir.take(limit.max(1)) {
        let entry = entry.map_err(|e| {
            OrchestrationError::Agent(format!("unable to read directory entry: {e}"))
        })?;
        let entry_path = entry.path();
        let file_type = entry.file_type().map_err(|e| {
            OrchestrationError::Agent(format!(
                "unable to read file type for {}: {}",
                entry_path.display(),
                e
            ))
        })?;
        let size = if file_type.is_file() {
            entry.metadata().ok().map(|metadata| metadata.len())
        } else {
            None
        };
        entries.push(AgentDirectoryEntry {
            name: entry.file_name().to_string_lossy().into_owned(),
            path: entry_path,
            kind: if file_type.is_dir() {
                "directory"
            } else if file_type.is_file() {
                "file"
            } else if file_type.is_symlink() {
                "symlink"
            } else {
                "other"
            },
            size,
        });
    }
    entries.sort_by(|a, b| {
        a.kind
            .cmp(b.kind)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    Ok(entries)
}

pub(super) fn agent_read_path(
    root: &Path,
    value: &str,
    config: &MintConfig,
) -> Result<PathBuf, OrchestrationError> {
    let trimmed = value.trim();
    if trimmed.is_empty() || trimmed == "." {
        return workspace_path(root, ".");
    }
    if let Ok(path) = workspace_path(root, trimmed) {
        return Ok(path);
    }

    let requested = Path::new(trimmed);
    let mut candidates = Vec::new();
    if let Some(home) = dirs::home_dir() {
        if trimmed == "~" {
            candidates.push(home.clone());
        } else if let Some(rest) = trimmed.strip_prefix("~/") {
            candidates.push(home.join(rest));
        } else if requested.components().count() == 1 {
            candidates.push(home.join(trimmed));
        }
    }
    if requested.is_absolute() {
        candidates.push(requested.to_path_buf());
    }

    for candidate in candidates {
        let Ok(path) = candidate.canonicalize() else {
            continue;
        };
        if assert_path_capability(&path, Capability::Read, config).is_ok() {
            return Ok(path);
        }
    }

    Err(OrchestrationError::Agent(format!(
        "unable to resolve readable path: {trimmed}"
    )))
}

pub(super) fn workspace_path(root: &Path, value: &str) -> Result<PathBuf, OrchestrationError> {
    let path = root.join(if value.trim().is_empty() { "." } else { value });
    let path = path.canonicalize().map_err(|e| {
        OrchestrationError::Agent(format!(
            "unable to resolve workspace path {}: {}",
            path.display(),
            e
        ))
    })?;
    if !path.starts_with(root) {
        return Err(OrchestrationError::Agent(format!(
            "path is outside workspace: {}",
            path.display()
        )));
    }
    Ok(path)
}

pub(super) fn required<'a>(value: &'a str, name: &str) -> Result<&'a str, OrchestrationError> {
    if value.trim().is_empty() {
        return Err(OrchestrationError::Agent(format!("{} is required", name)));
    }
    Ok(value)
}

pub(super) fn truncate(value: &str) -> String {
    if value.len() <= MAX_OBSERVATION_BYTES {
        value.into()
    } else {
        // Head + Tail preservation: Preserve top ~3KB (command & invocation context)
        // and bottom ~12KB (stack traces, compiler errors, assertion failures)
        const HEAD_BYTES: usize = 3_000;
        let mut head_end = HEAD_BYTES.min(MAX_OBSERVATION_BYTES / 4);
        while !value.is_char_boundary(head_end) {
            head_end -= 1;
        }

        let tail_target = MAX_OBSERVATION_BYTES.saturating_sub(head_end);
        let mut tail_start = value.len().saturating_sub(tail_target);
        while !value.is_char_boundary(tail_start) {
            tail_start += 1;
        }

        let omitted = tail_start.saturating_sub(head_end);
        if omitted > 0 {
            format!(
                "{}\n\n... [{} bytes omitted from output to protect context window; tail error output preserved below] ...\n\n{}",
                &value[..head_end],
                omitted,
                &value[tail_start..]
            )
        } else {
            value.into()
        }
    }
}
