//! Stops a one-shot provider CLI, and what it started, when its turn is dropped.
//!
//! The subprocess is read on a blocking thread, which cancelling the async turn
//! does not interrupt. Without this the CLI keeps working after Esc / Stop.

use std::process::Command;
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct State {
    pid: Option<u32>,
    abandoned: bool,
}

/// Shared with the reader thread, which reports the process it spawned.
#[derive(Clone, Default)]
pub(super) struct CliProcessSlot(Arc<Mutex<State>>);

impl CliProcessSlot {
    /// Call right after spawning. Kills at once if the turn is already gone.
    pub(super) fn set(&self, pid: u32) {
        let mut state = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if state.abandoned {
            kill_tree(pid);
        } else {
            state.pid = Some(pid);
        }
    }

    /// Stops the process while the turn itself carries on.
    pub(super) fn kill(&self) {
        let mut state = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(pid) = state.pid.take() {
            kill_tree(pid);
        }
    }

    /// Stops `command`, which the CLI is running, and leaves the CLI itself up.
    pub(super) fn kill_command(&self, command: &str) -> Result<(), String> {
        let state = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let found = state
            .pid
            .map(|pid| commands_below(pid, command))
            .unwrap_or_default();
        if found.is_empty() {
            return Err(
                "This command can't be stopped on its own. Stop the reply to end it.".into(),
            );
        }
        for pid in found {
            kill_tree(pid);
        }
        Ok(())
    }

    /// Call once the process has exited, so its id is never signalled again.
    pub(super) fn clear(&self) {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).pid = None;
    }
}

/// Held by the async turn: dropping it kills whatever the slot still names.
#[derive(Default)]
pub(super) struct CliProcessGuard(pub(super) CliProcessSlot);

impl Drop for CliProcessGuard {
    fn drop(&mut self) {
        let slot = &self.0;
        slot.0.lock().unwrap_or_else(|e| e.into_inner()).abandoned = true;
        slot.kill();
    }
}

/// Kills `pid` and its descendants one by one. The CLI deliberately stays in
/// Mint's process group, so closing the terminal or Ctrl+C still reaches it and
/// tool commands can still prompt on the terminal.
fn kill_tree(pid: u32) {
    #[cfg(unix)]
    {
        // Snapshot while the CLI is still the parent of its commands.
        let descendants = descendants_of(pid);
        for id in std::iter::once(pid).chain(descendants) {
            unsafe {
                libc::kill(id as i32, libc::SIGKILL);
            }
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        let _ = Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            // CREATE_NO_WINDOW: no console flash from the desktop app.
            .creation_flags(0x0800_0000)
            .output();
    }
}

/// Processes below `pid` whose command line carries `command`.
///
/// CLIs wrap and quote what they run (`bash -c "eval '…'"`), and `ps` escapes
/// some characters, so the longest plain run of `command` is compared by its
/// letters and digits only.
#[cfg(unix)]
fn commands_below(pid: u32, command: &str) -> Vec<u32> {
    let letters = |text: &str| {
        text.chars()
            .filter(char::is_ascii_alphanumeric)
            .collect::<String>()
    };
    let needle = command
        .split(|c: char| c == '\n' || !c.is_ascii())
        .map(letters)
        .max_by_key(String::len)
        .unwrap_or_default();
    if needle.is_empty() {
        return Vec::new();
    }
    descendants_of(pid)
        .into_iter()
        .filter(|id| {
            Command::new("ps")
                .args(["-ww", "-o", "args=", "-p", &id.to_string()])
                .output()
                .is_ok_and(|out| letters(&String::from_utf8_lossy(&out.stdout)).contains(&needle))
        })
        .collect()
}

#[cfg(not(unix))]
fn commands_below(_pid: u32, _command: &str) -> Vec<u32> {
    Vec::new()
}

/// Every process below `pid`, from one `ps` snapshot (Linux and macOS).
#[cfg(unix)]
fn descendants_of(pid: u32) -> Vec<u32> {
    let Ok(output) = Command::new("ps").args(["-A", "-o", "pid=,ppid="]).output() else {
        return Vec::new();
    };
    let pairs: Vec<(u32, u32)> = String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| {
            let mut ids = line.split_whitespace().map(str::parse);
            Some((ids.next()?.ok()?, ids.next()?.ok()?))
        })
        .collect();
    let mut found = vec![pid];
    let mut next = 0;
    while next < found.len() {
        let parent = found[next];
        found.extend(pairs.iter().filter(|(_, p)| *p == parent).map(|(c, _)| *c));
        next += 1;
    }
    found.split_off(1)
}
