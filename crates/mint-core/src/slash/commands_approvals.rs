//! `/approvals`: what may run without asking.
use super::{SlashChoice, SlashEffect, SlashResponse, error, message};
use crate::approval_policy::{ApprovalMode, MODE_KEY, SANDBOX_KEY, sandbox_auto_allow};
use crate::{MintConfig, PermissionDecision};

const USAGE: &str =
    "Usage: /approvals [ask|accept-edits|auto|sandbox on|sandbox off|rules|forget <number>]";

pub(super) fn cmd_approvals(rest: &str, config: &mut MintConfig) -> SlashResponse {
    let words: Vec<_> = rest.split_whitespace().collect();
    match words.as_slice() {
        [] => choices(config),
        ["rules"] => rules(config),
        ["forget", number] => forget(number, config),
        ["sandbox", state @ ("on" | "off")] => {
            let on = *state == "on";
            config
                .extra
                .insert(SANDBOX_KEY.into(), serde_json::Value::Bool(on));
            applied(if on {
                "🔐 Commands that run inside the sandbox **no longer ask**. They can change files in \
                 the workspace and temporary folders only, and have no network. Deleting, pushing \
                 and leaving the sandbox still ask. Applies from your next message."
            } else {
                "🔐 The sandbox no longer skips approvals. Applies from your next message."
            })
        }
        [mode] => match ApprovalMode::parse(mode) {
            Some(mode) => {
                config
                    .extra
                    .insert(MODE_KEY.into(), serde_json::Value::from(mode.as_str()));
                applied(&format!(
                    "🔐 Approvals: **{}**. {}. Applies from your next message.",
                    mode.label(),
                    mode.description()
                ))
            }
            None => error(USAGE),
        },
        _ => error(USAGE),
    }
}

fn applied(markdown: &str) -> SlashResponse {
    SlashResponse::Applied {
        markdown: markdown.into(),
        effects: vec![SlashEffect::ConfigChanged],
    }
}

fn choices(config: &MintConfig) -> SlashResponse {
    let current = ApprovalMode::from_config(config);
    let sandbox = sandbox_auto_allow(config);
    let mut options: Vec<_> = ApprovalMode::ALL
        .into_iter()
        .map(|mode| SlashChoice {
            label: format!(
                "{} — {}{}",
                mode.label(),
                mode.description(),
                if mode == current { " (current)" } else { "" }
            ),
            value: mode.as_str().into(),
        })
        .collect();
    options.push(if sandbox {
        SlashChoice {
            label: "Sandbox — ask again before sandboxed commands (now: don't ask)".into(),
            value: "sandbox off".into(),
        }
    } else {
        SlashChoice {
            label: "Sandbox — don't ask before commands confined to the workspace".into(),
            value: "sandbox on".into(),
        }
    });
    options.push(SlashChoice {
        label: format!("Saved rules ({})", config.permission_rules.len()),
        value: "rules".into(),
    });
    SlashResponse::NeedsChoice {
        command: "/approvals".into(),
        title: "🔐 What may run without asking?".into(),
        options,
    }
}

fn rules(config: &MintConfig) -> SlashResponse {
    if config.permission_rules.is_empty() {
        return message(
            "No saved rules. Choose “always in this project” on an approval to add one.",
        );
    }
    let mut lines = vec!["**Saved rules**\n".to_string()];
    for (index, rule) in config.permission_rules.iter().enumerate() {
        let decision = match rule.decision {
            PermissionDecision::Allow => "allow",
            PermissionDecision::Deny => "deny",
        };
        let place = rule.project_root.as_ref().map_or_else(
            || "everywhere".to_string(),
            |root| format!("in `{}`", root.display()),
        );
        lines.push(format!(
            "{}. {decision} `{}` ({}) {place}",
            index + 1,
            rule.pattern,
            rule.tool
        ));
    }
    lines.push("\nRemove one with `/approvals forget <number>`.".into());
    message(lines.join("\n"))
}

fn forget(number: &str, config: &mut MintConfig) -> SlashResponse {
    match number.parse::<usize>() {
        Ok(number) if (1..=config.permission_rules.len()).contains(&number) => {
            let rule = config.permission_rules.remove(number - 1);
            crate::approval_policy::forget(&rule);
            applied(&format!("🔐 Forgot `{}`.", rule.pattern))
        }
        _ => error("No rule with that number. See `/approvals rules`."),
    }
}
