//! What a resumed CLI session is told, against stand-in `claude` and `agy` scripts.
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;

use mint_core::{ChatRequest, MemoryStore, MintConfig, orchestrate_chat, stream_chat};

const AGY: &str = r#"#!/bin/sh
case "$*" in
*--input-format*)
  while IFS= read -r line; do
    printf '%s\n' "$line" >> "$HOME/agy-in"
    echo '{"event":"init","conversation_id":"agy-conversation"}'
    echo '{"event":"step_update","step_update":{"step_type":"agent_response","state":"DONE","text_delta":"agy reply"}}'
    echo '{"event":"result","result":{"response":"agy reply"}}'
  done ;;
*) cat > /dev/null; echo '{"event":"result","result":{"response":"[]"}}' ;;
esac
"#;

const CLAUDE: &str = r#"#!/bin/sh
printf '%s\n' "$*" >> "$HOME/claude-args"
cat > "$HOME/claude-in"
echo '{"type":"system","subtype":"init","session_id":"claude-session"}'
echo '{"type":"assistant","session_id":"claude-session","message":{"content":[{"type":"text","text":"claude reply"}]}}'
echo '{"type":"result","subtype":"success","session_id":"claude-session","result":"claude reply"}'
"#;

fn script(path: &Path, body: &str) {
    fs::write(path, body).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

/// A turn some other model answered: recorded, but never seen by the CLI session.
fn answered_elsewhere(memory: &MemoryStore, chat: &str, user: &str, reply: &str) {
    let id = memory.start_turn(chat, user).unwrap();
    assert!(memory.claim_turn(chat, id).unwrap());
    memory
        .finish_turn(id, reply, "openai", "other-model", None)
        .unwrap();
}

/// One turn through Claude the way the agent loop sends it: full prompt first,
/// with the short one to use when the session can be resumed.
async fn claude_turn(config: &MintConfig, memory: &MemoryStore, chat: &str, text: &str) {
    let id = memory.start_turn(chat, text).unwrap();
    assert!(memory.claim_turn(chat, id).unwrap());
    let request = ChatRequest {
        message: text.into(),
        chat_id: Some(chat.into()),
        cli_resume_prompt: Some(format!("RESUMED: {text}")),
        ..Default::default()
    };
    let response = stream_chat(config, &request, |_| {}).await.unwrap();
    memory
        .finish_turn(id, &response.text, "anthropic", &response.model, None)
        .unwrap();
}

// One test: it rewrites PATH, HOME and the Mint directory for the whole process.
#[tokio::test(flavor = "current_thread")]
async fn resumed_sessions_get_what_they_missed_and_nothing_twice() {
    let root = std::env::temp_dir().join(format!("mint-session-test-{}", uuid::Uuid::new_v4()));
    let bin = root.join("bin");
    fs::create_dir_all(&bin).unwrap();
    script(&bin.join("agy"), AGY);
    script(&bin.join("claude"), CLAUDE);
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
    // SAFETY: the only test in this binary, on a single-threaded runtime.
    unsafe {
        std::env::set_var("PATH", path);
        std::env::set_var("HOME", &root);
        std::env::set_var("MINT_CONFIG_DIR", root.join("mint"));
    }
    let memory = MemoryStore::open_default().unwrap();

    // Claude, agent style: another model answers between two of its turns.
    let claude = MintConfig {
        ai_provider: "anthropic".into(),
        anthropic_auth_method: "cli".into(),
        ..MintConfig::default()
    };
    let chat = "claude-chat";
    claude_turn(&claude, &memory, chat, "first question").await;
    answered_elsewhere(&memory, chat, "the secret word is mango", "noted, mango");
    claude_turn(&claude, &memory, chat, "what was the word").await;

    let sent = fs::read_to_string(root.join("claude-in")).unwrap();
    let args = fs::read_to_string(root.join("claude-args")).unwrap();
    assert!(
        args.lines().last().unwrap().contains("claude-session"),
        "{args}"
    );
    assert!(sent.contains("RESUMED: what was the word"), "{sent}");
    assert!(sent.contains("the secret word is mango"), "{sent}");
    assert!(!sent.contains("first question"), "{sent}");

    // Nothing happened elsewhere since, so nothing is repeated.
    claude_turn(&claude, &memory, chat, "say it again").await;
    let sent = fs::read_to_string(root.join("claude-in")).unwrap();
    assert!(!sent.contains("mango"), "{sent}");

    // agy in plain Chat mode keeps one conversation: each turn adds only what is new.
    let agy = MintConfig {
        ai_provider: "gemini".into(),
        gemini_auth_method: "cli".into(),
        ..MintConfig::default()
    };
    let chat = "agy-chat";
    let ask = |text: &str| ChatRequest {
        message: text.into(),
        chat_id: Some(chat.into()),
        ..Default::default()
    };
    let lines = || -> Vec<String> {
        fs::read_to_string(root.join("agy-in"))
            .unwrap()
            .lines()
            .map(str::to_owned)
            .collect()
    };

    orchestrate_chat(&agy, &ask("alpha question"))
        .await
        .unwrap();
    orchestrate_chat(&agy, &ask("bravo question"))
        .await
        .unwrap();
    let second = lines().pop().unwrap();
    assert!(second.contains("bravo question"), "{second}");
    assert!(!second.contains("alpha question"), "{second}");
    assert!(!second.contains("System instructions"), "{second}");

    answered_elsewhere(&memory, chat, "the colour is teal", "teal it is");
    orchestrate_chat(&agy, &ask("which colour")).await.unwrap();
    let third = lines().pop().unwrap();
    assert!(third.contains("which colour"), "{third}");
    assert!(third.contains("the colour is teal"), "{third}");
    assert!(!third.contains("bravo question"), "{third}");

    let _ = fs::remove_dir_all(&root);
}
