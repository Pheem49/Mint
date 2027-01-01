//! A `claude` turn ends with its `result` event, checked against a stand-in
//! script that behaves like the CLI with a background command left running.
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::time::{Duration, Instant};

use mint_core::orchestration::{ApprovalOutcome, orchestrate_agent_loop};
use mint_core::{ChatRequest, MintConfig, orchestrate_chat};

/// Answers, then stays up for a background command whose completion starts a
/// second turn. `$HOME/fail` makes the first turn an error instead.
const CLAUDE: &str = r#"#!/bin/sh
case "$*" in
*--input-format*) read -r _prompt ;;
*) cat > /dev/null ;;
esac
printf '%s' "$CLAUDE_CODE_DISABLE_BACKGROUND_TASKS" > "$HOME/background-disabled"
sleep 20 &
echo $! > "$HOME/background-pid"
if [ -e "$HOME/fail" ]; then
  echo '{"type":"result","subtype":"error","is_error":true,"result":"Not logged in"}'
else
  echo '{"type":"assistant","message":{"content":[{"type":"text","text":"full answer"}]}}'
  echo '{"type":"result","subtype":"success","result":"full answer"}'
fi
wait
echo '{"type":"assistant","message":{"content":[{"type":"text","text":"follow-up"}]}}'
echo '{"type":"result","subtype":"success","result":"follow-up"}'
"#;

fn is_running(pid: &str) -> bool {
    // A killed orphan can stay a zombie until init reaps it.
    let output = std::process::Command::new("ps")
        .args(["-o", "stat=", "-p", pid.trim()])
        .output()
        .unwrap();
    let stat = String::from_utf8_lossy(&output.stdout).trim().to_string();
    !stat.is_empty() && !stat.starts_with('Z')
}

// One test: it rewrites PATH, HOME and the Mint directory for the whole process.
#[tokio::test(flavor = "current_thread")]
async fn claude_turn_ends_at_its_result_despite_a_background_command() {
    let root = std::env::temp_dir().join(format!("mint-cli-bg-{}", uuid::Uuid::new_v4()));
    let (bin, work) = (root.join("bin"), root.join("work"));
    fs::create_dir_all(&bin).unwrap();
    fs::create_dir_all(&work).unwrap();
    let claude = bin.join("claude");
    fs::write(&claude, CLAUDE).unwrap();
    fs::set_permissions(&claude, fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
    // SAFETY: the only test in this binary, on a single-threaded runtime.
    unsafe {
        std::env::set_var("PATH", path);
        std::env::set_var("HOME", &root);
        std::env::set_var("MINT_CONFIG_DIR", root.join("mint"));
    }
    let config = MintConfig {
        ai_provider: "anthropic".into(),
        anthropic_auth_method: "cli".into(),
        ..MintConfig::default()
    };
    let background_stopped = || {
        let pid = fs::read_to_string(root.join("background-pid")).unwrap();
        !is_running(&pid)
    };

    // With approvals: stdin stays open for the control protocol.
    let started = Instant::now();
    let outcome = orchestrate_agent_loop(
        &config,
        "look around",
        &work,
        None,
        None,
        None,
        Some("agent-chat"),
        None,
        None,
        None,
        true,
        false,
        |_| Ok(ApprovalOutcome::Approved),
        |_| {},
        |_| {},
    )
    .await
    .unwrap();
    assert!(started.elapsed() < Duration::from_secs(15));
    let shown = format!("{outcome:?}");
    assert!(shown.contains("full answer"), "{shown}");
    assert!(!shown.contains("follow-up"), "{shown}");
    assert!(background_stopped());
    assert_eq!(
        fs::read_to_string(root.join("background-disabled")).unwrap(),
        "1"
    );

    // Without approvals, and with a failed turn: the reason still gets through.
    let request = |chat: &str| ChatRequest {
        message: "look around".into(),
        chat_id: Some(chat.into()),
        workspace_path: Some(work.display().to_string()),
        ..Default::default()
    };
    let started = Instant::now();
    let reply = orchestrate_chat(&config, &request("plain-chat")).await;
    assert!(started.elapsed() < Duration::from_secs(15));
    assert!(format!("{reply:?}").contains("full answer"), "{reply:?}");
    assert!(background_stopped());

    fs::write(root.join("fail"), "").unwrap();
    let started = Instant::now();
    let error = orchestrate_chat(&config, &request("failed-chat")).await;
    assert!(started.elapsed() < Duration::from_secs(15));
    assert!(error.is_err(), "{error:?}");
    assert!(format!("{error:?}").contains("Not logged in"), "{error:?}");
    assert!(background_stopped());

    let _ = fs::remove_dir_all(root);
}
