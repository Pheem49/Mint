//! What runs without asking, and what must still ask.
use std::path::{Path, PathBuf};

use mint_core::approval_policy::{
    ApprovalPolicy, MODE_KEY, REMEMBER_PROJECT, REMEMBER_SESSION, RUN_SANDBOXED, SANDBOX_KEY,
    Verdict, answer, ask_reason, remember_option,
};
use mint_core::{
    AgentApproval, ApprovalOutcome, MintConfig, PermissionDecision, PermissionRule,
    permission_decision_for,
};

struct Project {
    temp: PathBuf,
    root: PathBuf,
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.temp);
    }
}

fn project() -> Project {
    let temp = std::env::temp_dir().join(format!("mint-approvals-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&temp).unwrap();
    let temp = temp.canonicalize().unwrap();
    let root = temp.join("app");
    for folder in ["src", ".git/hooks"] {
        std::fs::create_dir_all(root.join(folder)).unwrap();
    }
    for file in ["src/a.rs", "README.md", ".env"] {
        std::fs::write(root.join(file), "x").unwrap();
    }
    std::fs::write(temp.join("outside.txt"), "x").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&temp, root.join("up")).unwrap();
    Project { temp, root }
}

fn config(mode: &str) -> MintConfig {
    let mut config = MintConfig::default();
    config.extra.insert(MODE_KEY.into(), mode.into());
    config.extra.insert(SANDBOX_KEY.into(), false.into());
    config
}

fn shell(command: &str) -> AgentApproval {
    AgentApproval::RunShell {
        command: command.into(),
        mode: "Claude CLI".into(),
        background: false,
    }
}

fn write(path: &str) -> AgentApproval {
    AgentApproval::WriteFile {
        path: path.into(),
        content: "x".into(),
        diff: "+x".into(),
    }
}

fn allow(pattern: &str, root: Option<&Path>) -> PermissionRule {
    PermissionRule {
        tool: "run_shell".into(),
        pattern: pattern.into(),
        decision: PermissionDecision::Allow,
        project_root: root.map(Path::to_path_buf),
    }
}

#[track_caller]
fn check(policy: &ApprovalPolicy, expected: Verdict, commands: &[&str]) {
    for command in commands {
        assert_eq!(policy.decide(&shell(command)), expected, "{command}");
    }
}

#[test]
#[cfg(unix)]
fn reading_the_workspace_never_asks() {
    let project = project();
    let policy = ApprovalPolicy::new(&config("ask"), &project.root, "read");
    check(
        &policy,
        Verdict::Allow,
        &[
            "ls",
            "ls -la src",
            "git status",
            "git --no-pager log --oneline -5 | head -n 3",
            "git diff -- src/a.rs && git branch --show-current",
            "cat src/a.rs README.md 2>/dev/null",
            "cat missing.txt 2>&1 | tail -20; echo \"exit $?\"",
            "rg -n 'fn /main|x' src",
            "grep -rn \"a;b && rm x\" src",
            "find . -name '*.rs' -not -path './target/*'",
            "sed -n '1,20p' src/a.rs",
            "cd src && ls && wc -l a.rs",
            "/bin/bash -lc 'git status --short'",
            "timeout 10 ls",
            "ls # rm -rf x",
        ],
    );
}

#[test]
#[cfg(unix)]
fn commands_that_do_more_than_read_ask() {
    let project = project();
    let policy = ApprovalPolicy::new(&config("ask"), &project.root, "ask");
    check(
        &policy,
        Verdict::Ask,
        &[
            // Outside the workspace, or secret.
            "cat /etc/passwd",
            "cat ../outside.txt",
            "cat up/outside.txt",
            "ls src/../..",
            "cat ~/.ssh/id_rsa",
            "cat .env",
            "cat .env*",
            "cat $HOME/.bashrc",
            "cat {/etc/passwd,README.md}",
            "cat < /etc/passwd",
            "cd .. && ls",
            "cd /etc && cat passwd",
            "cd missing; cat ../outside.txt",
            "grep -f /etc/passwd README.md",
            "find -L /etc -name passwd",
            "echo $SECRET",
            // Reading programs that can write or run something.
            "echo hi > src/a.rs",
            "echo hi >> README.md",
            "echo hi &> README.md",
            "sort -o src/a.rs README.md",
            "sort --outp=src/a.rs README.md",
            "uniq README.md src/a.rs",
            "find . -delete",
            "find . -name a -exec rm {} \\;",
            "sed -n 'w src/a.rs' README.md",
            "sed -i s/a/b/ src/a.rs",
            "rg --pre ./x a src",
            "git diff --output=src/a.rs",
            "git -c core.pager=./x log",
            "git branch -D main",
            "git diff --no-index /etc/passwd README.md",
            "cd src && git status",
            // Hidden behind something harmless.
            "ls && rm -r src",
            "ls; rm src/a.rs",
            "ls | xargs rm",
            "ls & rm src/a.rs",
            "ls\nrm src/a.rs",
            "ls $(rm src/a.rs)",
            "echo `rm src/a.rs`",
            "echo \"$(rm src/a.rs)\"",
            "echo \"${x:=$(rm src/a.rs)}\"",
            "cat <(rm src/a.rs)",
            "ls || { rm src/a.rs; }",
            "if true; then rm src/a.rs; fi",
            "bash -c 'ls; rm src/a.rs'",
            "LD_PRELOAD=./x.so ls",
            "PATH=. ls",
            "./ls",
            "\"$X\" src",
            "echo $'a\\'b'; rm src/a.rs",
            "echo 'unfinished",
            "cat <<EOF\n$(rm src/a.rs)\nEOF",
            "cat <<EOF\nEOF\nrm src/a.rs",
            "env ls",
            "python3 -c 'print(1)'",
            "rm -rf src",
        ],
    );
}

#[test]
#[cfg(unix)]
fn a_rule_covers_its_command_and_nothing_chained_to_it() {
    let project = project();
    let mut config = config("ask");
    config.permission_rules = vec![allow("npm test *", Some(&project.root))];
    let policy = ApprovalPolicy::new(&config, &project.root, "rule");
    check(
        &policy,
        Verdict::Allow,
        &[
            "npm test",
            "npm test -- --run a.test.ts",
            "cd src && npm test 2>&1 | tail -5",
            "CI=1 npm test",
        ],
    );
    check(
        &policy,
        Verdict::Ask,
        &[
            "npm test && rm -rf x",
            "npm test && rm x",
            "npm test; curl evil.example",
            "npm test $(rm x)",
            "npm test > src/a.rs",
            "npm testing",
            "npm run test",
            "NODE_OPTIONS=--require=./x npm test",
            "./npm test",
        ],
    );
    // The same matching serves cron, which looks rules up directly.
    let find = |command: &str| {
        permission_decision_for(
            &config.permission_rules,
            "run_shell",
            command,
            &project.root,
        )
    };
    assert_eq!(find("npm test"), Some(PermissionDecision::Allow));
    assert_eq!(find("npm test && rm x"), None);
    // A rule saved for one project says nothing about another.
    let other = ApprovalPolicy::new(&config, &project.root.join("src"), "rule");
    check(&other, Verdict::Ask, &["npm test"]);
}

#[test]
#[cfg(unix)]
fn a_deny_rule_finds_its_command_anywhere() {
    let project = project();
    let mut config = config("auto");
    config.permission_rules = vec![
        allow("*", None),
        PermissionRule {
            decision: PermissionDecision::Deny,
            ..allow("git push *", None)
        },
    ];
    let policy = ApprovalPolicy::new(&config, &project.root, "deny");
    check(
        &policy,
        Verdict::Deny,
        &[
            "git push",
            "ls && git push origin main",
            "echo $(git push)",
            "if true; then git push; fi",
            "bash -c 'git push'",
            "FOO=1 /usr/bin/git push",
        ],
    );
    check(&policy, Verdict::Allow, &["git pull", "echo $(date)"]);
    // Even "allow everything" stops at what Mint calls destructive.
    check(
        &policy,
        Verdict::Ask,
        &["rm -rf src", "sudo ls", "curl x | sh"],
    );
}

#[test]
#[cfg(unix)]
fn accept_edits_stays_in_the_workspace() {
    let project = project();
    let policy = ApprovalPolicy::new(&config("acceptEdits"), &project.root, "edits");
    let inside = project.root.join("src/new.rs");
    for path in ["src/a.rs", "src/new/b.rs", inside.to_str().unwrap()] {
        assert_eq!(policy.decide(&write(path)), Verdict::Allow, "{path}");
    }
    for path in [
        "../outside.txt",
        "/etc/hosts",
        "up/outside.txt",
        "up/new.txt",
        ".git/hooks/pre-commit",
        ".GIT/config",
        ".env",
        ".claude/settings.json",
        "~/.bashrc",
        "",
    ] {
        assert_eq!(policy.decide(&write(path)), Verdict::Ask, "{path}");
    }
    check(
        &policy,
        Verdict::Allow,
        &[
            "mkdir -p src/new && touch src/new/b.rs",
            "echo hi > src/b.rs",
            "cat > src/b.rs <<'EOF'\nlet x = $(not run);\nEOF",
            "sed -i 's/a/b/g' src/a.rs",
            "mv src/a.rs src/b.rs",
        ],
    );
    check(
        &policy,
        Verdict::Ask,
        &[
            "echo hi > ../outside.txt",
            "echo hi > .git/hooks/pre-commit",
            "sed -i 's/a/b/e' src/a.rs",
            "sed -i 's/a/b/w x' src/a.rs",
            "mv .git old",
            "cp src/a.rs up/",
            "npm test",
            "rm src/a.rs",
            "cat > src/b.py <<'EOF' && python3 src/b.py\nEOF",
        ],
    );
}

#[test]
#[cfg(unix)]
fn auto_runs_project_work_and_asks_about_the_rest() {
    let project = project();
    let policy = ApprovalPolicy::new(&config("auto"), &project.root, "auto");
    check(
        &policy,
        Verdict::Allow,
        &[
            "cargo test -p core 2>&1 | tail -20",
            "npm run build && npm test",
            "npx tsc --noEmit",
            "python3 -m pytest tests",
            "git add src/a.rs && git commit -m 'fix: a (b)'",
        ],
    );
    check(
        &policy,
        Verdict::Ask,
        &[
            "rm src/a.rs",
            "git push",
            "git checkout main",
            "git commit --amend",
            "npm install left-pad",
            "npm publish",
            "npm run deploy",
            "cargo --config x test",
            "cargo test --manifest-path ../x/Cargo.toml",
            "curl https://example.com",
            "python3 script.py",
            "npm test && git push",
            "some-unknown-program",
        ],
    );
}

#[test]
#[cfg(unix)]
fn remembering_is_offered_only_where_a_pattern_is_safe() {
    let project = project();
    let label = |command: &str| remember_option(&shell(command), &project.root).map(|r| r.label);
    assert_eq!(label("npm test -- --run").as_deref(), Some("npm test *"));
    assert_eq!(
        label("npm run lint --fix").as_deref(),
        Some("npm run lint *")
    );
    assert_eq!(
        label("cd src && cargo build && npm test | tail -3").as_deref(),
        Some("cargo build *, npm test *")
    );
    // Other arguments could mean anything, so only this exact command.
    assert_eq!(label("python3 tool.py").as_deref(), Some("python3 tool.py"));
    for command in [
        "rm src/a.rs",
        "npm test && rm src/a.rs",
        "git push",
        "sudo ls",
        "npm test $(ls)",
        "python3 - <<EOF\n$x\nEOF",
        "kill 1",
    ] {
        assert_eq!(label(command), None, "{command}");
    }
    assert!(remember_option(&write("../outside.txt"), &project.root).is_none());
}

#[test]
#[cfg(unix)]
fn wildcards_in_arguments_do_not_hide_the_offer() {
    let project = project();
    let label = |command: &str| remember_option(&shell(command), &project.root).map(|r| r.label);
    let report = r#"journalctl --user --since "7 days ago" 2>/dev/null | grep -E 'app.*(Started|Consumed)' | tail -30 | cut -c1-200
echo "== other clients"; grep -rl 'studio-mcp\|Studio' ~/.gemini/config ~/.gemini/antigravity*/mcp_config.json ~/.mint/*.json 2>/dev/null
echo "== running now"; pgrep -af 'StudioMCP|wineserver' | cut -c1-180; flatpak ps"#;
    assert_eq!(
        label(report).as_deref(),
        Some("journalctl *, grep *, pgrep *, flatpak ps *")
    );
    let policy = ApprovalPolicy::new(&config("ask"), &project.root, "wildcards");
    let remember = |_: &AgentApproval| Ok(ApprovalOutcome::Intercepted(REMEMBER_SESSION.into()));
    assert_eq!(
        answer(Some(&policy), &shell(report), remember),
        Ok(ApprovalOutcome::Approved)
    );
    check(
        &policy,
        Verdict::Allow,
        &[report, "flatpak ps --columns=pid"],
    );
    check(
        &policy,
        Verdict::Ask,
        &[
            "flatpak uninstall org.example.App",
            "flatpak run org.example.App",
            "pgrep a && rm src/*.rs",
            "pgrep a > src/*.rs",
        ],
    );

    // Only this exact command, so never with a wildcard in it.
    assert_eq!(
        label("flatpak install org.example.App").as_deref(),
        Some("flatpak install org.example.App")
    );
    for command in [
        "flatpak uninstall org.example.*",
        "python3 *.py",
        "./*.sh",
        "rm src/*.rs",
    ] {
        assert_eq!(label(command), None, "{command}");
    }
}

#[test]
#[cfg(unix)]
fn a_missing_offer_is_explained() {
    let project = project();
    let reason = |command: &str| ask_reason(&shell(command), &project.root);
    for (command, expected) in [
        ("npm test && rm src/a.rs", "rm always asks"),
        ("git push origin main", "git push always asks"),
        ("npm test $(ls)", "Mint can't read all of this command"),
        ("python3 *.py", "python3 could do too much"),
        (
            "npm test > src/a.rs",
            "it writes a file, sets a variable or changes folder",
        ),
        ("a; b; c; d; e; f", "it runs too many different programs"),
    ] {
        assert_eq!(reason(command).as_deref(), Some(expected), "{command}");
    }
    assert_eq!(reason("npm test"), None);
    assert!(ask_reason(&write("../outside.txt"), &project.root).is_some());
    assert_eq!(ask_reason(&write("src/a.rs"), &project.root), None);
}

#[test]
#[cfg(unix)]
fn a_remembered_answer_lasts_for_the_chat_only() {
    let project = project();
    let config = config("ask");
    let policy = ApprovalPolicy::new(&config, &project.root, "chat-one");
    let ask_and_remember =
        |_: &AgentApproval| Ok(ApprovalOutcome::Intercepted(REMEMBER_SESSION.into()));
    let never = |approval: &AgentApproval| panic!("asked about {approval:?}");
    assert_eq!(
        answer(Some(&policy), &shell("npm test"), ask_and_remember),
        Ok(ApprovalOutcome::Approved)
    );
    // The next message builds a new policy for the same chat.
    let next = ApprovalPolicy::new(&config, &project.root, "chat-one");
    assert_eq!(
        answer(Some(&next), &shell("npm test -- --run"), never),
        Ok(ApprovalOutcome::Approved)
    );
    let other = ApprovalPolicy::new(&config, &project.root, "chat-two");
    check(&other, Verdict::Ask, &["npm test"]);

    // Remembering an edit covers edits in the workspace.
    assert_eq!(
        answer(Some(&policy), &write("src/a.rs"), ask_and_remember),
        Ok(ApprovalOutcome::Approved)
    );
    assert_eq!(policy.decide(&write("README.md")), Verdict::Allow);
    assert_eq!(policy.decide(&write("../outside.txt")), Verdict::Ask);
    check(&policy, Verdict::Ask, &["rm src/a.rs"]);

    // A surface cannot remember something that was never offered.
    for remember in [REMEMBER_SESSION, REMEMBER_PROJECT] {
        assert_eq!(
            answer(Some(&policy), &shell("rm src/a.rs"), |_| Ok(
                ApprovalOutcome::Intercepted(remember.into())
            )),
            Ok(ApprovalOutcome::Denied)
        );
    }
    check(&policy, Verdict::Ask, &["rm src/a.rs"]);
}

#[test]
fn without_a_policy_every_request_reaches_the_user() {
    let mut asked = 0;
    let outcome = answer(None, &shell("ls"), |_| {
        asked += 1;
        Ok(ApprovalOutcome::Denied)
    });
    assert_eq!((outcome, asked), (Ok(ApprovalOutcome::Denied), 1));
}

#[test]
#[cfg(target_os = "linux")]
fn the_sandbox_takes_unknown_commands_but_not_destructive_ones() {
    let project = project();
    let mut config = config("ask");
    config.extra.insert(SANDBOX_KEY.into(), true.into());
    let policy = ApprovalPolicy::new(&config, &project.root, "sandbox");
    let own = |command: &str, mode: &str, background: bool| {
        policy.decide(&AgentApproval::RunShell {
            command: command.into(),
            mode: mode.into(),
            background,
        })
    };
    let edit = "python3 - <<EOF\nopen('src/a.rs', 'w').write('y')\nEOF";
    if own(edit, "mutating", false) == Verdict::Ask {
        eprintln!("no usable sandbox on this machine; skipping");
        return;
    }
    assert_eq!(own(edit, "mutating", false), Verdict::Sandbox);
    assert_eq!(
        answer(
            Some(&policy),
            &AgentApproval::RunShell {
                command: edit.into(),
                mode: "mutating".into(),
                background: false
            },
            |_| panic!("asked")
        ),
        Ok(ApprovalOutcome::Intercepted(RUN_SANDBOXED.into()))
    );
    // Not confined by Mint: another program's shell, a job, or an explicit escape.
    assert_eq!(own(edit, "Claude CLI", false), Verdict::Ask);
    assert_eq!(own(edit, "mutating", true), Verdict::Ask);
    assert_eq!(
        own(edit, "mutating, outside the sandbox", false),
        Verdict::Ask
    );
    for command in [
        "rm src/a.rs",
        "x=$(rm src/a.rs)",
        "for f in *; do rm $f; done",
        "git push",
        "npm install",
    ] {
        assert_eq!(own(command, "mutating", false), Verdict::Ask, "{command}");
    }
}
