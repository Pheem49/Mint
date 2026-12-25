//! Screenshots a CLI provider takes with its own browser reach the Mint chat,
//! checked against stand-in `claude` and `codex` scripts.
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;

use base64::{Engine as _, engine::general_purpose::STANDARD};
use mint_core::integrations::mcp_result::read_artifact;
use mint_core::orchestration::{
    ApprovalOutcome, orchestrate_agent_loop, orchestrate_chat_events_with_fallback,
};
use mint_core::{AgentProgress, ChatRequest, MintConfig};

/// Shell capture, the CLI opening that capture, an inline browser picture, a
/// build that lists images, and a script whose file only the reply mentions.
const CLAUDE: &str = r#"#!/bin/sh
# With permission prompts on, stdin stays open for answers: one line is the prompt.
case "$*" in
*--input-format*) read -r _prompt ;;
*) cat > /dev/null ;;
esac
shot="$HOME/work/shot.png"
use() { printf '{"type":"assistant","message":{"content":[{"type":"tool_use","id":"%s","name":"%s","input":%s}]}}\n' "$1" "$2" "$3"; }
end() { printf '{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"%s","content":%s}]}}\n' "$1" "$2"; }
use shell Bash '{"command":"google-chrome --headless --screenshot=shot.png https://example.com"}'
cp "$HOME/src/red.png" "$shot"
end shell '"ok"'
use open Read "{\"file_path\":\"$shot\"}"
end open "[{\"type\":\"image\",\"source\":{\"type\":\"base64\",\"media_type\":\"image/png\",\"data\":\"$(cat "$HOME/src/red.b64")\"}}]"
use mcp mcp__playwright__browser_take_screenshot '{}'
end mcp "[{\"type\":\"image\",\"source\":{\"type\":\"base64\",\"media_type\":\"image/png\",\"data\":\"$(cat "$HOME/src/green.b64")\"}}]"
use build Bash '{"command":"npm run build"}'
cp "$HOME/src/white.png" "$HOME/work/logo.png"
end build '"dist: logo.png 1 kB"'
cp "$HOME/src/blue.png" "$HOME/work/my page.png"
reply="Saved to \`$HOME/work/my page.png\`, unlike the older $HOME/work/old.png"
printf '{"type":"assistant","message":{"content":[{"type":"text","text":"%s"}]}}\n' "$reply"
printf '{"type":"result","subtype":"success","result":"%s"}\n' "$reply"
"#;

const CODEX: &str = r#"#!/bin/sh
cat > /dev/null
printf '{"type":"item.completed","item":{"id":"m1","type":"mcp_tool_call","tool":"browser_take_screenshot","arguments":{},"result":{"content":[{"type":"image","mimeType":"image/png","data":"%s"}]}}}\n' "$(cat "$HOME/src/green.b64")"
echo '{"type":"item.completed","item":{"id":"a1","type":"agent_message","text":"done"}}'
"#;

fn script(path: &Path, body: &str) {
    fs::write(path, body).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

/// `(call, file name, picture bytes)` for every image delivered to the chat.
fn delivered(events: &[AgentProgress]) -> Vec<(String, String, Vec<u8>)> {
    events
        .iter()
        .filter_map(|event| match event {
            AgentProgress::ToolArtifacts {
                call_id, artifacts, ..
            } => Some(artifacts.iter().map(move |a| {
                let (_, bytes) = read_artifact(&a.id).unwrap();
                (call_id.clone(), a.name.clone(), bytes)
            })),
            _ => None,
        })
        .flatten()
        .collect()
}

// One test: it rewrites PATH, HOME and the Mint directory for the whole process.
#[tokio::test(flavor = "current_thread")]
async fn cli_screenshots_are_delivered_once_to_agent_and_chat_modes() {
    let root = std::env::temp_dir().join(format!("mint-cli-shots-{}", uuid::Uuid::new_v4()));
    let (bin, src, work) = (root.join("bin"), root.join("src"), root.join("work"));
    for dir in [&bin, &src, &work] {
        fs::create_dir_all(dir).unwrap();
    }
    let picture = |name: &str, rgb: [u8; 3]| {
        let path = src.join(format!("{name}.png"));
        image::RgbImage::from_pixel(8, 8, image::Rgb(rgb))
            .save(&path)
            .unwrap();
        let bytes = fs::read(path).unwrap();
        fs::write(src.join(format!("{name}.b64")), STANDARD.encode(&bytes)).unwrap();
        bytes
    };
    let red = picture("red", [255, 0, 0]);
    let green = picture("green", [0, 255, 0]);
    let blue = picture("blue", [0, 0, 255]);
    let black = picture("black", [0, 0, 0]);
    picture("white", [255, 255, 255]);
    fs::write(work.join("old.png"), black).unwrap();
    script(&bin.join("claude"), CLAUDE);
    script(&bin.join("codex"), CODEX);
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
    // SAFETY: the only test in this binary, on a single-threaded runtime.
    unsafe {
        std::env::set_var("PATH", path);
        std::env::set_var("HOME", &root);
        std::env::set_var("MINT_CONFIG_DIR", root.join("mint"));
    }
    // Older than the turn.
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;

    let claude = MintConfig {
        ai_provider: "anthropic".into(),
        anthropic_auth_method: "cli".into(),
        ..MintConfig::default()
    };
    let expected = vec![
        ("shell".to_string(), "shot.png".to_string(), red),
        ("mcp".into(), "image-1.png".into(), green.clone()),
        ("cli-reply".into(), "my page.png".into(), blue),
    ];

    let events = std::sync::Mutex::new(Vec::new());
    orchestrate_agent_loop(
        &claude,
        "capture the page",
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
        |event| events.lock().unwrap().push(event),
        |_| {},
    )
    .await
    .unwrap();
    assert_eq!(delivered(&events.into_inner().unwrap()), expected);

    let request = |chat: &str| ChatRequest {
        message: "capture the page".into(),
        chat_id: Some(chat.into()),
        workspace_path: Some(work.display().to_string()),
        ..Default::default()
    };
    let mut events = Vec::new();
    orchestrate_chat_events_with_fallback(
        &claude,
        &request("plain-chat"),
        |event| events.push(event),
        |_| {},
    )
    .await
    .unwrap();
    assert_eq!(delivered(&events), expected);

    let codex = MintConfig {
        ai_provider: "openai".into(),
        openai_auth_method: "cli".into(),
        ..MintConfig::default()
    };
    let mut events = Vec::new();
    orchestrate_chat_events_with_fallback(
        &codex,
        &request("codex-chat"),
        |event| events.push(event),
        |_| {},
    )
    .await
    .unwrap();
    assert_eq!(
        delivered(&events),
        [("m1".to_string(), "image-1.png".to_string(), green)]
    );

    let _ = fs::remove_dir_all(&root);
}
