use std::path::Path;

use super::super::*;

/// Handles the subset of `execute_tool` actions related to misc.
/// Only called for actions `execute_tool` has already routed here, so the
/// fallback arm is unreachable in practice.
pub(in crate::orchestration) async fn execute(
    action: &str,
    input: &AgentInput,
    root: &Path,
    _config: &MintConfig,
    chat_id: &str,
    _approve_cb: &mut (dyn FnMut(&AgentApproval) -> Result<ApprovalOutcome, String> + Send),
) -> Result<String, OrchestrationError> {
    match action {
        "weather" => {
            let city = if !input.city.trim().is_empty() {
                input.city.trim()
            } else if !input.query.trim().is_empty() {
                input.query.trim()
            } else if !input.path.trim().is_empty() {
                input.path.trim()
            } else {
                "Thailand"
            };
            match crate::weather::weather(city).await {
                Ok(report) => Ok(format!(
                    "{}\n\nNote: Weather lookup succeeded. In your finish summary, you MUST include the exact ```weather_json ... ``` code block from above in your response so the user sees the weather card UI.",
                    report.data
                )),
                Err(e) => Ok(format!("Weather lookup failed for {city}: {e}")),
            }
        }
        "stock" => {
            let symbol = if !input.query.trim().is_empty() {
                input.query.trim()
            } else if !input.name.trim().is_empty() {
                input.name.trim()
            } else if !input.path.trim().is_empty() {
                input.path.trim()
            } else {
                "AAPL"
            };
            match crate::stock::stock(symbol).await {
                Ok(report) => Ok(format!(
                    "{}\n\nNote: Stock lookup succeeded. In your finish summary, you MUST include the exact ```stock_json ... ``` code block from above in your response so the user sees the stock card UI.",
                    report.data
                )),
                Err(e) => Ok(format!("Stock lookup failed for {symbol}: {e}")),
            }
        }
        "calculation" => {
            let expr = if !input.expression.trim().is_empty() {
                input.expression.trim()
            } else if !input.query.trim().is_empty() {
                input.query.trim()
            } else if !input.command.trim().is_empty() {
                input.command.trim()
            } else {
                "0"
            };
            match crate::calculation::calculate(expr) {
                Ok(report) => Ok(format!(
                    "{}\n\nNote: Calculation succeeded. In your finish summary, you MUST include the exact ```calculation_json ... ``` code block from above in your response so the user sees the calculation card UI.",
                    report.data
                )),
                Err(e) => Ok(format!("Calculation failed for {expr}: {e}")),
            }
        }
        "memory_recall" => {
            let query = required(&input.query, "query")?;
            let Ok(memory) = MemoryStore::open_default() else {
                return Ok(format!("No memory found matching: {query}"));
            };
            let workspace_str = root.to_string_lossy();
            execute_memory_recall_with_store(&memory, chat_id, Some(workspace_str.as_ref()), &query)
        }
        _ => unreachable!(
            "execute_tool routed an unhandled action into tools::misc::execute: {action}"
        ),
    }
}

pub(crate) fn execute_memory_recall_with_store(
    memory: &MemoryStore,
    chat_id: &str,
    workspace: Option<&str>,
    query: &str,
) -> Result<String, OrchestrationError> {
    let query_trimmed = query.trim();
    let query_lower = query_trimmed.to_lowercase();
    let query_tokens: Vec<&str> = query_lower
        .split(|c: char| !c.is_alphanumeric())
        .filter(|t| t.chars().count() >= 2)
        .collect();
    let is_general_profile_query = matches!(
        query_lower.as_str(),
        "profile"
            | "user profile"
            | "preferences"
            | "facts"
            | "memory"
            | "name"
            | "who am i"
            | "โปรไฟล์"
            | "ชื่อ"
            | "ความจำ"
    );
    let mut sections: Vec<String> = Vec::new();

    // 0. User Profile (`user_profile` table: name & preferences)
    if let Some(profile_block) = render_static_profile_context(memory) {
        let profile_lower = profile_block.to_lowercase();
        let profile_matches = is_general_profile_query
            || profile_lower.contains(&query_lower)
            || (!query_tokens.is_empty()
                && query_tokens.iter().any(|tok| profile_lower.contains(tok)));
        if profile_matches {
            sections.push(format!("[User Profile]\n{profile_block}"));
        }
    }

    // 1. Long-term Remembered Facts (`facts` table)
    if let Ok(facts) = memory.live_facts_for_agent(workspace, crate::subagent_name(chat_id))
        && !facts.is_empty()
    {
        let format_fact = |f: &crate::Fact| {
            let tag = if f.scope == "project" {
                " (this project)"
            } else {
                ""
            };
            format!("- {}{}", f.body.trim(), tag)
        };
        let mut matching_facts: Vec<String> = facts
            .iter()
            .filter(|f| {
                if is_general_profile_query {
                    return true;
                }
                let body_lower = f.body.to_lowercase();
                body_lower.contains(&query_lower)
                    || (!query_tokens.is_empty()
                        && query_tokens.iter().any(|tok| body_lower.contains(tok)))
            })
            .take(10)
            .map(format_fact)
            .collect();

        // If no direct token match, rank via embedding cosine similarity with a relevance threshold
        if matching_facts.is_empty()
            && !query_trimmed.is_empty()
            && let Ok(scored) =
                memory.live_facts_with_embedding(workspace, crate::subagent_name(chat_id))
        {
            let qv = crate::search::text_embedding::fact_embedding_backend().embed(query_trimmed);
            let mut ranked: Vec<(&crate::Fact, f32)> = scored
                .iter()
                .map(|(f, vec)| {
                    (
                        f,
                        crate::search::text_embedding::cosine_similarity(&qv, vec),
                    )
                })
                .filter(|(_, sim)| *sim >= 0.20)
                .collect();
            ranked.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
            for (f, _) in ranked.into_iter().take(5) {
                matching_facts.push(format_fact(f));
            }
        }

        if !matching_facts.is_empty() {
            sections.push(format!("[Remembered Facts]\n{}", matching_facts.join("\n")));
        }
    }

    // 2. Past Conversations (FTS5 BM25 + Unicode-aware substring across current & past sessions)
    let mut conv_results = Vec::new();
    let mut seen_ids = std::collections::HashSet::new();
    let format_hit = |item: &crate::InteractionMemory| {
        let scope_label = if item.chat_id == chat_id {
            "this chat"
        } else {
            "past session"
        };
        format!(
            "[{} · {}] You: {}\nAssistant: {}",
            &item.created_at[..16.min(item.created_at.len())],
            scope_label,
            truncate_for_context(&item.user_text, 250),
            truncate_for_context(&item.ai_text, 250),
        )
    };

    if let Ok(in_chat_hits) = memory.recall_interactions(chat_id, query_trimmed, 0, 5) {
        for item in in_chat_hits {
            if seen_ids.insert(item.id) {
                conv_results.push(format_hit(&item));
            }
        }
    }

    if let Ok(global_hits) = memory.recall_interactions_global(query_trimmed, 5) {
        for item in global_hits {
            if conv_results.len() >= 6 {
                break;
            }
            if seen_ids.insert(item.id) {
                conv_results.push(format_hit(&item));
            }
        }
    }

    if !conv_results.is_empty() {
        sections.push(format!(
            "[Past Conversations]\n{}",
            conv_results.join("\n\n")
        ));
    }

    // 3. Learned Skills
    if let Ok(skills) = memory.learned_skills(20) {
        let mut skill_results = Vec::new();
        for skill in &skills {
            if skill.content.to_lowercase().contains(&query_lower)
                || skill.name.to_lowercase().contains(&query_lower)
            {
                skill_results.push(format!(
                    "[Skill: {}]\nDescription: {}\nPath: {}\nRead through read_file before using this skill.",
                    skill.name,
                    skill.description.as_deref().unwrap_or("No description provided"),
                    skill.source_path
                ));
            }
        }
        if !skill_results.is_empty() {
            sections.push(format!("[Learned Skills]\n{}", skill_results.join("\n\n")));
        }
    }

    if sections.is_empty() {
        Ok(format!("No memory found matching: {query}"))
    } else {
        Ok(sections.join("\n\n"))
    }
}
