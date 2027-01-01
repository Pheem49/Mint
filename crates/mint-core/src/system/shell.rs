use std::{
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

use serde::Serialize;
use thiserror::Error;

use crate::{
    Capability, MintConfig, SafetyError, SafetyTier, ShellCommandMode, assert_path_capability,
    classify_shell_command, shell_mode_allowed,
};

/// Hard cap on how long a single (non-`background: true`) `run_shell` call may
/// block waiting for its command. Without this, a command that never exits —
/// or that backgrounds a long-running process without fully detaching it,
/// e.g. `check-it && launch-it &` instead of `check-it && (launch-it &)`,
/// which backgrounds the *whole* `&&` list and so waits on `launch-it` to
/// finish — leaves the underlying `Command` blocked reading stdout/stderr
/// pipes forever, freezing the calling thread with no way to recover. Hitting
/// this cap no longer kills the command: `run_with_timeout` hands it off to
/// `bg_shell` as a tracked job instead, so work already in flight (a build,
/// a download, ...) isn't thrown away just because the caller guessed wrong
/// about how long it would take. A command that's *known* up front to run
/// long should still use `run_shell(background: true)` (see `bg_shell.rs`)
/// so it never blocks in the first place.
pub(crate) const SHELL_COMMAND_TIMEOUT: Duration = Duration::from_secs(180);

/// Same shape as [`std::process::Output`] but owned/plain, so a timed-out
/// command (which has no real `ExitStatus` to report) can be represented
/// alongside a normally-completed one. `pub(crate)` so [`crate::docker_sandbox`]
/// can build/return one directly from a `docker exec` instead of inventing a
/// second parallel "command output" type.
pub(crate) struct CommandResult {
    pub(crate) status_code: Option<i32>,
    pub(crate) success: bool,
    pub(crate) job_id: Option<String>,
    pub(crate) cancelled: bool,
    pub(crate) stdout: Vec<u8>,
    pub(crate) stderr: Vec<u8>,
}

fn spawn_reader(
    mut pipe: impl Read + Send + 'static,
    buffer: std::sync::Arc<std::sync::Mutex<crate::bg_shell::CappedBuf>>,
) -> std::thread::JoinHandle<Vec<u8>> {
    std::thread::spawn(move || {
        crate::bg_shell::read_stream(&mut pipe, &buffer);
        buffer.lock().unwrap().data.as_bytes().to_vec()
    })
}

/// Runs `cmd` to completion like [`Command::output`], except a command still
/// running past `timeout` is handed off to [`crate::bg_shell`] as a tracked
/// background job (see `bg_shell::promote_timed_out`) instead of being
/// killed, under `command`/`cwd` for display in `/shells`. The returned
/// `CommandResult` has no exit status in that case; its `stderr` carries a
/// note pointing at the new job id so the caller (and the agent) can follow
/// up with `shell_output`/`kill_shell`. Only the wall-clock budget is
/// enforced here — cooperative cancellation (e.g. the user pressing Esc) is
/// the caller's concern. `pub(crate)` so [`crate::docker_sandbox`] can reuse
/// the same timeout/output-buffering behavior for `docker exec` instead of
/// duplicating it.
pub(crate) fn run_with_timeout(
    cmd: Command,
    timeout: Duration,
    command: &str,
    cwd: &Path,
) -> std::io::Result<CommandResult> {
    run_with_timeout_cancellable(cmd, timeout, command, cwd, None)
}

fn run_with_timeout_cancellable(
    mut cmd: Command,
    timeout: Duration,
    command: &str,
    cwd: &Path,
    cancellation: Option<&tokio_util::sync::CancellationToken>,
) -> std::io::Result<CommandResult> {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn()?;
    let stdout_pipe = child.stdout.take().expect("stdout was piped");
    let stderr_pipe = child.stderr.take().expect("stderr was piped");
    let (stdout_buffer, stderr_buffer) = crate::bg_shell::output_buffers();
    let stdout_handle = spawn_reader(stdout_pipe, stdout_buffer.clone());
    let stderr_handle = spawn_reader(stderr_pipe, stderr_buffer.clone());

    let deadline = Instant::now() + timeout;
    loop {
        if cancellation.is_some_and(|token| token.is_cancelled()) {
            #[cfg(unix)]
            unsafe {
                libc::kill(-(child.id() as i32), libc::SIGTERM);
            }
            // Allow the browser helper to drop its separate Chrome runtime.
            let grace = Instant::now() + Duration::from_millis(500);
            while Instant::now() < grace {
                if child.try_wait()?.is_some() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            #[cfg(unix)]
            unsafe {
                libc::kill(-(child.id() as i32), libc::SIGKILL);
            }
            #[cfg(windows)]
            {
                let _ = Command::new("taskkill")
                    .args(["/PID", &child.id().to_string(), "/T", "/F"])
                    .output();
            }
            let _ = child.kill();
            let _ = child.wait();
            let stdout = stdout_handle.join().unwrap_or_default();
            let stderr = stderr_handle.join().unwrap_or_default();
            return Ok(CommandResult {
                status_code: None,
                success: false,
                job_id: None,
                cancelled: true,
                stdout,
                stderr,
            });
        }
        if let Some(status) = child.try_wait()? {
            let stdout = stdout_handle.join().unwrap_or_default();
            let stderr = stderr_handle.join().unwrap_or_default();
            return Ok(CommandResult {
                status_code: status.code(),
                success: status.success(),
                job_id: None,
                cancelled: false,
                stdout,
                stderr,
            });
        }
        if Instant::now() >= deadline {
            let started = crate::bg_shell::promote_timed_out(
                command,
                cwd.to_path_buf(),
                child,
                stdout_handle,
                stderr_handle,
                stdout_buffer,
                stderr_buffer,
            );
            let stderr = format!(
                "[mint] Command exceeded {}s, so it was moved to run in the background instead \
                 of being killed (job_id: {}, pid: {}). Use shell_output(job_id: \"{}\") to check \
                 on it, or kill_shell to stop it.\n",
                timeout.as_secs(),
                started.id,
                started
                    .pid
                    .map_or_else(|| "unknown".to_string(), |p| p.to_string()),
                started.id,
            )
            .into_bytes();
            return Ok(CommandResult {
                status_code: None,
                success: false,
                job_id: Some(started.id),
                cancelled: false,
                stdout: Vec::new(),
                stderr,
            });
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ShellOutput {
    pub command: String,
    pub cwd: PathBuf,
    pub mode: String,
    pub status: Option<i32>,
    pub success: bool,
    pub job_id: Option<String>,
    pub cancelled: bool,
    pub sandboxed: bool,
    /// Set when a mutating/network command ran unconfined because sandboxing was
    /// unavailable (rather than intentionally disabled via `sandboxMode: "off"`),
    /// so callers can surface this instead of it happening silently.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sandbox_warning: Option<String>,
    pub stdout: String,
    pub stderr: String,
}

/// Whether OS-level sandboxing is actually usable for the configured
/// `sandbox_command`, independent of whether `sandbox_mode` calls for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum SandboxAvailability {
    Available,
    BinaryMissing,
    UnsupportedPlatform,
}

pub fn sandbox_availability(config: &MintConfig) -> SandboxAvailability {
    if cfg!(not(any(target_os = "linux", target_os = "macos"))) {
        return SandboxAvailability::UnsupportedPlatform;
    }
    let sandbox = config.sandbox_command.trim();
    if sandbox.is_empty() || !command_exists(sandbox) {
        return SandboxAvailability::BinaryMissing;
    }
    SandboxAvailability::Available
}

#[derive(Debug, Error)]
pub enum ShellError {
    #[error("shell command requires explicit approval: {0}")]
    ApprovalRequired(String),
    #[error("blocked unsafe shell command ({reason}): {command}")]
    Blocked { command: String, reason: String },
    #[error("shell command mode '{mode}' is not allowed by policy: {command}")]
    ModeDenied { command: String, mode: String },
    #[error("shell working directory must be a directory: {0}")]
    InvalidWorkingDirectory(PathBuf),
    #[error(transparent)]
    Safety(#[from] SafetyError),
    #[error("sandbox mode is enforced but sandbox command '{0}' is unavailable")]
    SandboxUnavailable(String),
    #[error("unable to execute shell command: {0}")]
    Execute(#[from] std::io::Error),
    #[error("no background job with id '{0}'")]
    JobNotFound(String),
    #[error("background job '{0}' is still running")]
    JobStillRunning(String),
}

pub fn run_shell_command(
    command: &str,
    cwd: &Path,
    approved: bool,
    config: &MintConfig,
    chat_id: Option<&str>,
) -> Result<ShellOutput, ShellError> {
    run_shell_command_cancellable(command, cwd, approved, config, chat_id, None)
}

pub fn run_shell_command_cancellable(
    command: &str,
    cwd: &Path,
    approved: bool,
    config: &MintConfig,
    chat_id: Option<&str>,
    cancellation: Option<&tokio_util::sync::CancellationToken>,
) -> Result<ShellOutput, ShellError> {
    if cancellation.is_some_and(|token| token.is_cancelled()) {
        return Err(ShellError::Execute(std::io::Error::new(
            std::io::ErrorKind::Interrupted,
            "Command cancelled before dispatch",
        )));
    }
    if crate::bg_shell::is_shutting_down() {
        return Err(ShellError::Execute(std::io::Error::other(
            "Mint backend is shutting down",
        )));
    }
    let classification = classify_shell_command(command);
    if classification.tier == SafetyTier::Blocked {
        return Err(ShellError::Blocked {
            command: command.into(),
            reason: classification.reason,
        });
    }
    if config.safety_enabled && !shell_mode_allowed(config, classification.mode) {
        return Err(ShellError::ModeDenied {
            command: command.into(),
            mode: classification.mode.as_str().into(),
        });
    }
    if !approved {
        return Err(ShellError::ApprovalRequired(command.into()));
    }

    let cwd = assert_path_capability(cwd, Capability::Write, config)?;
    if !cwd.is_dir() {
        return Err(ShellError::InvalidWorkingDirectory(cwd));
    }

    let prepared_cmd = prepare_shell_command(command);

    // A Docker session is per-subagent (see `docker_sandbox`), not
    // per-command, so this check comes first and — when a session exists for
    // `chat_id` — fully replaces the OS-sandbox dispatch below rather than
    // layering on top of it: a command can't usefully run inside both bwrap
    // and a container at once, and bwrap's `--ro-bind / /` doesn't even make
    // sense to attempt inside a filesystem that's already container-isolated.
    if let Some(id) = chat_id
        && let Some(output) =
            super::docker_sandbox::run_in_session(id, &prepared_cmd, &cwd, config)?
    {
        return Ok(shell_output(
            command,
            cwd,
            classification.mode.as_str(),
            true,
            output,
            None,
        ));
    }

    let sandbox_mode = config.sandbox_mode.trim().to_ascii_lowercase();
    let mut sandbox_warning = None;
    if config.safety_enabled && sandbox_mode != "off" {
        if let Some(output) = run_in_sandbox(&prepared_cmd, &cwd, config, cancellation)? {
            return Ok(shell_output(
                command,
                cwd,
                classification.mode.as_str(),
                true,
                output,
                None,
            ));
        }
        if sandbox_mode == "enforce" {
            return Err(ShellError::SandboxUnavailable(
                config.sandbox_command.clone(),
            ));
        }
        // Falling back to unconfined execution (`sandboxMode` is the default
        // "prefer" or some other non-"enforce" value). Only warn for
        // higher-risk commands — read-only commands carry little risk either
        // way, and warning on every `ls`/`cat` would be noise.
        if matches!(
            classification.mode,
            ShellCommandMode::Mutating | ShellCommandMode::Network
        ) {
            sandbox_warning = Some(match sandbox_availability(config) {
                SandboxAvailability::UnsupportedPlatform => {
                    "Sandboxing is not supported on this platform; this command ran unconfined."
                        .to_string()
                }
                SandboxAvailability::BinaryMissing => format!(
                    "Sandbox command '{}' was not found; this command ran unconfined. \
                     Install it, or set sandboxMode to \"enforce\" to block instead of \
                     falling back.",
                    config.sandbox_command.trim()
                ),
                SandboxAvailability::Available => {
                    "Sandbox was available but did not run; this command ran unconfined."
                        .to_string()
                }
            });
        }
    }

    let mut cmd = shell_command(&prepared_cmd);
    crate::browser::workflow::configure_shell(&mut cmd, config);
    cmd.current_dir(&cwd);
    let output =
        run_with_timeout_cancellable(cmd, SHELL_COMMAND_TIMEOUT, command, &cwd, cancellation)?;
    Ok(shell_output(
        command,
        cwd,
        classification.mode.as_str(),
        false,
        output,
        sandbox_warning,
    ))
}

fn prepare_shell_command(command: &str) -> String {
    let trimmed = command.trim();
    if trimmed.ends_with('&') && !trimmed.ends_with("&&") {
        #[cfg(not(target_os = "windows"))]
        {
            let inner = trimmed.trim_end_matches('&').trim();
            format!("nohup {inner} >/dev/null 2>&1 &")
        }
        #[cfg(target_os = "windows")]
        {
            command.to_string()
        }
    } else {
        command.to_string()
    }
}

/// Places holding credentials, hidden from commands nobody approved.
#[cfg(target_os = "linux")]
const HIDDEN_IN_HOME: &[&str] = &[
    ".ssh",
    ".aws",
    ".gnupg",
    ".azure",
    ".kube",
    ".docker",
    ".password-store",
    ".config/gh",
    ".config/gcloud",
    ".config/mint",
    ".mint",
    ".claude",
    ".claude.json",
    ".codex",
    ".gemini",
    ".netrc",
    ".npmrc",
    ".pypirc",
    ".git-credentials",
    ".config/google-chrome",
    ".config/chromium",
    ".mozilla",
    ".local/share/keyrings",
];

/// Workspace files that change what other tools run.
#[cfg(target_os = "linux")]
const FIXED_IN_WORKSPACE: &[&str] = &[
    ".git/hooks",
    ".git/config",
    ".claude",
    ".agents",
    ".mint",
    ".codex",
    ".vscode",
    ".husky",
    ".mcp.json",
    ".envrc",
];

/// `bwrap` for a command that runs without approval: everything is read-only
/// except the workspace, there is no network, and credentials and the sockets of
/// local services (Docker, the desktop session) are out of reach.
#[cfg(target_os = "linux")]
fn restricted_command(config: &MintConfig, root: &Path) -> Option<Command> {
    use std::os::unix::process::CommandExt;

    let home = dirs::home_dir()?.canonicalize().ok()?;
    if home.starts_with(root) {
        return None;
    }
    let mut hidden: Vec<PathBuf> = HIDDEN_IN_HOME.iter().map(|name| home.join(name)).collect();
    hidden.extend(config.blocked_paths.iter().cloned());
    let hidden: Vec<_> = hidden
        .iter()
        .filter_map(|path| path.canonicalize().ok())
        .collect();
    if hidden.iter().any(|path| root.starts_with(path)) {
        return None;
    }
    let mut process = Command::new(config.sandbox_command.trim());
    process.process_group(0).args([
        "--die-with-parent",
        "--new-session",
        "--unshare-net",
        "--unshare-pid",
        "--unshare-ipc",
        "--ro-bind",
        "/",
        "/",
        "--dev",
        "/dev",
        "--proc",
        "/proc",
        "--tmpfs",
        "/tmp",
        "--tmpfs",
        "/run",
    ]);
    process.arg("--bind").arg(root).arg(root);
    for path in FIXED_IN_WORKSPACE.iter().map(|name| root.join(name)) {
        if path.exists() {
            process.arg("--ro-bind").arg(&path).arg(&path);
        }
    }
    for path in hidden {
        if path.is_dir() {
            process.arg("--tmpfs").arg(path);
        } else {
            process.args(["--ro-bind", "/dev/null"]).arg(path);
        }
    }
    process.arg("--chdir").arg(root).env("TMPDIR", "/tmp");
    for (name, _) in std::env::vars_os() {
        let upper = name.to_string_lossy().to_uppercase();
        if ["KEY", "TOKEN", "SECRET", "PASSWORD", "CREDENTIAL"]
            .iter()
            .any(|word| upper.contains(word))
        {
            process.env_remove(name);
        }
    }
    Some(process)
}

/// Whether [`run_restricted`] really works here. Some systems ship `bwrap` but
/// forbid the namespaces it needs, so it is tried once per workspace.
pub(crate) fn restricted_sandbox_available(config: &MintConfig, root: &Path) -> bool {
    #[cfg(target_os = "linux")]
    {
        use std::collections::HashMap;
        use std::sync::{LazyLock, Mutex};
        static TRIED: LazyLock<Mutex<HashMap<PathBuf, bool>>> = LazyLock::new(Default::default);

        if !config.safety_enabled
            || config.sandbox_mode.trim().eq_ignore_ascii_case("off")
            || config.sandbox_backend.trim().eq_ignore_ascii_case("docker")
            || sandbox_availability(config) != SandboxAvailability::Available
        {
            return false;
        }
        let mut tried = TRIED.lock().unwrap_or_else(|e| e.into_inner());
        *tried.entry(root.to_path_buf()).or_insert_with(|| {
            restricted_command(config, root).is_some_and(|mut process| {
                process
                    .arg("true")
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status()
                    .is_ok_and(|status| status.success())
            })
        })
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (config, root);
        false
    }
}

/// Runs a command nobody approved. There is no unconfined fallback.
pub(crate) fn run_restricted(
    command: &str,
    root: &Path,
    config: &MintConfig,
    cancellation: &tokio_util::sync::CancellationToken,
) -> Result<ShellOutput, ShellError> {
    let unavailable = || ShellError::SandboxUnavailable(config.sandbox_command.clone());
    #[cfg(target_os = "linux")]
    {
        let classification = classify_shell_command(command);
        if classification.tier == SafetyTier::Blocked {
            return Err(ShellError::Blocked {
                command: command.into(),
                reason: classification.reason,
            });
        }
        if !shell_mode_allowed(config, classification.mode) {
            return Err(ShellError::ModeDenied {
                command: command.into(),
                mode: classification.mode.as_str().into(),
            });
        }
        let root = assert_path_capability(root, Capability::Write, config)?;
        let mut process = restricted_command(config, &root).ok_or_else(unavailable)?;
        process.args(["bash", "-lc", command]);
        let output = run_with_timeout_cancellable(
            process,
            SHELL_COMMAND_TIMEOUT,
            command,
            &root,
            Some(cancellation),
        )?;
        Ok(shell_output(
            command,
            root,
            classification.mode.as_str(),
            true,
            output,
            None,
        ))
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (command, root, cancellation);
        Err(unavailable())
    }
}

fn run_in_sandbox(
    command: &str,
    cwd: &Path,
    config: &MintConfig,
    cancellation: Option<&tokio_util::sync::CancellationToken>,
) -> Result<Option<CommandResult>, ShellError> {
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::process::CommandExt;

        let sandbox = config.sandbox_command.trim();
        if sandbox.is_empty() || !command_exists(sandbox) {
            return Ok(None);
        }
        let mut process = Command::new(sandbox);
        crate::browser::workflow::configure_shell(&mut process, config);
        // Own process group, same reasoning as `shell_command`'s: lets a
        // timed-out or interrupted run be killed as a whole tree via
        // `terminate_process_group` instead of just the `bwrap` wrapper.
        let roots = writable_roots(config, cwd);
        let has_tmp = roots
            .iter()
            .any(|r| r == Path::new("/tmp") || r == &std::env::temp_dir());

        process.process_group(0).args([
            "--die-with-parent",
            "--ro-bind",
            "/",
            "/",
            "--dev",
            "/dev",
            "--proc",
            "/proc",
        ]);
        if !has_tmp {
            process.args(["--tmpfs", "/tmp"]);
        }
        for root in roots {
            process.arg("--bind").arg(&root).arg(&root);
        }
        process
            .arg("--chdir")
            .arg(cwd)
            .args(["bash", "-lc", command]);
        let output = run_with_timeout_cancellable(
            process,
            SHELL_COMMAND_TIMEOUT,
            command,
            cwd,
            cancellation,
        )?;
        Ok(Some(output))
    }

    #[cfg(target_os = "macos")]
    {
        use std::os::unix::process::CommandExt;

        let sandbox = config.sandbox_command.trim();
        if sandbox.is_empty() || !command_exists(sandbox) {
            return Ok(None);
        }
        let mut process = Command::new(sandbox);
        crate::browser::workflow::configure_shell(&mut process, config);
        process
            .process_group(0)
            .arg("-p")
            .arg(mac_sandbox_profile(config, cwd))
            .args(["bash", "-lc", command])
            .current_dir(cwd);
        let output = run_with_timeout_cancellable(
            process,
            SHELL_COMMAND_TIMEOUT,
            command,
            cwd,
            cancellation,
        )?;
        return Ok(Some(output));
    }

    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = (command, cwd, config, cancellation);
        Ok(None)
    }
}

#[cfg(target_os = "macos")]
fn mac_sandbox_profile(config: &MintConfig, cwd: &Path) -> String {
    let mut read_roots = vec![
        cwd.to_path_buf(),
        PathBuf::from("/bin"),
        PathBuf::from("/sbin"),
        PathBuf::from("/usr"),
        PathBuf::from("/System"),
        PathBuf::from("/Library"),
    ];
    read_roots.extend(config.allowed_read_paths.iter().cloned());
    read_roots.extend(config.allowed_write_paths.iter().cloned());

    let mut write_roots = vec![cwd.to_path_buf(), std::env::temp_dir()];
    write_roots.extend(config.allowed_write_paths.iter().cloned());

    format!(
        "(version 1)\n\
         (deny default)\n\
         (allow process*)\n\
         (allow sysctl-read)\n\
         (allow signal (target self))\n\
         (allow file-read-metadata)\n\
         (allow file-read*\n{})\n\
         (allow file-write*\n{})",
        sandbox_subpaths(read_roots),
        sandbox_subpaths(write_roots),
    )
}

#[cfg(target_os = "macos")]
fn sandbox_subpaths(mut roots: Vec<PathBuf>) -> String {
    roots.sort();
    roots.dedup();
    roots
        .into_iter()
        .filter(|root| root.exists())
        .map(|root| {
            format!(
                "  (subpath \"{}\")",
                root.to_string_lossy()
                    .replace('\\', "\\\\")
                    .replace('"', "\\\"")
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Host paths that should be writable inside a sandbox: `config`'s configured
/// write paths that actually exist, plus `cwd` itself if it isn't already
/// covered by one of them. Used by bwrap's `--bind` args on Linux and by
/// [`crate::docker_sandbox`]'s bind-mount list (both platforms) — kept
/// `pub(crate)` (not `#[cfg(target_os = "linux")]`-gated) rather than
/// duplicated, since Docker needs the exact same policy on macOS/Windows
/// where bwrap itself doesn't exist.
pub(crate) fn writable_roots(config: &MintConfig, cwd: &Path) -> Vec<PathBuf> {
    let mut roots = config
        .allowed_write_paths
        .iter()
        .filter(|root| root.exists())
        .cloned()
        .collect::<Vec<_>>();
    let temp = std::env::temp_dir();
    if temp.exists() && !roots.iter().any(|r| r == &temp) {
        roots.push(temp.clone());
    }
    if let Ok(canonical_temp) = temp.canonicalize() {
        if !roots.iter().any(|r| r == &canonical_temp) {
            roots.push(canonical_temp);
        }
    }
    #[cfg(unix)]
    {
        let slash_tmp = PathBuf::from("/tmp");
        if slash_tmp.exists() && !roots.iter().any(|r| r == &slash_tmp) {
            roots.push(slash_tmp.clone());
        }
        if let Ok(canonical_slash_tmp) = slash_tmp.canonicalize() {
            if !roots.iter().any(|r| r == &canonical_slash_tmp) {
                roots.push(canonical_slash_tmp);
            }
        }
    }
    if !roots.iter().any(|root| cwd.starts_with(root)) {
        roots.push(cwd.to_path_buf());
    }
    roots.sort();
    roots.dedup();
    roots
}

fn command_exists(command: &str) -> bool {
    let Some(path_os) = std::env::var_os("PATH") else {
        return false;
    };
    let extensions: &[&str] = if cfg!(target_os = "windows") {
        &[".exe", ".cmd", ".bat", ".com", ""]
    } else {
        &[""]
    };
    for dir in std::env::split_paths(&path_os) {
        for ext in extensions {
            let candidate = dir.join(format!("{command}{ext}"));
            if candidate.is_file() {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    if let Ok(metadata) = candidate.metadata() {
                        if metadata.permissions().mode() & 0o111 != 0 {
                            return true;
                        }
                    }
                }
                #[cfg(not(unix))]
                {
                    return true;
                }
            }
        }
    }
    false
}

pub(crate) fn shell_command(command: &str) -> Command {
    #[cfg(target_os = "windows")]
    {
        let mut process = Command::new("powershell.exe");
        process.args([
            "-NoLogo",
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            command,
        ]);
        process
    }
    #[cfg(not(target_os = "windows"))]
    {
        use std::os::unix::process::CommandExt;

        let mut process = Command::new("bash");
        process.args(["-lc", command]);
        // Put the child in its own process group. Without this, a
        // `nohup ... &` command that launches a GUI app (see
        // `prepare_shell_command`) stays in the same process group as
        // mint-cli/cargo itself, since non-interactive bash doesn't do job
        // control and `nohup` only blocks SIGHUP, not group membership. A
        // stray SIGTTIN/SIGTTOU/SIGTSTP raised by the launched app then gets
        // delivered to the whole group and stops mint-cli along with it.
        process.process_group(0);
        process
    }
}

fn shell_output(
    command: &str,
    cwd: PathBuf,
    mode: &str,
    sandboxed: bool,
    output: CommandResult,
    sandbox_warning: Option<String>,
) -> ShellOutput {
    ShellOutput {
        command: command.into(),
        cwd,
        mode: mode.into(),
        status: output.status_code,
        success: output.success,
        job_id: output.job_id,
        cancelled: output.cancelled,
        sandboxed,
        sandbox_warning,
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    #[cfg(unix)]
    fn cancellation_stops_the_foreground_process_group_and_preserves_partial_output() {
        let token = tokio_util::sync::CancellationToken::new();
        let cancel = token.clone();
        let thread = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(400));
            cancel.cancel();
        });
        let mut config = local_config();
        config.allowed_write_paths.push(std::env::temp_dir());
        let started = std::time::Instant::now();
        let result = super::run_shell_command_cancellable(
            "printf started; sleep 5; printf should-not-run",
            &std::env::temp_dir(),
            true,
            &config,
            None,
            Some(&token),
        )
        .unwrap();
        thread.join().unwrap();
        assert!(result.cancelled);
        assert_eq!(result.status, None);
        assert!(result.stdout.contains("started"));
        assert!(!result.stdout.contains("should-not-run"));
        assert!(started.elapsed() < std::time::Duration::from_secs(2));
    }
    use super::*;

    fn local_config() -> MintConfig {
        MintConfig {
            safety_enabled: false,
            sandbox_mode: "off".into(),
            ..MintConfig::default()
        }
    }

    #[test]
    fn requires_explicit_approval() {
        let error = run_shell_command("printf mint", Path::new("."), false, &local_config(), None)
            .unwrap_err();
        assert!(matches!(error, ShellError::ApprovalRequired(_)));
    }

    #[test]
    fn blocks_destructive_commands_even_when_approved() {
        let error = run_shell_command(
            "git reset --hard HEAD",
            Path::new("."),
            true,
            &local_config(),
            None,
        )
        .unwrap_err();
        assert!(matches!(error, ShellError::Blocked { .. }));
    }

    #[test]
    fn runs_an_approved_local_command() {
        let output =
            run_shell_command("printf mint", Path::new("."), true, &local_config(), None).unwrap();
        assert!(output.success);
        assert!(!output.sandboxed);
        assert_eq!(output.stdout, "mint");
    }

    #[test]
    fn reports_non_zero_exit_status() {
        let output = run_shell_command(
            "printf failure >&2; exit 7",
            Path::new("."),
            true,
            &local_config(),
            None,
        )
        .unwrap();
        assert!(!output.success);
        assert_eq!(output.status, Some(7));
        assert_eq!(output.stderr, "failure");
    }

    #[test]
    fn test_command_exists() {
        assert!(command_exists("sh") || command_exists("bash") || command_exists("cmd"));
        assert!(!command_exists("non_existent_binary_xyz_12345"));
    }

    #[test]
    fn sandbox_availability_reports_binary_missing_for_bogus_command() {
        let config = MintConfig {
            sandbox_command: "non_existent_binary_xyz_12345".into(),
            ..MintConfig::default()
        };
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        assert_eq!(
            sandbox_availability(&config),
            SandboxAvailability::BinaryMissing
        );
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        assert_eq!(
            sandbox_availability(&config),
            SandboxAvailability::UnsupportedPlatform
        );
    }

    #[test]
    fn mutating_command_without_sandbox_binary_carries_a_warning() {
        let mut config = MintConfig {
            safety_enabled: true,
            sandbox_mode: "prefer".into(),
            sandbox_command: "non_existent_binary_xyz_12345".into(),
            ..MintConfig::default()
        };
        config
            .extra
            .insert("allowedShellModes".into(), serde_json::json!(["*"]));
        let out_path = std::env::temp_dir().join("mint-shell-warning-test.txt");
        let output = run_shell_command(
            &format!("printf mint > {}", out_path.display()),
            Path::new("."),
            true,
            &config,
            None,
        )
        .unwrap();
        assert!(!output.sandboxed);
        assert!(output.sandbox_warning.is_some());
        let _ = std::fs::remove_file(&out_path);
    }

    #[test]
    fn read_only_command_without_sandbox_binary_carries_no_warning() {
        let mut config = MintConfig {
            safety_enabled: true,
            sandbox_mode: "prefer".into(),
            sandbox_command: "non_existent_binary_xyz_12345".into(),
            ..MintConfig::default()
        };
        config
            .extra
            .insert("allowedShellModes".into(), serde_json::json!(["*"]));
        let output = run_shell_command("pwd", Path::new("."), true, &config, None).unwrap();
        assert!(output.sandbox_warning.is_none());
    }

    #[test]
    fn test_background_command_does_not_hang() {
        let start = std::time::Instant::now();
        let output =
            run_shell_command("sleep 5 &", Path::new("."), true, &local_config(), None).unwrap();
        assert!(output.success);
        assert!(start.elapsed() < std::time::Duration::from_secs(2));
    }

    /// A command that backgrounds a whole `A && B` list instead of just `B`
    /// (a common shell mistake — see `SHELL_COMMAND_TIMEOUT`'s doc comment)
    /// waits on `B` to exit inside the background subshell. If `B` never
    /// exits on its own, the whole call must still return promptly instead
    /// of hanging forever — by promoting `B` to a tracked background job
    /// rather than killing it, so it keeps running and isn't lost.
    #[test]
    fn run_with_timeout_promotes_a_command_that_outlives_its_deadline() {
        let cmd = shell_command("sleep 30");
        let start = Instant::now();
        let result = run_with_timeout(
            cmd,
            Duration::from_millis(300),
            "sleep 30 # run_with_timeout_promotes_a_command_that_outlives_its_deadline",
            Path::new("."),
        )
        .unwrap();
        assert!(
            start.elapsed() < Duration::from_secs(3),
            "took {:?} to return",
            start.elapsed()
        );
        assert!(!result.success);
        assert!(result.status_code.is_none());
        assert!(String::from_utf8_lossy(&result.stderr).contains("background"));

        let job = crate::bg_shell::list_jobs()
            .into_iter()
            .find(|j| {
                j.command
                    == "sleep 30 # run_with_timeout_promotes_a_command_that_outlives_its_deadline"
            })
            .expect("timed-out command should be tracked as a background job, not killed");
        assert!(matches!(job.status, crate::bg_shell::JobStatus::Running));
        let _ = crate::bg_shell::kill_job(&job.id);
    }

    #[test]
    fn writable_roots_always_includes_temp_directory() {
        let config = MintConfig {
            allowed_write_paths: vec![],
            ..MintConfig::default()
        };
        let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        let roots = writable_roots(&config, &cwd);
        let temp = std::env::temp_dir();
        assert!(
            roots
                .iter()
                .any(|r| r == &temp || (cfg!(unix) && r == Path::new("/tmp")))
        );
    }
}
