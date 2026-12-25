//! Shared bounded-timeout subprocess runner for non-interactive CLI probes.
//!
//! Provides a single RAII child-process kill-and-reap primitive shared by
//! `codex_app_server.rs`, `slash/models.rs`, and `system/provider_usage.rs`
//! so every CLI metadata/quota probe (`agy`, `codex`, `claude`) enforces the
//! same hard timeout and never leaks zombie child processes.

use std::io::Read as _;
use std::process::{Child, Command, Output, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Shared timeout for non-interactive CLI metadata/quota probes (`agy`, `codex`, `claude`).
pub(crate) const CLI_PROBE_TIMEOUT: Duration = Duration::from_secs(6);

/// Shared handle to a spawned blocking child process so an async timeout can
/// kill it immediately while an RAII guard guarantees kill+wait cleanup on drop.
pub(crate) struct ManagedChild(Arc<Mutex<Option<Child>>>);

impl ManagedChild {
    /// Registers `child` under RAII kill+reap protection until `take()` consumes it.
    pub(crate) fn register(&self, child: Child) {
        if let Ok(mut guard) = self.0.lock() {
            *guard = Some(child);
        }
    }

    /// Takes ownership of the child process (e.g., to `wait()` normally after
    /// reading stdout/stderr to EOF). Returns `None` if already terminated.
    pub(crate) fn take(&self) -> Option<Child> {
        self.0.lock().ok().and_then(|mut guard| guard.take())
    }
}

struct ChildKillGuard(Arc<Mutex<Option<Child>>>);

impl Drop for ChildKillGuard {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.0.lock()
            && let Some(mut child) = guard.take()
        {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// Runs a blocking closure that spawns and interacts with a `Child` under a
/// hard async timeout. If the timeout expires, the registered child is killed
/// immediately so blocking I/O unblocks and the RAII guard reaps it cleanly.
pub(crate) async fn run_child_with_timeout<T, E, F, MJ, MT>(
    timeout: Duration,
    work: F,
    map_join_err: MJ,
    on_timeout: MT,
) -> Result<T, E>
where
    T: Send + 'static,
    E: Send + 'static,
    F: FnOnce(&ManagedChild) -> Result<T, E> + Send + 'static,
    MJ: FnOnce(tokio::task::JoinError) -> E,
    MT: FnOnce() -> E,
{
    let child_handle: Arc<Mutex<Option<Child>>> = Arc::new(Mutex::new(None));
    let worker_handle = child_handle.clone();

    let task = tokio::task::spawn_blocking(move || {
        let managed = ManagedChild(worker_handle.clone());
        let _kill_guard = ChildKillGuard(worker_handle);
        work(&managed)
    });

    match tokio::time::timeout(timeout, task).await {
        Ok(Ok(res)) => res,
        Ok(Err(join_err)) => Err(map_join_err(join_err)),
        Err(_) => {
            if let Ok(mut guard) = child_handle.lock()
                && let Some(child) = guard.as_mut()
            {
                let _ = child.kill();
            }
            Err(on_timeout())
        }
    }
}

/// Runs a non-interactive CLI probe (`stdin` closed via `Stdio::null()`),
/// collecting `stdout` and `stderr` concurrently under a hard timeout and
/// killing/reaping the child process if the timeout expires.
pub(crate) async fn run_cli_output_with_timeout(
    binary: &str,
    args: &[&str],
    timeout: Duration,
) -> Result<Output, String> {
    let binary_owned = binary.to_string();
    let args_owned: Vec<String> = args.iter().map(|s| (*s).to_string()).collect();

    run_child_with_timeout(
        timeout,
        move |managed| {
            let mut child = Command::new(&binary_owned)
                .args(&args_owned)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .map_err(|e| e.to_string())?;

            let mut stdout = child
                .stdout
                .take()
                .ok_or_else(|| format!("CLI `{binary_owned}` did not expose stdout"))?;
            let mut stderr = child
                .stderr
                .take()
                .ok_or_else(|| format!("CLI `{binary_owned}` did not expose stderr"))?;

            managed.register(child);

            let stderr_thread = std::thread::spawn(move || {
                let mut buf = Vec::new();
                let _ = stderr.read_to_end(&mut buf);
                buf
            });

            let mut stdout_buf = Vec::new();
            let _ = stdout.read_to_end(&mut stdout_buf);
            let stderr_buf = stderr_thread.join().unwrap_or_default();

            let Some(mut child) = managed.take() else {
                return Err(format!("CLI `{binary_owned}` was terminated"));
            };
            let status = child.wait().map_err(|e| e.to_string())?;
            Ok(Output {
                status,
                stdout: stdout_buf,
                stderr: stderr_buf,
            })
        },
        |join_err| join_err.to_string(),
        || format!("timed out after {}s", timeout.as_secs()),
    )
    .await
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[tokio::test]
    async fn run_cli_output_with_timeout_returns_output_and_kills_hanging_process() {
        let ok = run_cli_output_with_timeout("sh", &["-c", "printf hello"], Duration::from_secs(2))
            .await
            .expect("quick command should succeed");
        assert!(ok.status.success());
        assert_eq!(String::from_utf8_lossy(&ok.stdout), "hello");

        let started = std::time::Instant::now();
        let err = run_cli_output_with_timeout("sleep", &["10"], Duration::from_millis(150))
            .await
            .expect_err("hanging command should time out");
        assert!(err.contains("timed out"), "unexpected error: {err}");
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "timeout should kill the hanging child promptly"
        );
    }
}
