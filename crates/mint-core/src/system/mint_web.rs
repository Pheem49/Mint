//! Session-owned Mint Web background terminal.
use crate::MintConfig;
use std::{
    collections::HashMap,
    net::TcpListener,
    path::{Path, PathBuf},
    process::Command,
    sync::{LazyLock, Mutex},
};

static SERVERS: LazyLock<Mutex<HashMap<Option<String>, String>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

#[derive(Debug)]
struct WebLaunch {
    job_id: String,
    reused: bool,
}

fn launch(
    cwd: &Path,
    owner: Option<String>,
    config: &MintConfig,
    program: Command,
    ports: &[u16],
) -> Result<WebLaunch, String> {
    crate::assert_path_capability(cwd, crate::Capability::Write, config)
        .map_err(|e| e.to_string())?;
    let mut servers = SERVERS.lock().map_err(|e| e.to_string())?;
    if let Some(id) = servers.get(&owner)
        && let Ok(job) = crate::bg_shell::job_json(id, false)
    {
        if job["status"] == "running" {
            return Ok(WebLaunch {
                job_id: id.clone(),
                reused: true,
            });
        }
        if job["status"] == "stopping" {
            return Err("Mint Web is stopping; try again after it stops.".into());
        }
    }
    for port in ports {
        TcpListener::bind(("0.0.0.0", *port)).map_err(|_| {
            format!("Port {port} is already in use. Stop that server before starting /mint-web.")
        })?;
    }
    let context = crate::bg_shell::JobContext {
        workspace: cwd.to_path_buf(),
        owner: owner.clone(),
        ..Default::default()
    };
    let job = crate::bg_shell::with_context(context, || {
        crate::bg_shell::start_owned_background(cwd, config, "mint web", program)
    })
    .map_err(|e| e.to_string())?;
    servers.insert(owner, job.id.clone());
    Ok(WebLaunch {
        job_id: job.id,
        reused: false,
    })
}

fn executable() -> Result<PathBuf, String> {
    let name = if cfg!(windows) { "mint.exe" } else { "mint" };
    if let Ok(current) = std::env::current_exe() {
        if current.file_name().is_some_and(|n| n == name) {
            return Ok(current);
        }
        if let Some(parent) = current.parent() {
            let sibling = parent.join(name);
            if sibling.is_file() {
                return Ok(sibling);
            }
        }
    }
    if let Some(path) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path) {
            let candidate = dir.join(name);
            if candidate.is_file() {
                return Ok(candidate);
            }
        }
    }
    Err("Mint CLI executable was not found. Install mint or place it beside the Desktop executable.".into())
}

const MINT_WEB_BASE_URL: &str = "http://localhost:9000";

fn percent_encode_segment(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for b in input.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

fn open_browser_url(url: &str) {
    #[cfg(target_os = "macos")]
    {
        let _ = Command::new("open").arg(url).spawn();
    }
    #[cfg(target_os = "linux")]
    {
        let _ = Command::new("xdg-open").arg(url).spawn();
    }
    #[cfg(target_os = "windows")]
    {
        let _ = Command::new("cmd").args(["/C", "start", "", url]).spawn();
    }
}

/// Resolves the Mint Web target URL for the current chat session.
///
/// If `chat_id` corresponds to an existing session in `memory` that already
/// contains at least one interaction, returns `http://localhost:9000/#/chat/<id>`.
/// Otherwise (unsaved/empty session or no `chat_id`), returns `http://localhost:9000`.
pub fn resolve_target_url_in_store(
    memory: &crate::MemoryStore,
    cwd: &Path,
    chat_id: Option<&str>,
) -> String {
    let Some(raw) = chat_id.map(str::trim).filter(|s| !s.is_empty()) else {
        return MINT_WEB_BASE_URL.to_string();
    };
    let scoped = crate::scoped_chat_id(raw, Some(&cwd.to_string_lossy()));
    for candidate in [raw, scoped.as_str()] {
        if let Ok(items) = memory.recent_interactions_for_chat(candidate, 1) {
            if !items.is_empty() {
                return format!(
                    "{MINT_WEB_BASE_URL}/#/chat/{}",
                    percent_encode_segment(candidate)
                );
            }
        }
    }
    MINT_WEB_BASE_URL.to_string()
}

pub fn resolve_target_url(cwd: &Path, chat_id: Option<&str>) -> String {
    let Ok(memory) = crate::MemoryStore::open_default() else {
        return MINT_WEB_BASE_URL.to_string();
    };
    resolve_target_url_in_store(&memory, cwd, chat_id)
}

pub fn command(
    cwd: &Path,
    rest: &str,
    chat_id: Option<&str>,
    owner: Option<String>,
    config: &MintConfig,
) -> Result<String, String> {
    if !rest.trim().is_empty() {
        return Err("Usage: /mint-web".into());
    }
    let target_url = resolve_target_url(cwd, chat_id);
    let mut program = Command::new(executable()?);
    program.args(["web", "--open", "--url", &target_url]);
    let launch = launch(cwd, owner, config, program, &[9000, 3000])?;
    let id = launch.job_id;
    let browser_notice = if launch.reused {
        open_browser_url(&target_url);
        "Mint Web is already running — opening the URL above in your browser."
    } else {
        "Your browser will open automatically when ready."
    };
    Ok(format!(
        "Mint Web background terminal: `{id}`\n\nMint Web: **{target_url}**\n{browser_notice}\n\nIt stops when this Mint backend closes. Use `/shells show {id}` for startup logs or `/shells stop {id}` to stop it."
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    #[test]
    fn occupied_port_does_not_start_a_background_terminal() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let config = MintConfig {
            safety_enabled: false,
            ..Default::default()
        };
        let owner = Some(format!("occupied-port-{}", uuid::Uuid::new_v4()));
        let mut program = Command::new("bash");
        program.args(["-c", "sleep 30"]);
        let error = launch(Path::new("."), owner.clone(), &config, program, &[port]).unwrap_err();
        assert!(error.contains(&format!("Port {port} is already in use")));
        assert!(crate::bg_shell::list_json(&owner, None).is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn launch_reuses_live_job_and_can_restart_after_stop() {
        let root = Path::new(".");
        let config = MintConfig {
            safety_enabled: false,
            ..Default::default()
        };
        let program = || {
            let mut p = Command::new("bash");
            p.args(["-c", "echo ready; cat"]);
            p
        };
        let first = launch(
            root,
            Some("web-launch-test".into()),
            &config,
            program(),
            &[],
        )
        .unwrap();
        let second = launch(
            root,
            Some("web-launch-test".into()),
            &config,
            program(),
            &[],
        )
        .unwrap();
        assert!(!first.reused);
        assert!(second.reused);
        assert_eq!(first.job_id, second.job_id);
        assert!(crate::bg_shell::accessible(
            &first.job_id,
            &Some("web-launch-test".into())
        ));
        crate::bg_shell::kill_job(&first.job_id).unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while crate::bg_shell::job_json(&first.job_id, false).unwrap()["status"] == "stopping" {
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let next = launch(
            root,
            Some("web-launch-test".into()),
            &config,
            program(),
            &[],
        )
        .unwrap();
        assert!(!next.reused);
        assert_ne!(first.job_id, next.job_id);
        crate::bg_shell::kill_job(&next.job_id).unwrap();
    }

    #[test]
    fn resolve_target_url_opens_session_when_it_has_messages_and_root_otherwise() {
        let dir = std::env::temp_dir().join(format!("mint_web_url_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("memory.db");
        let memory = crate::MemoryStore::open(&db);

        // No chat_id -> root
        assert_eq!(
            resolve_target_url_in_store(&memory, &dir, None),
            "http://localhost:9000"
        );
        // Unsaved/empty session -> root
        assert_eq!(
            resolve_target_url_in_store(&memory, &dir, Some("chat-empty")),
            "http://localhost:9000"
        );

        // Session with at least one message -> deep link into that session
        memory
            .add_interaction_for_chat(
                "chat-active-1",
                "hello",
                "hi there",
                "gemini",
                "gemini-2.5-flash",
            )
            .unwrap();
        assert_eq!(
            resolve_target_url_in_store(&memory, &dir, Some("chat-active-1")),
            "http://localhost:9000/#/chat/chat-active-1"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
