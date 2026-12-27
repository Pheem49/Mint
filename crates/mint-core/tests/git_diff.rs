use std::{fs, path::Path, process::Command};

fn git(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .args([
            "-c",
            "user.name=Tester",
            "-c",
            "user.email=tester@example.com",
        ])
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?} failed");
}

#[test]
fn hunks_keep_real_line_numbers_and_every_line() {
    let root = std::env::temp_dir().join(format!("mint-diff-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&root).unwrap();
    let before: Vec<String> = (1..=40).map(|n| format!("line {n}")).collect();
    let mut old = before.clone();
    old[19] = "-- old comment".into();
    git(&root, &["init", "-q", "-b", "main"]);
    fs::write(root.join("a.sql"), old.join("\n") + "\n").unwrap();
    git(&root, &["add", "."]);
    git(&root, &["commit", "-q", "-m", "init"]);

    let mut new = before;
    new[1] = "changed".into();
    new[19] = "++ new comment".into();
    new.insert(22, String::new());
    fs::write(root.join("a.sql"), new.join("\n") + "\n").unwrap();
    fs::write(root.join("new.txt"), "one\ntwo\n").unwrap();

    let changes = mint_core::read_workspace_git_diff(&root).unwrap();
    fs::remove_dir_all(&root).unwrap();

    let edited = changes.iter().find(|c| c.path == "a.sql").unwrap();
    assert_eq!((edited.additions, edited.deletions), (3, 2));
    let starts: Vec<_> = edited
        .hunks
        .iter()
        .map(|h| (h.old_start, h.new_start))
        .collect();
    assert_eq!(starts, [(Some(1), Some(1)), (Some(17), Some(17))]);
    assert!(edited.hunks[1].old_text.contains("\n-- old comment\n"));
    assert!(edited.hunks[1].new_text.contains("\n++ new comment\n"));
    assert!(edited.hunks[1].new_text.contains("line 22\n\nline 23\n"));

    let created = changes.iter().find(|c| c.path == "new.txt").unwrap();
    assert!(created.created);
    assert_eq!(created.hunks[0].new_start, Some(1));
}
