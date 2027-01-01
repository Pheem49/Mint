//! A chat turn can look at the terminals its surface lends it, and no other turn can.
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::sync::Arc;

use mint_core::MintConfig;
use mint_core::orchestration::{ApprovalOutcome, orchestrate_agent_loop};
use mint_core::user_terminals::{UserTerminal, UserTerminals, available, read, scope};

/// Asks for the terminal once, then answers.
const CLAUDE: &str = r#"#!/bin/sh
case "$*" in
*--input-format*) read -r prompt ;;
*) prompt=$(cat) ;;
esac
printf '%s\n%s\n' "$*" "$prompt" >> "$HOME/prompts"
say() { printf '{"type":"assistant","message":{"content":[{"type":"text","text":"%s"}]}}\n{"type":"result","subtype":"success","result":"%s"}\n' "$1" "$1"; }
if [ -e "$HOME/asked" ]; then say 'all done'; else
  touch "$HOME/asked"
  say '{\"thought\":\"t\",\"action\":\"read_terminal\",\"input\":{\"terminal_id\":\"terminal-1\",\"limit\":7}}'
fi
"#;

struct Fake(Vec<UserTerminal>);
impl UserTerminals for Fake {
    fn list(&self) -> Vec<UserTerminal> {
        self.0.clone()
    }
    fn read(&self, id: &str, lines: usize) -> Option<String> {
        Some(format!("{id}:{lines}"))
    }
}

fn terminal(id: &str, running: Option<&str>) -> UserTerminal {
    UserTerminal {
        id: id.into(),
        title: "mint".into(),
        cwd: "/work".into(),
        running: running.map(Into::into),
    }
}

#[tokio::test]
async fn a_turn_sees_only_terminals_lent_to_it() {
    assert!(!available());
    assert!(read("", None).is_err());
    let fake = Fake(vec![
        terminal("terminal-2", Some("npm run dev")),
        terminal("terminal-1", None),
    ]);
    scope(Arc::new(fake), async {
        assert!(available());
        let latest = read("", None).unwrap();
        assert!(latest.contains("running `npm run dev`"), "{latest}");
        assert!(latest.ends_with("terminal-2:200"), "{latest}");
        assert!(
            read("terminal-1", Some(9999))
                .unwrap()
                .ends_with("terminal-1:1000")
        );
        assert!(read("terminal-9", None).unwrap_err().contains("terminal-1"));
    })
    .await;
    scope(Arc::new(Fake(vec![])), async { assert!(!available()) }).await;
}

// The only test here that starts a process, so the only one needing PATH and HOME.
#[tokio::test(flavor = "current_thread")]
async fn a_cli_provider_reads_a_terminal_through_mint() {
    let root = std::env::temp_dir().join(format!("mint-terminals-{}", uuid::Uuid::new_v4()));
    let bin = root.join("bin");
    fs::create_dir_all(&bin).unwrap();
    let claude = bin.join("claude");
    fs::write(&claude, CLAUDE).unwrap();
    fs::set_permissions(&claude, fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
    // SAFETY: the other test in this binary does not touch the environment.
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
    let turn = |chat: &'static str| {
        let (config, root) = (config.clone(), root.clone());
        async move {
            orchestrate_agent_loop(
                &config,
                "go",
                &root,
                None,
                None,
                None,
                Some(chat),
                None,
                None,
                None,
                false,
                false,
                |_| Ok(ApprovalOutcome::Approved),
                |_| {},
                |_| {},
            )
            .await
            .map(|outcome| outcome.summary)
        }
    };
    let lent = Arc::new(Fake(vec![terminal("terminal-1", Some("npm run dev"))]));
    let answer = scope(lent, turn("beside-terminals")).await.unwrap();
    assert!(answer.contains("all done"), "{answer}");
    let prompts = fs::read_to_string(root.join("prompts")).unwrap();
    assert!(prompts.contains("running `npm run dev`"), "{prompts}");
    assert!(prompts.contains("terminal-1:7"), "{prompts}");
    assert!(prompts.contains("Run button"), "{prompts}");

    // The same chat code started elsewhere, such as from a messaging bridge.
    fs::remove_file(root.join("prompts")).unwrap();
    turn("elsewhere").await.unwrap();
    let prompts = fs::read_to_string(root.join("prompts")).unwrap();
    assert!(!prompts.contains("terminal-1"), "{prompts}");
    assert!(!prompts.contains("read_terminal"), "{prompts}");
    let _ = fs::remove_dir_all(root);
}
