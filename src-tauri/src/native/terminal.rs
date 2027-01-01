use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use mint_core::user_terminals::{UserTerminal, UserTerminals};
use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};
use serde::Serialize;
use std::collections::HashMap;
use std::io::Write;
use std::num::NonZeroU16;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Emitter};

const START_ROWS: u16 = 28;
const START_COLS: u16 = 100;
/// Rows kept above the visible ones for a chat that reads the terminal.
const SCROLLBACK: usize = 1000;

#[derive(Default)]
pub(crate) struct TerminalSessions {
    sessions: Arc<Mutex<HashMap<String, Arc<TerminalSession>>>>,
}

pub(crate) struct TerminalSession {
    writer: Mutex<Box<dyn Write + Send>>,
    pty: Mutex<Box<dyn MasterPty + Send>>,
    child: Mutex<Box<dyn Child + Send + Sync>>,
    /// Short name a model can use, such as `terminal-2`.
    label: String,
    title: String,
    cwd: String,
    shell_pid: Option<u32>,
    screen: Mutex<vt100::Parser>,
    /// Order of last use: higher is more recent.
    used: AtomicU64,
}

static USES: AtomicU64 = AtomicU64::new(1);
static LABELS: AtomicU64 = AtomicU64::new(1);

impl TerminalSession {
    fn touch(&self) {
        self.used
            .store(USES.fetch_add(1, Ordering::Relaxed), Ordering::Relaxed);
    }

    /// The process group in the foreground: the shell's own at the prompt.
    /// `None` where the system cannot tell.
    #[cfg(unix)]
    fn foreground(&self) -> Option<u32> {
        let leader = self.pty.lock().ok()?.process_group_leader()?;
        u32::try_from(leader).ok()
    }

    #[cfg(not(unix))]
    fn foreground(&self) -> Option<u32> {
        None
    }

    fn idle(&self) -> Option<bool> {
        Some(self.foreground()? == self.shell_pid?)
    }

    fn running(&self) -> Option<String> {
        let group = self.foreground()?;
        (Some(group) != self.shell_pid)
            .then(|| command_line(group).unwrap_or_else(|| "a command".into()))
    }
}

#[cfg(target_os = "linux")]
fn command_line(pid: u32) -> Option<String> {
    let raw = std::fs::read(format!("/proc/{pid}/cmdline")).ok()?;
    let text = String::from_utf8_lossy(&raw).replace('\0', " ");
    Some(text.trim().to_owned()).filter(|text| !text.is_empty())
}

#[cfg(not(target_os = "linux"))]
fn command_line(pid: u32) -> Option<String> {
    let output = std::process::Command::new("ps")
        .args(["-o", "args=", "-p", &pid.to_string()])
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    Some(text).filter(|text| !text.is_empty())
}

fn new_screen() -> vt100::Parser {
    vt100::Parser::new(size(START_ROWS), size(START_COLS), SCROLLBACK)
}

fn size(value: u16) -> NonZeroU16 {
    NonZeroU16::new(value).unwrap_or(NonZeroU16::MIN)
}

/// The last `lines` lines including scrollback, with wrapped rows joined.
fn screen_text(parser: &mut vt100::Parser, lines: usize) -> String {
    let screen = parser.screen_mut();
    let (rows, cols) = screen.size();
    let page = usize::from(rows.get());
    let total = screen.scrollback_len() + page;
    let mut out: Vec<String> = vec![String::new()];
    let mut row = 0;
    while row < total {
        screen.set_scrollback(total - page - row.min(total - page));
        // The last page starts early when the rows do not divide evenly.
        let skip = row - row.min(total - page);
        let texts: Vec<String> = screen.rows(0, cols.get()).skip(skip).collect();
        for (index, text) in texts.iter().enumerate() {
            if let Some(line) = out.last_mut() {
                line.push_str(text);
            }
            if !screen.row_wrapped((skip + index) as u16) {
                out.push(String::new());
            }
        }
        row += texts.len().max(1);
    }
    screen.set_scrollback(0);
    while out.last().is_some_and(|line| line.trim().is_empty()) {
        out.pop();
    }
    let start = out.len().saturating_sub(lines);
    out[start..]
        .iter()
        .map(|line| line.trim_end())
        .collect::<Vec<_>>()
        .join("\n")
}

/// Lends the open terminals to a chat turn started in this app.
struct OpenTerminals(Arc<Mutex<HashMap<String, Arc<TerminalSession>>>>);

impl TerminalSessions {
    pub(crate) fn for_chat(&self) -> Arc<dyn UserTerminals> {
        Arc::new(OpenTerminals(self.sessions.clone()))
    }
}

impl OpenTerminals {
    fn sessions(&self) -> Vec<Arc<TerminalSession>> {
        let mut sessions: Vec<_> = self
            .0
            .lock()
            .map(|sessions| sessions.values().cloned().collect())
            .unwrap_or_default();
        sessions.sort_by_key(|session| std::cmp::Reverse(session.used.load(Ordering::Relaxed)));
        sessions
    }
}

impl UserTerminals for OpenTerminals {
    fn list(&self) -> Vec<UserTerminal> {
        self.sessions()
            .iter()
            .map(|session| UserTerminal {
                id: session.label.clone(),
                title: session.title.clone(),
                cwd: session.cwd.clone(),
                running: session.running(),
            })
            .collect()
    }

    fn read(&self, id: &str, lines: usize) -> Option<String> {
        let sessions = self.sessions();
        let session = sessions.iter().find(|session| session.label == id)?;
        let mut screen = session.screen.lock().ok()?;
        Some(screen_text(&mut screen, lines))
    }
}

impl Drop for TerminalSessions {
    fn drop(&mut self) {
        if let Ok(sessions) = self.sessions.lock() {
            for session in sessions.values() {
                if let Ok(mut child) = session.child.lock() {
                    let _ = child.kill();
                }
            }
        }
    }
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TerminalOutput {
    session_id: String,
    data: String,
}

fn terminal_shell() -> String {
    #[cfg(windows)]
    {
        std::env::var("COMSPEC").unwrap_or_else(|_| "powershell.exe".into())
    }
    #[cfg(not(windows))]
    {
        std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".into())
    }
}

#[tauri::command]
pub(crate) fn start_interactive_terminal(
    app: AppHandle,
    state: tauri::State<'_, TerminalSessions>,
    cwd: Option<String>,
    title: Option<String>,
) -> Result<String, String> {
    let pair = native_pty_system()
        .openpty(PtySize {
            rows: START_ROWS,
            cols: START_COLS,
            pixel_width: 0,
            pixel_height: 0,
        })
        .map_err(|error| format!("Could not create terminal: {error}"))?;
    let mut command = CommandBuilder::new(terminal_shell());
    command.env("TERM", "xterm-256color");
    let cwd = cwd.filter(|path| std::path::Path::new(path).is_dir());
    if let Some(path) = &cwd {
        command.cwd(path);
    }
    let child = pair
        .slave
        .spawn_command(command)
        .map_err(|error| format!("Could not start shell: {error}"))?;
    drop(pair.slave);

    let reader = pair
        .master
        .try_clone_reader()
        .map_err(|error| format!("Could not read terminal output: {error}"))?;
    let writer = pair
        .master
        .take_writer()
        .map_err(|error| format!("Could not write to terminal: {error}"))?;
    let session_id = uuid::Uuid::new_v4().to_string();
    let session = Arc::new(TerminalSession {
        writer: Mutex::new(writer),
        pty: Mutex::new(pair.master),
        shell_pid: child.process_id(),
        child: Mutex::new(child),
        label: format!("terminal-{}", LABELS.fetch_add(1, Ordering::Relaxed)),
        title: title.unwrap_or_else(|| "Terminal".into()),
        cwd: cwd.unwrap_or_else(|| "~".into()),
        screen: Mutex::new(new_screen()),
        used: AtomicU64::new(0),
    });
    session.touch();
    state
        .sessions
        .lock()
        .map_err(|_| "Terminal state is unavailable".to_string())?
        .insert(session_id.clone(), session.clone());

    let output_app = app.clone();
    let output_id = session_id.clone();
    let sessions = state.sessions.clone();
    std::thread::spawn(move || {
        let mut reader = reader;
        let mut buffer = [0_u8; 8192];
        loop {
            match reader.read(&mut buffer) {
                Ok(0) | Err(_) => break,
                Ok(length) => {
                    if let Ok(mut screen) = session.screen.lock() {
                        screen.process(&buffer[..length]);
                    }
                    let _ = output_app.emit(
                        "terminal-output",
                        TerminalOutput {
                            session_id: output_id.clone(),
                            data: BASE64.encode(&buffer[..length]),
                        },
                    );
                }
            }
        }
        let exit_code = session
            .child
            .lock()
            .ok()
            .and_then(|mut child| child.wait().ok())
            .map(|status| status.exit_code());
        if let Ok(mut sessions) = sessions.lock() {
            sessions.remove(&output_id);
        }
        let _ = output_app.emit(
            "terminal-exit",
            serde_json::json!({
                "sessionId": output_id,
                "exitCode": exit_code,
            }),
        );
    });

    Ok(session_id)
}

#[tauri::command]
pub(crate) fn write_interactive_terminal(
    state: tauri::State<'_, TerminalSessions>,
    session_id: String,
    data: String,
) -> Result<(), String> {
    let sessions = state
        .sessions
        .lock()
        .map_err(|_| "Terminal state is unavailable".to_string())?;
    let session = sessions
        .get(&session_id)
        .ok_or("Terminal session was not found")?;
    session.touch();
    session
        .writer
        .lock()
        .map_err(|_| "Terminal input is unavailable".to_string())?
        .write_all(data.as_bytes())
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub(crate) fn resize_interactive_terminal(
    state: tauri::State<'_, TerminalSessions>,
    session_id: String,
    cols: u16,
    rows: u16,
) -> Result<(), String> {
    let sessions = state
        .sessions
        .lock()
        .map_err(|_| "Terminal state is unavailable".to_string())?;
    let session = sessions
        .get(&session_id)
        .ok_or("Terminal session was not found")?;
    if let Ok(mut screen) = session.screen.lock() {
        screen.set_size(size(rows), size(cols));
    }
    session
        .pty
        .lock()
        .map_err(|_| "Terminal is unavailable".to_string())?
        .resize(PtySize {
            rows: rows.max(1),
            cols: cols.max(1),
            pixel_width: 0,
            pixel_height: 0,
        })
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub(crate) fn stop_interactive_terminal(
    state: tauri::State<'_, TerminalSessions>,
    session_id: String,
) -> Result<(), String> {
    let session = state
        .sessions
        .lock()
        .map_err(|_| "Terminal state is unavailable".to_string())?
        .remove(&session_id)
        .ok_or("Terminal session was not found")?;
    session
        .child
        .lock()
        .map_err(|_| "Terminal process is unavailable".to_string())?
        .kill()
        .map_err(|error| error.to_string())
}

/// Whether the shell waits at its prompt; `None` where the system cannot tell.
#[tauri::command]
pub(crate) fn interactive_terminal_idle(
    state: tauri::State<'_, TerminalSessions>,
    session_id: String,
) -> Result<Option<bool>, String> {
    let session = state
        .sessions
        .lock()
        .map_err(|_| "Terminal state is unavailable".to_string())?
        .get(&session_id)
        .cloned()
        .ok_or("Terminal session was not found")?;
    Ok(session.idle())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_the_screen_shows_across_scrollback() {
        let mut parser = new_screen();
        for line in 0..75 {
            parser.process(format!("line {line}\r\n").as_bytes());
        }
        parser.process(b"Building 10%\rBuilding \x1b[32m99%\x1b[0m\r\n");
        parser.process(format!("{}\r\n$ ", "x".repeat(150)).as_bytes());
        let text = screen_text(&mut parser, 500);
        let lines: Vec<_> = text.lines().collect();
        assert_eq!(lines.len(), 78, "{text}");
        assert_eq!(lines[0], "line 0");
        assert_eq!(lines[74], "line 74");
        assert_eq!(lines[75], "Building 99%");
        assert_eq!(lines[76].len(), 150);
        assert_eq!(screen_text(&mut parser, 2).lines().count(), 2);
        assert_eq!(screen_text(&mut new_screen(), 10), "");
    }
}
