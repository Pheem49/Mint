use std::path::Path;

use super::super::*;

/// Handles the subset of `execute_tool` actions related to misc.
/// Only called for actions `execute_tool` has already routed here, so the
/// fallback arm is unreachable in practice.
pub(in crate::orchestration) async fn execute(
    action: &str,
    input: &AgentInput,
    root: &Path,
    config: &MintConfig,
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
            let workspace_str = root.to_string_lossy();
            let page_target = if !input.page.trim().is_empty() {
                input.page.trim()
            } else if !input.path.trim().is_empty() && input.query.trim().is_empty() {
                input.path.trim()
            } else {
                ""
            };
            if !page_target.is_empty() {
                let wiki = crate::WikiStore::open_from_config(config)
                    .map_err(|e| OrchestrationError::Agent(e.to_string()))?;
                return match wiki.read_page(page_target, Some(workspace_str.as_ref())) {
                    Ok(page) => Ok(format!(
                        "[Wiki Page: {}]\n{}",
                        page.path, page.raw_content
                    )),
                    Err(e) => Ok(format!("Wiki page `{page_target}` not found: {e}")),
                };
            }
            let query = required(&input.query, "query")?;
            let Ok(memory) = MemoryStore::open_default() else {
                return Ok(format!("No memory found matching: {query}"));
            };
            execute_memory_recall_with_store_and_wiki(
                &memory,
                crate::WikiStore::open_from_config(config).ok().as_ref(),
                chat_id,
                Some(workspace_str.as_ref()),
                &query,
            )
        }
        "memory_write" => {
            let workspace_str = root.to_string_lossy();
            let wiki = crate::WikiStore::open_from_config(config)
                .map_err(|e| OrchestrationError::Agent(e.to_string()))?;
            let op = if !input.operation.trim().is_empty() {
                input.operation.trim().to_lowercase()
            } else {
                input.avatar_action.trim().to_lowercase()
            };
            let agent_id = crate::subagent_name(chat_id);
            let content = if !input.content.trim().is_empty() {
                input.content.trim()
            } else if !input.text.trim().is_empty() {
                input.text.trim()
            } else {
                input.message.trim()
            };

            // Subagents are sandboxed to `inbox/subagents/<name>/` (quarantine).
            if let Some(subagent) = agent_id {
                let note = if !content.is_empty() {
                    content.to_string()
                } else if !input.summary.trim().is_empty() {
                    input.summary.trim().to_string()
                } else {
                    return Err(OrchestrationError::Agent(
                        "memory_write requires non-empty `content`".into(),
                    ));
                };
                let saved = wiki
                    .append_inbox(chat_id, Some(subagent), Some(workspace_str.as_ref()), &note)
                    .map_err(|e| OrchestrationError::Agent(e.to_string()))?;
                return Ok(format!(
                    "Saved quarantined subagent note to `{}` for main-agent review/promotion.",
                    saved.display()
                ));
            }

            match op.as_str() {
                "write_page" | "write" | "update_page" | "" => {
                    let rel_path = if !input.path.trim().is_empty() {
                        input.path.trim().to_string()
                    } else if !input.page.trim().is_empty() {
                        input.page.trim().to_string()
                    } else if !input.title.trim().is_empty() {
                        crate::WikiStore::global_page_path(input.title.trim())
                    } else {
                        return Err(OrchestrationError::Agent(
                            "memory_write write_page requires `path` or `title`".into(),
                        ));
                    };
                    if content.is_empty() {
                        return Err(OrchestrationError::Agent(
                            "memory_write write_page requires `content`".into(),
                        ));
                    }
                    let page = wiki
                        .write_page(
                            &rel_path,
                            input.title.trim(),
                            &input.tags,
                            input.summary.trim(),
                            content,
                            "write",
                        )
                        .map_err(|e| OrchestrationError::Agent(e.to_string()))?;
                    Ok(format!(
                        "Updated wiki page `{}` (index.md and log.md refreshed).",
                        page.path
                    ))
                }
                "update_profile" | "profile" => {
                    let current = wiki.read_profile().unwrap_or_default();
                    let next_name = if !input.title.trim().is_empty() {
                        input.title.trim()
                    } else if !input.name.trim().is_empty() {
                        input.name.trim()
                    } else {
                        current.name.as_str()
                    };
                    let next_prefs = if !content.is_empty() {
                        content
                    } else {
                        current.preferences.as_str()
                    };
                    wiki.write_profile(next_name, next_prefs)
                        .map_err(|e| OrchestrationError::Agent(e.to_string()))?;
                    Ok("Updated `profile.md` in the LLM Wiki.".to_string())
                }
                "append_inbox" | "inbox" => {
                    if content.is_empty() {
                        return Err(OrchestrationError::Agent(
                            "memory_write append_inbox requires `content`".into(),
                        ));
                    }
                    wiki.append_inbox(chat_id, None, Some(workspace_str.as_ref()), content)
                        .map_err(|e| OrchestrationError::Agent(e.to_string()))?;
                    Ok("Appended note to wiki `inbox/`.".to_string())
                }
                "delete_page" | "delete" => {
                    let rel_path = if !input.path.trim().is_empty() {
                        input.path.trim()
                    } else {
                        required(&input.page, "path")?
                    };
                    wiki.delete_page(rel_path)
                        .map_err(|e| OrchestrationError::Agent(e.to_string()))?;
                    Ok(format!("Deleted wiki page `{rel_path}` and refreshed `index.md`."))
                }
                other => Err(OrchestrationError::Agent(format!(
                    "Unsupported memory_write action: {other}. Expected write_page, update_profile, append_inbox, or delete_page."
                ))),
            }
        }
        _ => unreachable!(
            "execute_tool routed an unhandled action into tools::misc::execute: {action}"
        ),
    }
}

#[cfg(test)]
pub(crate) fn execute_memory_recall_with_store(
    memory: &MemoryStore,
    chat_id: &str,
    workspace: Option<&str>,
    query: &str,
) -> Result<String, OrchestrationError> {
    execute_memory_recall_with_store_and_wiki(memory, None, chat_id, workspace, query)
}

pub(crate) fn execute_memory_recall_with_store_and_wiki(
    memory: &MemoryStore,
    wiki: Option<&crate::WikiStore>,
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
            | "wiki"
            | "index"
            | "name"
            | "who am i"
            | "โปรไฟล์"
            | "ชื่อ"
            | "ความจำ"
    );
    let mut sections: Vec<String> = Vec::new();

    // 0. User Profile (`profile.md` or legacy `user_profile`)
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

    // 1. LLM Wiki Pages (primary long-term memory)
    if let Some(wiki_store) = wiki {
        if is_general_profile_query {
            let idx = wiki_store.read_index_for_prompt(workspace, 2000);
            if !idx.trim().is_empty() {
                sections.push(format!("[LLM Wiki Index]\n{idx}"));
            }
        }
        if let Ok(hits) = wiki_store.search(query_trimmed, workspace, 6)
            && !hits.is_empty()
        {
            let formatted = hits
                .into_iter()
                .map(|h| {
                    let scope = if h.is_repo_local { "repo wiki" } else { "wiki" };
                    format!("- `{}` ({scope}) — **{}**: {}", h.path, h.title, h.snippet)
                })
                .collect::<Vec<_>>()
                .join("\n");
            sections.push(format!("[LLM Wiki Matches]\n{formatted}"));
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
