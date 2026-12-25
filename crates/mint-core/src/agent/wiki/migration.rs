use std::collections::BTreeMap;

use crate::agent::memory::MemoryStore;

use super::format::project_slug;
use super::{WikiError, WikiStore};

const MIGRATION_SENTINEL_KEY: &str = "wiki_migrated_v1";

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct MigrationReport {
    pub already_migrated: bool,
    pub profile_migrated: bool,
    pub facts_migrated: usize,
    pub quarantined_migrated: usize,
}

/// One-time migration from legacy SQLite `user_profile` (`name`, `preferences`)
/// and `facts` into the Markdown LLM Wiki. Legacy SQLite rows are left intact
/// as a rollback safety net, guarded by `wiki_migrated_v1` in `user_profile`.
pub fn migrate_from_sqlite_if_needed(
    wiki: &WikiStore,
    memory: &MemoryStore,
) -> Result<MigrationReport, WikiError> {
    if let Ok(Some(flag)) = memory.get_profile(MIGRATION_SENTINEL_KEY)
        && flag == "true"
    {
        return Ok(MigrationReport {
            already_migrated: true,
            ..Default::default()
        });
    }

    let mut report = MigrationReport::default();

    // 1. Migrate user_profile (name & preferences) -> profile.md if profile.md is still empty
    let existing_profile = wiki.read_profile()?;
    let db_name = memory
        .get_profile("name")
        .ok()
        .flatten()
        .unwrap_or_default();
    let db_prefs = memory
        .get_profile("preferences")
        .ok()
        .flatten()
        .unwrap_or_default();

    if existing_profile.name.trim().is_empty()
        && existing_profile.preferences.trim().is_empty()
        && (!db_name.trim().is_empty() || !db_prefs.trim().is_empty())
    {
        wiki.write_profile(&db_name, &db_prefs)?;
        report.profile_migrated = true;
    }

    // 2. Migrate live facts into starter wiki pages / subagent inbox
    let all_facts = memory.list_facts(500).unwrap_or_default();
    if !all_facts.is_empty() {
        let mut user_lines: Vec<String> = Vec::new();
        let mut pref_lines: Vec<String> = Vec::new();
        let mut project_groups: BTreeMap<String, (String, Vec<String>)> = BTreeMap::new();
        let mut subagent_groups: BTreeMap<String, Vec<String>> = BTreeMap::new();

        for fact in all_facts {
            let body = fact.body.trim();
            if body.is_empty() {
                continue;
            }
            if let Some(agent) = fact.agent_id.as_deref().filter(|a| !a.trim().is_empty()) {
                subagent_groups
                    .entry(agent.to_string())
                    .or_default()
                    .push(format!("- {body}"));
                report.quarantined_migrated += 1;
                continue;
            }
            match fact.scope.as_str() {
                "preference" => {
                    pref_lines.push(format!("- {body}"));
                    report.facts_migrated += 1;
                }
                "project" => {
                    if let Some(path) = fact
                        .project_path
                        .as_deref()
                        .filter(|p| !p.trim().is_empty())
                    {
                        let slug = project_slug(path);
                        let entry = project_groups
                            .entry(slug)
                            .or_insert_with(|| (path.to_string(), Vec::new()));
                        entry.1.push(format!("- {body}"));
                        report.facts_migrated += 1;
                    } else {
                        user_lines.push(format!("- {body}"));
                        report.facts_migrated += 1;
                    }
                }
                _ => {
                    user_lines.push(format!("- {body}"));
                    report.facts_migrated += 1;
                }
            }
        }

        if !user_lines.is_empty() {
            let body = format!(
                "Migrated long-term user facts from legacy SQLite memory.\n\n{}",
                user_lines.join("\n")
            );
            wiki.write_page(
                "pages/user-notes.md",
                "User Notes",
                &["user".to_string(), "migrated".to_string()],
                "Personal facts and background migrated from SQLite memory",
                &body,
                "migrate",
            )?;
        }

        if !pref_lines.is_empty() {
            let body = format!(
                "Migrated user preferences from legacy SQLite memory.\n\n{}",
                pref_lines.join("\n")
            );
            wiki.write_page(
                "pages/preferences.md",
                "Preferences",
                &["preference".to_string(), "migrated".to_string()],
                "User workflow and communication preferences",
                &body,
                "migrate",
            )?;
        }

        for (slug, (workspace_path, lines)) in project_groups {
            let rel_path = format!("projects/{slug}/overview.md");
            let body = format!(
                "Workspace: `{workspace_path}`\n\nMigrated project notes from legacy SQLite memory.\n\n{}",
                lines.join("\n")
            );
            wiki.write_page(
                &rel_path,
                &format!("Project: {slug}"),
                &["project".to_string(), "migrated".to_string()],
                &format!("Project memory for {slug}"),
                &body,
                "migrate",
            )?;
        }

        for (agent, lines) in subagent_groups {
            let note = format!(
                "Migrated quarantined facts from subagent `{agent}`:\n\n{}",
                lines.join("\n")
            );
            wiki.append_inbox("migration", Some(&agent), None, &note)?;
        }
    }

    let _ = memory.set_profile(MIGRATION_SENTINEL_KEY, "true");
    Ok(report)
}
