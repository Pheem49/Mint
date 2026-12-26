use base64::{Engine as _, engine::general_purpose::STANDARD};
use std::fs;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use tauri::{AppHandle, Manager};

pub fn capture_screen() -> Result<String, String> {
    capture_screen_bytes().map(|bytes| format!("data:image/png;base64,{}", STANDARD.encode(bytes)))
}

pub fn clipboard_image() -> Result<String, String> {
    let output = Command::new("wl-paste").args(["-t", "image/png"]).output();

    if let Ok(out) = output
        && out.status.success()
        && !out.stdout.is_empty()
    {
        return Ok(format!(
            "data:image/png;base64,{}",
            STANDARD.encode(&out.stdout)
        ));
    }

    let output = Command::new("xclip")
        .args(["-selection", "clipboard", "-t", "image/png", "-o"])
        .output();

    if let Ok(out) = output
        && out.status.success()
        && !out.stdout.is_empty()
    {
        return Ok(format!(
            "data:image/png;base64,{}",
            STANDARD.encode(&out.stdout)
        ));
    }

    Err("No image found in clipboard".into())
}

fn capture_screen_bytes() -> Result<Vec<u8>, String> {
    let path = std::env::temp_dir().join(format!("mint-screen-{}.png", std::process::id()));
    let commands = [
        ("grim", vec![path_string(&path)]),
        ("gnome-screenshot", vec!["-f".into(), path_string(&path)]),
        (
            "spectacle",
            vec!["-b".into(), "-n".into(), "-o".into(), path_string(&path)],
        ),
        ("scrot", vec![path_string(&path)]),
        (
            "import",
            vec!["-window".into(), "root".into(), path_string(&path)],
        ),
    ];
    let mut attempted = Vec::new();
    for (program, args) in commands {
        // A failed capture must never reuse a screenshot left by an earlier attempt.
        let _ = fs::remove_file(&path);
        attempted.push(program);
        let result = Command::new(program)
            .args(&args)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        if result.is_ok_and(|status| status.success()) && path.exists() {
            let bytes = fs::read(&path).map_err(|error| error.to_string())?;
            let _ = fs::remove_file(&path);
            return Ok(bytes);
        }
    }
    Err(format!(
        "screen capture requires one of these commands: {}",
        attempted.join(", ")
    ))
}

fn path_string(path: &PathBuf) -> String {
    path.to_string_lossy().into_owned()
}

#[tauri::command]
pub(crate) async fn capture_chat_screen(app: AppHandle) -> Result<String, String> {
    let window = app
        .get_webview_window("main")
        .ok_or_else(|| "main window is unavailable".to_string())?;
    window.hide().map_err(|error| error.to_string())?;
    tokio::time::sleep(std::time::Duration::from_millis(180)).await;
    let captured = tokio::task::spawn_blocking(capture_screen).await;
    window.show().map_err(|error| error.to_string())?;
    window.set_focus().map_err(|error| error.to_string())?;
    captured.map_err(|error| error.to_string())?
}

#[tauri::command]
pub(crate) fn read_clipboard_image() -> Result<String, String> {
    clipboard_image()
}
