//! A whole turn under the approval policy, against a stand-in `claude` script.
#![cfg(target_os = "linux")]

use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use mint_core::approval_policy::{ApprovalPolicy, MODE_KEY, SANDBOX_KEY, scope};
use mint_core::orchestration::{ApprovalOutcome, orchestrate_agent_loop};
use mint_core::{AgentApproval, AgentProgress, MintConfig};

/// The first reply runs `$HOME/first`; later replies just finish.
const CLAUDE: &str = r#"#!/bin/sh
printf '%s\n' "$*" >> "$HOME/args"
case "$*" in
*--input-format*) read -r prompt ;;
*) prompt=$(cat) ;;
esac
printf '%s\n' "$prompt" >> "$HOME/prompts"
say() { printf '{"type":"assistant","message":{"content":[{"type":"text","text":"%s"}]}}\n{"type":"result","subtype":"success","result":"%s"}\n' "$1" "$1"; }
if [ -f "$HOME/first" ]; then mv "$HOME/first" "$HOME/now"; . "$HOME/now"; else say 'all done'; fi
"#;

struct Setup {
    root: PathBuf,
    work: PathBuf,
}

impl Setup {
    /// Runs one turn and returns what the user was asked about.
    async fn turn(&self, first: &str, sandbox: bool, plan: bool, with_policy: bool) -> Vec<String> {
        for file in ["args", "prompts", "answers"] {
            let _ = fs::remove_file(self.root.join(file));
        }
        fs::write(self.root.join("first"), first).unwrap();
        let mut config = MintConfig {
            ai_provider: "anthropic".into(),
            anthropic_model: "sonnet".into(),
            anthropic_auth_method: "cli".into(),
            ..MintConfig::default()
        };
        config.extra.insert(MODE_KEY.into(), "ask".into());
        config.extra.insert(SANDBOX_KEY.into(), sandbox.into());
        config.allowed_read_paths = vec![self.root.clone()];
        config.allowed_write_paths = vec![self.root.clone()];
        let asked = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&asked);
        let turn = orchestrate_agent_loop(
            &config,
            "go",
            &self.work,
            None,
            None,
            None,
            Some("turn"),
            None,
            None,
            None,
            false,
            plan,
            move |approval: &AgentApproval| {
                log.lock().unwrap().push(match approval {
                    AgentApproval::RunShell { command, .. } => command.clone(),
                    other => format!("{other:?}"),
                });
                Ok(ApprovalOutcome::Denied)
            },
            |_: AgentProgress| {},
            |_| {},
        );
        if with_policy {
            scope(ApprovalPolicy::new(&config, &self.work, "turn"), turn)
                .await
                .unwrap();
        } else {
            turn.await.unwrap();
        }
        asked.lock().unwrap().clone()
    }

    fn read(&self, name: &str) -> String {
        fs::read_to_string(self.root.join(name)).unwrap_or_default()
    }
}

const ASKS: &str = r#"
ask() {
  printf '{"type":"control_request","request_id":"r","request":{"subtype":"can_use_tool","tool_name":"Bash","input":{"command":"%s"}}}\n' "$1"
  read -r answer; printf '%s\n' "$answer" >> "$HOME/answers"
}
ask 'git status'; ask 'git status && rm notes.txt'; say 'all done'
"#;

fn run_shell(command: &str) -> String {
    // Three layers: the shell string, the reply's JSON, and the action's JSON.
    let action = serde_json::json!({
        "thought": "t", "action": "run_shell",
        "input": { "command": command, "description": "Try it" },
    })
    .to_string();
    let reply = serde_json::json!({ "type": "result", "subtype": "success", "result": action });
    let message = serde_json::json!({
        "type": "assistant", "message": { "content": [{ "type": "text", "text": action }] },
    });
    format!("cat <<'REPLY'\n{message}\n{reply}\nREPLY\n")
}

/// Reads and writes the configuration file, so it shares the one test below.
fn remembering_for_the_project_is_saved(setup: &Setup) {
    use mint_core::approval_policy::{REMEMBER_PROJECT, Verdict, answer, keep_saved_rules};
    use mint_core::slash::{SlashRequest, SlashResponse, execute};

    let command = |command: &str| AgentApproval::RunShell {
        command: command.into(),
        mode: "Claude CLI".into(),
        background: false,
    };
    let opened_earlier = mint_core::load_config().unwrap();
    let policy = ApprovalPolicy::new(&opened_earlier, &setup.work, "saving");
    let outcome = answer(Some(&policy), &command("npm test -- a"), |_| {
        Ok(ApprovalOutcome::Intercepted(REMEMBER_PROJECT.into()))
    });
    assert_eq!(outcome, Ok(ApprovalOutcome::Approved));

    let mut config = mint_core::load_config().unwrap();
    assert_eq!(config.permission_rules.len(), 1);
    assert_eq!(config.permission_rules[0].pattern, "npm test *");
    let new_chat = ApprovalPolicy::new(&config, &setup.work, "another");
    assert_eq!(new_chat.decide(&command("npm test")), Verdict::Allow);
    // Neither a settings page nor a CLI session opened before that undoes it.
    let mut session = opened_earlier.clone();
    mint_core::approval_policy::save_mode(mint_core::approval_policy::ApprovalMode::Auto).unwrap();
    mint_core::approval_policy::refresh(&mut session);
    assert_eq!(session.permission_rules, config.permission_rules);
    assert_eq!(session.extra[MODE_KEY], "auto");
    let mut stale = opened_earlier;
    keep_saved_rules(&mut stale);
    assert_eq!(stale.permission_rules, config.permission_rules);

    let mut run = |input: &str| {
        let request = SlashRequest {
            input: input.into(),
            chat_id: None,
            cwd: None,
            surface: None,
        };
        execute(&request, &mut config)
    };
    assert!(
        matches!(run("/approvals"), SlashResponse::NeedsChoice { options, .. } if options.len() == 5)
    );
    assert!(matches!(
        run("/approvals accept-edits"),
        SlashResponse::Applied { .. }
    ));
    assert!(matches!(
        run("/approvals sandbox on"),
        SlashResponse::Applied { .. }
    ));
    assert!(matches!(
        run("/approvals forget 1"),
        SlashResponse::Applied { .. }
    ));
    assert!(!matches!(
        run("/approvals everything"),
        SlashResponse::Applied { .. }
    ));
    assert_eq!(config.extra[MODE_KEY], "acceptEdits");
    assert_eq!(config.extra[SANDBOX_KEY], true);
    assert!(config.permission_rules.is_empty());
    // Forgetting reaches chats that are already open.
    let open_chat = ApprovalPolicy::new(&config, &setup.work, "saving");
    assert_eq!(open_chat.decide(&command("npm test")), Verdict::Ask);
}

// One test: it rewrites PATH, HOME and the Mint directory for the whole process.
#[tokio::test(flavor = "multi_thread")]
async fn a_turn_asks_only_about_what_needs_a_decision() {
    let root = std::env::temp_dir().join(format!("mint-approval-turn-{}", uuid::Uuid::new_v4()));
    let work = root.join("work");
    let bin = root.join("bin");
    for folder in [&work, &bin, &root.join(".ssh"), &root.join("mint")] {
        fs::create_dir_all(folder).unwrap();
    }
    let root = root.canonicalize().unwrap();
    let work = root.join("work");
    fs::write(root.join(".ssh/id"), "private").unwrap();
    fs::write(work.join("notes.txt"), "old").unwrap();
    let claude = bin.join("claude");
    fs::write(&claude, CLAUDE).unwrap();
    fs::set_permissions(&claude, fs::Permissions::from_mode(0o755)).unwrap();
    let path = std::env::var("PATH").unwrap();
    unsafe {
        std::env::set_var("PATH", format!("{}:{path}", bin.display()));
        std::env::set_var("HOME", &root);
        std::env::set_var("MINT_CONFIG_DIR", root.join("mint"));
        std::env::set_var("SOME_API_KEY", "leaked");
    }
    let setup = Setup { root, work };

    // Claude's own requests: reading runs, and what is chained to it still asks.
    let asked = setup.turn(ASKS, false, false, true).await;
    assert_eq!(asked, ["git status && rm notes.txt"]);
    let answers = setup.read("answers");
    let answers: Vec<_> = answers.lines().collect();
    assert!(answers[0].contains(r#""behavior":"allow""#), "{answers:?}");
    assert!(answers[1].contains(r#""behavior":"deny""#), "{answers:?}");
    assert!(!setup.read("args").contains("sandbox"));

    // Callers whose user is not here (bridges, cron) are asked about everything.
    assert_eq!(setup.turn(ASKS, false, false, false).await.len(), 2);

    // Claude's own sandbox is switched on, but never while only reading.
    setup.turn("say 'all done'", true, false, true).await;
    let args = setup.read("args");
    assert!(
        args.contains(r#""autoAllowBashIfSandboxed":true"#),
        "{args}"
    );
    assert!(args.contains("Bash(rm *)"), "{args}");
    assert_eq!(
        args.lines().next().unwrap().matches("--settings").count(),
        1
    );
    setup.turn("say 'all done'", true, true, true).await;
    assert!(!setup.read("args").contains("sandbox"));

    // Mint's own commands: confined, so an edit runs and an escape does not.
    let usable = std::process::Command::new("bwrap")
        .args([
            "--unshare-net",
            "--unshare-pid",
            "--ro-bind",
            "/",
            "/",
            "true",
        ])
        .status()
        .is_ok_and(|status| status.success());
    if usable {
        let command = "printf new > notes.txt; echo x > ../escaped; cat ~/.ssh/id; \
             echo \"key=[$SOME_API_KEY]\"; ls /run | wc -l; \
             (exec 3<>/dev/tcp/1.1.1.1/53) && echo online; exit 3";
        let asked = setup.turn(&run_shell(command), true, false, true).await;
        assert_eq!(asked, Vec::<String>::new());
        assert_eq!(setup.read("work/notes.txt"), "new");
        assert!(!setup.root.join("escaped").exists());
        let result = setup.read("prompts");
        for expected in ["exit: 3", "sandboxed: true", "key=[]", "unsandboxed"] {
            assert!(result.contains(expected), "{expected}: {result}");
        }
        for leaked in ["private", "leaked", "online\\n"] {
            assert!(!result.contains(leaked), "{leaked}: {result}");
        }
    }
    // Without the setting the same command waits for the user.
    let asked = setup
        .turn(&run_shell("printf newer > notes.txt"), false, false, true)
        .await;
    assert_eq!(asked, ["printf newer > notes.txt"]);
    assert_ne!(setup.read("work/notes.txt"), "newer");

    remembering_for_the_project_is_saved(&setup);
    fs::remove_dir_all(&setup.root).unwrap();
}
