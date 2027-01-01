use std::path::PathBuf;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};
use unicode_width::UnicodeWidthStr;

use anyhow::{Result, bail};

const PACKAGE: &str = "@pheem49/mint";

pub fn run(check_only: bool, dry_run: bool, approved: bool) -> Result<()> {
    let current = env!("CARGO_PKG_VERSION");

    use indicatif::{ProgressBar, ProgressStyle};
    use std::time::Duration;

    let spinner = ProgressBar::new_spinner();
    spinner.set_style(
        ProgressStyle::default_spinner()
            .tick_chars("⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏")
            .template("{spinner:.green} {msg}")
            .unwrap(),
    );
    spinner.set_message("Checking for updates...");
    spinner.enable_steady_tick(Duration::from_millis(80));

    let output = Command::new(npm())
        .args(["view", PACKAGE, "version", "--json"])
        .output();

    let output = match output {
        Ok(out) => {
            spinner.finish_and_clear();
            out
        }
        Err(e) => {
            spinner.finish_and_clear();
            bail!("unable to run npm update check: {}", e);
        }
    };

    if !output.status.success() {
        bail!(
            "npm update check failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    let latest = String::from_utf8_lossy(&output.stdout)
        .trim()
        .trim_matches('"')
        .to_owned();
    if !looks_like_version(&latest) {
        bail!("unable to parse latest version from npm output: {latest:?}");
    }
    write_cache(&latest);
    if compare_versions(current, &latest) >= 0 {
        println!("Mint is already up to date ({current}).");
        return Ok(());
    }
    println!("Mint {latest} is available. Current version: {current}.");
    if check_only {
        return Ok(());
    }
    if !approved {
        bail!("update installation requires --approve");
    }

    let spinner = ProgressBar::new_spinner();
    spinner.set_style(
        ProgressStyle::default_spinner()
            .tick_chars("⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏")
            .template("{spinner:.green} {msg}")
            .unwrap(),
    );
    spinner.set_message(format!("Updating to {latest} via npm..."));
    spinner.enable_steady_tick(Duration::from_millis(80));

    let mut command = Command::new(npm());
    command.args(["install", "-g", &format!("{PACKAGE}@latest")]);
    if dry_run {
        command.arg("--dry-run");
    }
    let status = command.status();
    spinner.finish_and_clear();

    let status = match status {
        Ok(s) => s,
        Err(e) => {
            bail!("unable to run npm global update: {}", e);
        }
    };
    if !status.success() {
        bail!("npm global update failed with status {status}");
    }
    println!(
        "{}",
        if dry_run {
            "Update dry run complete."
        } else {
            "Mint updated. Restart mint to use the new version."
        }
    );
    Ok(())
}

#[derive(Default, serde::Serialize, serde::Deserialize)]
struct UpdatePreferences {
    skipped_version: Option<String>,
}

fn preferences_path() -> Option<PathBuf> {
    cache_path().map(|path| path.with_file_name("update-preferences.json"))
}

fn update_is_visible_at(path: &std::path::Path, latest: &str) -> bool {
    let preferences: UpdatePreferences = std::fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default();
    preferences.skipped_version.as_deref() != Some(latest)
}

fn skip_version_at(path: &std::path::Path, latest: &str) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let preferences = UpdatePreferences {
        skipped_version: Some(latest.to_owned()),
    };
    std::fs::write(path, serde_json::to_vec_pretty(&preferences)?)?;
    Ok(())
}

pub fn skip_version(latest: &str) -> Result<()> {
    let path =
        preferences_path().ok_or_else(|| anyhow::anyhow!("could not locate update preferences"))?;
    skip_version_at(&path, latest)
}

fn update_is_visible(latest: &str) -> bool {
    preferences_path().is_none_or(|path| update_is_visible_at(&path, latest))
}

fn npm() -> &'static str {
    if cfg!(target_os = "windows") {
        "npm.cmd"
    } else {
        "npm"
    }
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
struct UpdateCache {
    last_checked: u64,
    latest_version: String,
}

fn cache_path() -> Option<PathBuf> {
    #[cfg(test)]
    {
        Some(std::env::temp_dir().join("update-cache.json"))
    }
    #[cfg(not(test))]
    {
        dirs::config_dir().map(|dir| dir.join("mint").join("update-cache.json"))
    }
}

fn get_current_timestamp() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn write_cache(latest_version: &str) -> Option<()> {
    let path = cache_path()?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).ok()?;
    }
    let cache = UpdateCache {
        last_checked: get_current_timestamp(),
        latest_version: latest_version.to_owned(),
    };
    let json = serde_json::to_string_pretty(&cache).ok()?;
    std::fs::write(path, json).ok()?;
    Some(())
}

pub fn get_cached_update_notice() -> Option<(String, String)> {
    let path = cache_path()?;
    if !path.exists() {
        return None;
    }
    let data = std::fs::read_to_string(path).ok()?;
    let cache: UpdateCache = serde_json::from_str(&data).ok()?;
    let current = env!("CARGO_PKG_VERSION");
    if compare_versions(current, &cache.latest_version) < 0
        && update_is_visible(&cache.latest_version)
    {
        Some((current.to_owned(), cache.latest_version))
    } else {
        None
    }
}

pub fn should_check_for_update() -> bool {
    let path = match cache_path() {
        Some(p) => p,
        None => return false,
    };
    if !path.exists() {
        return true;
    }
    let data = match std::fs::read_to_string(path) {
        Ok(d) => d,
        Err(_) => return true,
    };
    let cache: UpdateCache = match serde_json::from_str(&data) {
        Ok(c) => c,
        Err(_) => return true,
    };
    let now = get_current_timestamp();
    // Check once every 24 hours (86400 seconds)
    now.saturating_sub(cache.last_checked) > 86400
}

pub fn check_for_update_quietly() -> Option<(String, String)> {
    let current = env!("CARGO_PKG_VERSION");
    let output = Command::new(npm())
        .args(["view", PACKAGE, "version", "--json"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let latest = String::from_utf8_lossy(&output.stdout)
        .trim()
        .trim_matches('"')
        .to_owned();
    if !looks_like_version(&latest) {
        return None;
    }
    write_cache(&latest);
    if compare_versions(current, &latest) < 0 && update_is_visible(&latest) {
        Some((current.to_owned(), latest))
    } else {
        None
    }
}

/// Rejects obviously-not-a-version strings (empty, or not starting with a
/// digit once an optional leading `v` is stripped) so stray npm output
/// (warnings, proxy-injected notices) can't be silently parsed as `0.0.0`
/// by `compare_versions` and misreported as "already up to date".
fn looks_like_version(value: &str) -> bool {
    value
        .trim_start_matches('v')
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_digit())
}

pub fn print_update_notice(current: &str, latest: &str) {
    let command_msg = "Run sh -c 'curl -fsSL https://raw.githubusercontent.com/Entropy-Worlds/Mint/main/install.sh | MINT_NON_INTERACTIVE=1 sh' to update.";
    let notes_label = "See full release notes:";
    let notes_url = "https://github.com/Entropy-Worlds/Mint/releases/latest";

    // Text lengths (including 1 leading space)
    let title_clean_len = 1
        + 3
        + format!("Update available! {} -> {}", current, latest)
            .chars()
            .count();
    let command_msg_len = 1 + command_msg.len();
    let notes_label_len = 1 + notes_label.len();
    let notes_url_len = 1 + notes_url.len();

    let max_len = command_msg_len
        .max(title_clean_len)
        .max(notes_label_len)
        .max(notes_url_len)
        + 1; // plus 1 for trailing space before right border

    let border = "─".repeat(max_len);
    let warning = crate::terminal_theme::ANSI_WARNING;
    let reset = crate::terminal_theme::ANSI_RESET;
    println!("{warning}╭{border}╮{reset}");

    let title_display = format!(
        " ✨ Update available! {}{}{} -> {}{}{}",
        crate::terminal_theme::ANSI_ACCENT_BOLD,
        current,
        warning,
        crate::terminal_theme::ANSI_ACCENT_BOLD,
        latest,
        warning
    );
    let padding1 = max_len - title_clean_len;
    println!(
        "{warning}│{title_display}{}{warning}│{reset}",
        " ".repeat(padding1)
    );

    let padding2 = max_len - command_msg_len;
    println!(
        "{warning}│ {text}{reset}{}{warning}│{reset}",
        " ".repeat(padding2),
        text = command_msg
    );

    println!("{warning}│{}{warning}│{reset}", " ".repeat(max_len));

    let padding4 = max_len - notes_label_len;
    println!(
        "{warning}│ {muted}{notes_label}{reset}{}{warning}│{reset}",
        " ".repeat(padding4),
        muted = crate::terminal_theme::ANSI_MUTED
    );

    let padding5 = max_len - notes_url_len;
    println!(
        "{warning}│ {accent}{notes_url}{reset}{}{warning}│{reset}",
        " ".repeat(padding5),
        accent = crate::terminal_theme::ANSI_ACCENT
    );

    println!("{warning}╰{border}╯{reset}\n");
}

/// Formats a persistent update card for the full-screen CLI transcript.
pub fn format_tui_update_notice(current: &str, latest: &str) -> String {
    let title = format!("✨ Update available! {current} -> {latest}");
    let rows = [
        title,
        "Run `mint update --approve` to update.".to_owned(),
        "Release notes: https://github.com/Entropy-Worlds/Mint/releases/latest".to_owned(),
    ];
    let inner_width = rows
        .iter()
        .map(|row| UnicodeWidthStr::width(row.as_str()))
        .max()
        .unwrap_or(0);
    let border = "─".repeat(inner_width + 2);
    let warning = crate::terminal_theme::ANSI_WARNING;
    let reset = crate::terminal_theme::ANSI_RESET;
    let mut card = format!("{warning}╭{border}╮{reset}\n");
    for (index, row) in rows.iter().enumerate() {
        let padding = inner_width.saturating_sub(UnicodeWidthStr::width(row.as_str()));
        let content = if index == 0 {
            format!("{}{row}{reset}", crate::terminal_theme::ANSI_ACCENT_BOLD)
        } else {
            row.clone()
        };
        card.push_str(&format!(
            "{warning}│ {content}{} {warning}│{reset}\n",
            " ".repeat(padding)
        ));
    }
    card.push_str(&format!("{warning}╰{border}╯{reset}"));
    card
}

fn compare_versions(left: &str, right: &str) -> i8 {
    let parse = |value: &str| {
        value
            .trim_start_matches('v')
            .split('-')
            .next()
            .unwrap_or_default()
            .split('.')
            .map(|part| part.parse::<u64>().unwrap_or(0))
            .collect::<Vec<_>>()
    };
    let left = parse(left);
    let right = parse(right);
    for index in 0..left.len().max(right.len()).max(3) {
        match left
            .get(index)
            .unwrap_or(&0)
            .cmp(right.get(index).unwrap_or(&0))
        {
            std::cmp::Ordering::Greater => return 1,
            std::cmp::Ordering::Less => return -1,
            std::cmp::Ordering::Equal => {}
        }
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skipped_version_survives_reload_but_does_not_hide_next_release() {
        let path = std::env::temp_dir().join(format!(
            "mint-update-preferences-{}.json",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&path);
        assert!(update_is_visible_at(&path, "2.0.0"));
        skip_version_at(&path, "2.0.0").unwrap();
        assert!(!update_is_visible_at(&path, "2.0.0"));
        assert!(update_is_visible_at(&path, "2.1.0"));
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn compares_semantic_versions() {
        assert_eq!(compare_versions("1.5.4", "1.6.0"), -1);
        assert_eq!(compare_versions("v2.0.0-alpha.1", "2.0.0"), 0);
    }

    #[test]
    fn test_write_and_read_cache() {
        let path = cache_path().unwrap();
        if path.exists() {
            let _ = std::fs::remove_file(&path);
        }
        assert!(get_cached_update_notice().is_none());
        assert!(write_cache("99.9.9").is_some());
        let notice = get_cached_update_notice();
        assert!(notice.is_some());
        let (_current, latest) = notice.unwrap();
        assert_eq!(latest, "99.9.9");
        let _ = std::fs::remove_file(&path);
    }
}
