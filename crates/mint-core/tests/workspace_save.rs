use mint_core::{
    MintConfig,
    workspace::{SaveOutcome, save_file, undo_last},
};
use std::{fs, path::PathBuf};

struct Workspace(PathBuf, MintConfig);

impl Workspace {
    fn new(name: &str) -> Self {
        // Keep undo copies out of the real configuration folder.
        static CONFIG: std::sync::Once = std::sync::Once::new();
        CONFIG.call_once(|| {
            let folder = std::env::temp_dir().join("mint-save-test-config");
            // SAFETY: every test passes through here before reading the environment.
            unsafe { std::env::set_var("XDG_CONFIG_HOME", folder) };
        });
        let root = std::env::temp_dir().join(format!("mint-save-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let root = root.canonicalize().unwrap();
        let config = MintConfig {
            allowed_write_paths: vec![root.clone()],
            ..Default::default()
        };
        Self(root, config)
    }
    fn save(&self, path: &str, content: &str, expected: &str) -> Result<SaveOutcome, String> {
        save_file(&self.0, path, content, expected, &self.1)
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn saved(content: &str) -> Result<SaveOutcome, String> {
    Ok(SaveOutcome::Saved {
        content: content.into(),
    })
}

#[test]
fn a_save_can_be_undone() {
    let workspace = Workspace::new("undo");
    let file = workspace.0.join("note.txt");
    fs::write(&file, "one\n").unwrap();
    assert_eq!(workspace.save("note.txt", "two\n", "one\n"), saved("two\n"));
    assert_eq!(fs::read_to_string(&file).unwrap(), "two\n");
    assert_eq!(fs::read_dir(&workspace.0).unwrap().count(), 1);
    undo_last(&workspace.0, 0, None).unwrap();
    assert_eq!(fs::read_to_string(&file).unwrap(), "one\n");
    let absolute = file.display().to_string();
    assert_eq!(workspace.save(&absolute, "three", "one\n"), saved("three"));
}

#[test]
fn a_file_changed_elsewhere_is_not_overwritten() {
    let workspace = Workspace::new("conflict");
    let file = workspace.0.join("note.txt");
    fs::write(&file, "theirs").unwrap();
    assert_eq!(
        workspace.save("note.txt", "mine", "original"),
        Ok(SaveOutcome::Conflict {
            content: "theirs".into()
        })
    );
    assert_eq!(fs::read_to_string(&file).unwrap(), "theirs");
}

#[test]
fn windows_line_endings_survive() {
    let workspace = Workspace::new("endings");
    let file = workspace.0.join("note.txt");
    fs::write(&file, "a\r\nb\r\n").unwrap();
    assert_eq!(
        workspace.save("note.txt", "a\nb\nc\n", "a\r\nb\r\n"),
        saved("a\r\nb\r\nc\r\n")
    );
    assert_eq!(fs::read(&file).unwrap(), b"a\r\nb\r\nc\r\n");
}

#[test]
fn files_outside_blocked_or_missing_are_refused() {
    let workspace = Workspace::new("refused");
    let outside = Workspace::new("outside");
    fs::write(outside.0.join("other.txt"), "x").unwrap();
    fs::write(workspace.0.join(".env"), "x").unwrap();
    let absolute = outside.0.join("other.txt").display().to_string();
    assert!(workspace.save(&absolute, "y", "x").is_err());
    assert!(workspace.save("../other.txt", "y", "x").is_err());
    assert!(workspace.save(".env", "y", "x").is_err());
    assert!(workspace.save("missing.txt", "y", "").is_err());
    assert!(!workspace.0.join("missing.txt").exists());
    assert_eq!(
        fs::read_to_string(outside.0.join("other.txt")).unwrap(),
        "x"
    );
}

#[cfg(unix)]
#[test]
fn permissions_and_links_are_kept() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let workspace = Workspace::new("unix");
    let file = workspace.0.join("run.sh");
    fs::write(&file, "one").unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
    symlink(&file, workspace.0.join("link.sh")).unwrap();
    assert_eq!(workspace.save("link.sh", "two", "one"), saved("two"));
    assert_eq!(fs::read_to_string(&file).unwrap(), "two");
    assert_eq!(
        fs::metadata(&file).unwrap().permissions().mode() & 0o777,
        0o755
    );
    let link = workspace.0.join("link.sh");
    assert!(fs::symlink_metadata(link).unwrap().file_type().is_symlink());

    fs::set_permissions(&file, fs::Permissions::from_mode(0o444)).unwrap();
    assert!(workspace.save("run.sh", "three", "two").is_err());
    assert_eq!(fs::read_to_string(&file).unwrap(), "two");
}
