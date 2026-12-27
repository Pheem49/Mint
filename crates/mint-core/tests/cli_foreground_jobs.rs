//! Shell commands reach Background tasks whichever way a CLI provider runs
//! them, checked against a stand-in `claude` script.
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use mint_core::bg_shell::{job_json, kill_job, list_json};
use mint_core::orchestration::{ApprovalOutcome, orchestrate_agent_loop};
use mint_core::{AgentProgress, MintConfig};
use serde_json::Value;

/// `$HOME/mode` picks what the first reply does; later replies just finish.
const CLAUDE: &str = r#"#!/bin/sh
case "$*" in
*--input-format*) read -r prompt ;;
*) prompt=$(cat) ;;
esac
printf '%s\n' "$prompt" >> "$HOME/prompts"
say() { printf '{"type":"assistant","message":{"content":[{"type":"text","text":"%s"}]}}\n{"type":"result","subtype":"success","result":"%s"}\n' "$1" "$1"; }
mode=$(cat "$HOME/mode"); echo done > "$HOME/mode"
case "$mode" in
own)
  echo '{"type":"assistant","message":{"content":[{"type":"tool_use","id":"quick","name":"Bash","input":{"command":"true","description":"Too quick to list"}}]}}'
  echo '{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"quick","content":"ok"}]}}'
  echo '{"type":"assistant","message":{"content":[{"type":"tool_use","id":"slow","name":"Bash","input":{"command":"sleep 41; echo '"'"'never'"'"'","description":"Search the whole disk"}}]}}'
  bash -c "eval 'sleep 41; echo '\"'\"'never'\"'\"''"
  echo '{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"slow","is_error":true,"content":"Exit code 137"}]}}'
  say 'carried on' ;;
mint-foreground)
  say '{\"thought\":\"t\",\"action\":\"run_shell\",\"input\":{\"command\":\"echo early; sleep 7\",\"description\":\"Build  the app\"}}' ;;
mint-background)
  say '{\"thought\":\"t\",\"action\":\"run_shell\",\"input\":{\"command\":\"echo up; sleep 43\",\"description\":\"Serve the site\",\"background\":true}}' ;;
*) say 'all done' ;;
esac
"#;

struct Setup {
    root: PathBuf,
    work: PathBuf,
    config: MintConfig,
}

impl Setup {
    async fn turn(&self, mode: &str) -> String {
        fs::write(self.root.join("mode"), mode).unwrap();
        let outcome = orchestrate_agent_loop(
            &self.config,
            "go",
            &self.work,
            None,
            None,
            None,
            Some(mode),
            None,
            None,
            None,
            false,
            false,
            |_| Ok(ApprovalOutcome::Approved),
            |_: AgentProgress| {},
            |_| {},
        )
        .await
        .unwrap();
        format!("{outcome:?}")
    }

    fn jobs(&self) -> Vec<Value> {
        list_json(&None, None)
    }

    async fn wait_for(&self, what: &str, test: impl Fn(&Value) -> bool) -> Value {
        let deadline = Instant::now() + Duration::from_secs(12);
        loop {
            if let Some(job) = self.jobs().into_iter().find(|job| test(job)) {
                return job;
            }
            assert!(Instant::now() < deadline, "{what}: {:?}", self.jobs());
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
}

// One test: it rewrites PATH, HOME and the Mint directory for the whole process.
#[tokio::test(flavor = "current_thread")]
async fn commands_of_a_cli_provider_are_listed_and_can_be_stopped() {
    let root = std::env::temp_dir().join(format!("mint-cli-jobs-{}", uuid::Uuid::new_v4()));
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
    let setup = Setup {
        config: MintConfig {
            ai_provider: "anthropic".into(),
            anthropic_auth_method: "cli".into(),
            allowed_read_paths: vec![root.clone()],
            allowed_write_paths: vec![root.clone()],
            ..MintConfig::default()
        },
        work: work.canonicalize().unwrap(),
        root: root.clone(),
    };

    // The CLI's own command: listed while it runs, stoppable without ending the turn.
    let started = Instant::now();
    let (outcome, job) = tokio::join!(setup.turn("own"), async {
        let job = setup
            .wait_for("own command", |job| job["source"] == "Claude")
            .await;
        assert_eq!(setup.jobs().len(), 1, "{:?}", setup.jobs());
        kill_job(job["id"].as_str().unwrap()).unwrap();
        job
    });
    assert!(outcome.contains("carried on"), "{outcome}");
    assert!(started.elapsed() < Duration::from_secs(30));
    assert_eq!(job["title"], "Search the whole disk");
    assert_eq!(job["status"], "running");
    assert_eq!(job["workspacePath"], setup.work.to_str().unwrap());
    let ended = job_json(job["id"].as_str().unwrap(), true).unwrap();
    assert_eq!(ended["status"], "stopped", "{ended}");
    assert!(
        fs::read_to_string(root.join("prompts"))
            .unwrap()
            .contains("Background tasks")
    );

    // A command Mint runs in the foreground: same list, with live output.
    let (_, job) = tokio::join!(setup.turn("mint-foreground"), async {
        let job = setup
            .wait_for("foreground command", |job| job["title"] == "Build the app")
            .await;
        job_json(job["id"].as_str().unwrap(), true).unwrap()
    });
    assert_eq!(job["status"], "running");
    assert_eq!(job["source"], Value::Null);
    assert_eq!(job["stdout"], "early\n");
    let ended = job_json(job["id"].as_str().unwrap(), true).unwrap();
    assert_eq!(ended["status"], "completed", "{ended}");

    // A command handed to Mint outlives the reply.
    let outcome = setup.turn("mint-background").await;
    assert!(!outcome.contains("blocked"), "{outcome}");
    let job = setup
        .wait_for("background command", |job| job["title"] == "Serve the site")
        .await;
    assert_eq!(job["status"], "running");
    kill_job(job["id"].as_str().unwrap()).unwrap();
    setup
        .wait_for("background command to stop", |job| {
            job["title"] == "Serve the site" && job["status"] == "stopped"
        })
        .await;

    let _ = fs::remove_dir_all(root);
}
