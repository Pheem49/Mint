//! MCP definitions reach a resumed CLI session once and are not re-read on
//! every message, against stand-in `opencode` and MCP server scripts.
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;

use mint_core::{AgentProgress, ApprovalOutcome, MintConfig, orchestrate_agent_loop};

/// Records each prompt and answers with the next scripted reply.
const OPENCODE: &str = r#"#!/usr/bin/env python3
import json, os, sys
home = os.environ["HOME"]
prompt = sys.stdin.read()
n = len([f for f in os.listdir(home) if f.startswith("prompt-")])
open(f"{home}/prompt-{n}", "w").write(prompt)
replies = json.load(open(f"{home}/replies.json"))
reply = replies[n] if n < len(replies) else "extra"
print(json.dumps({"type": "text", "sessionID": "ses_test", "part": {"text": reply}}))
"#;

const SERVER: &str = r#"
import json, os, sys
tools = [{"name": n, "description": f"definition of {n}", "inputSchema": {"type": "object"}} for n in ("open_page", "click_link")]
for line in sys.stdin:
    r = json.loads(line)
    m = r.get("method")
    if m == "initialize": result = {}
    elif m == "tools/list": result = {"tools": tools}
    elif m == "tools/call":
        open(os.environ["HOME"] + "/calls", "a").write(r["params"]["name"] + "\n")
        result = {"content": [{"type": "text", "text": "ok"}]}
    else: continue
    print(json.dumps({"jsonrpc": "2.0", "id": r["id"], "result": result}), flush=True)
"#;

fn call(tool: &str, step: usize) -> String {
    serde_json::json!({"thought":"t","action":"mcp_tool","input":{"server":"web","tool":tool,"arguments":{"step":step}}})
        .to_string()
}

/// Runs one user message and returns how many definition reads it needed.
async fn message(config: &MintConfig, root: &Path, text: &str) -> usize {
    let mut reads = 0;
    orchestrate_agent_loop(
        config,
        text,
        root,
        None,
        None,
        None,
        Some("reuse-chat"),
        None,
        None,
        None,
        true,
        false,
        |_| Ok(ApprovalOutcome::Denied),
        |event| reads += matches!(event, AgentProgress::ToolDiscovery { .. }) as usize,
        |_| {},
    )
    .await
    .unwrap();
    reads
}

// One test: it rewrites PATH, HOME and the Mint directory for the whole process.
#[tokio::test(flavor = "current_thread")]
async fn a_resumed_session_reads_the_catalog_once_for_the_whole_chat() {
    let root = std::env::temp_dir().join(format!("mint-reuse-test-{}", uuid::Uuid::new_v4()));
    let bin = root.join("bin");
    let work = root.join("work");
    fs::create_dir_all(&bin).unwrap();
    fs::create_dir_all(&work).unwrap();
    let opencode = bin.join("opencode");
    fs::write(&opencode, OPENCODE).unwrap();
    fs::set_permissions(&opencode, fs::Permissions::from_mode(0o755)).unwrap();
    let replies = [
        // First message: one read, then both tools run without another.
        call("open_page", 1),
        call("open_page", 1),
        call("click_link", 2),
        "first done".into(),
        // Second message: runs at once.
        call("open_page", 3),
        "second done".into(),
    ];
    fs::write(
        root.join("replies.json"),
        serde_json::to_string(&replies).unwrap(),
    )
    .unwrap();
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
    // SAFETY: the only test in this binary, on a single-threaded runtime.
    unsafe {
        std::env::set_var("PATH", path);
        std::env::set_var("HOME", &root);
        std::env::set_var("MINT_CONFIG_DIR", root.join("mint"));
    }
    let mut config = MintConfig {
        ai_provider: "opencode".into(),
        opencode_auth_method: "cli".into(),
        opencode_model: "opencode/test".into(),
        ..MintConfig::default()
    };
    config.extra.insert(
        "mcpServers".into(),
        serde_json::json!({"web":{"command":"python3","args":["-u","-c",SERVER],"timeoutSecs":5}}),
    );
    config
        .extra
        .insert("allowedMcpTools".into(), serde_json::json!({"web":["*"]}));

    let prompt = |n: usize| fs::read_to_string(root.join(format!("prompt-{n}"))).unwrap();
    let calls = || fs::read_to_string(root.join("calls")).unwrap_or_default();

    assert_eq!(message(&config, &work, "open the page").await, 1);
    assert_eq!(calls(), "open_page\nclick_link\n");
    assert!(!prompt(0).contains("definition of"));
    assert!(
        prompt(1).contains("definition of open_page"),
        "{}",
        prompt(1)
    );
    assert!(prompt(1).contains("definition of click_link"));
    assert!(!prompt(2).contains("definition of"), "sent twice");

    assert_eq!(message(&config, &work, "open another").await, 0);
    assert_eq!(calls(), "open_page\nclick_link\nopen_page\n");
    assert!(prompt(4).contains("open another"));
    assert!(!prompt(4).contains("definition of"), "sent twice");

    mint_core::mcp::close_mcp_session("web");
    let _ = fs::remove_dir_all(&root);
}
