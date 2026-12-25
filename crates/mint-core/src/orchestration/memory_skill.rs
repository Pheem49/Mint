use std::path::Path;

use super::*;

/// Hard ceiling on the stored `preferences` profile value. This text is
/// injected into the system prompt on every single turn (see
/// `append_memory_context`), so letting it grow without bound quietly
/// inflates the token cost and latency of every future conversation.
/// Enforced as a backstop even though the extraction prompt below also
/// asks the model to keep itself under this budget.
const MAX_PREFERENCES_CHARS: usize = 2500;

/// Budget for the always-injected `index.md` catalog block so the agent sees
/// every wiki page title + summary without bloating the prompt.
const MAX_WIKI_INDEX_CHARS: usize = 2000;

/// Combined budget for the `Remembered facts:` block. Like `MAX_PREFERENCES_CHARS`
/// this rides on every turn, so overflow is dropped oldest-first rather than
/// allowed to crowd out the actual task.
const MAX_FACTS_CHARS: usize = 1500;

/// How many of the newest facts are always kept when the list overflows the
/// budget, before relevance ranking fills the rest — so a fact the user stated
/// moments ago can never be bumped out by an older, more on-topic one.
const FACT_RECENCY_KEEP: usize = 5;

/// Renders the live [`Fact`] rows visible to `agent_id` (shared facts, plus that
/// subagent's own — see [`MemoryStore::live_facts_for_agent`]) and relevant to
/// `workspace`, as a bulleted block truncated to [`MAX_FACTS_CHARS`]. Returns
/// `None` when there is nothing stored.
///
/// Below the budget the output is every fact, newest first (unchanged). When it
/// overflows and `semantic` is set with a non-empty `query`, the overflow slot
/// is filled by the facts most similar to `query` rather than simply the next
/// newest ones. Shared by [`append_memory_context`] and `enrich_request`.
pub(crate) fn render_memory_facts(
    memory: &MemoryStore,
    workspace: Option<&str>,
    agent_id: Option<&str>,
    query: Option<&str>,
    semantic: bool,
) -> Option<String> {
    let facts = memory.live_facts_for_agent(workspace, agent_id).ok()?;
    if facts.is_empty() {
        return None;
    }

    let render_line = |fact: &crate::Fact| {
        let tag = if fact.scope == "project" {
            " (this project)"
        } else {
            ""
        };
        format!("- {}{}\n", fact.body.trim(), tag)
    };

    // Fast path: everything fits, emit as-is.
    let total: usize = facts.iter().map(|f| render_line(f).chars().count()).sum();
    if total <= MAX_FACTS_CHARS {
        let out = facts.iter().map(render_line).collect::<String>();
        let out = out.trim_end();
        return (!out.is_empty()).then(|| out.to_string());
    }

    // Overflow: keep the newest few, then fill the remaining budget — by
    // relevance to `query` when asked, otherwise by recency (the old behavior).
    let keep = FACT_RECENCY_KEEP.min(facts.len());
    let mut chosen: Vec<&crate::Fact> = facts[..keep].iter().collect();
    let mut used: usize = chosen.iter().map(|f| render_line(f).chars().count()).sum();

    let query_tokens = query.map(str::trim).filter(|q| !q.is_empty());
    let mut rest: Vec<&crate::Fact> = facts[keep..].iter().collect();
    if semantic
        && let Some(q) = query_tokens
        && let Ok(scored) = memory.live_facts_with_embedding(workspace, agent_id)
    {
        let qv = crate::search::text_embedding::fact_embedding_backend().embed(q);
        let score_of = |id: i64| {
            scored
                .iter()
                .find(|(f, _)| f.id == id)
                .map(|(_, v)| crate::search::text_embedding::cosine_similarity(&qv, v))
                .unwrap_or(f32::MIN)
        };
        rest.sort_by(|a, b| {
            score_of(b.id)
                .partial_cmp(&score_of(a.id))
                .unwrap_or(std::cmp::Ordering::Equal)
        });
    }

    for fact in rest {
        let line_len = render_line(fact).chars().count();
        if used + line_len > MAX_FACTS_CHARS {
            continue;
        }
        used += line_len;
        chosen.push(fact);
    }

    let out = chosen.iter().map(|f| render_line(f)).collect::<String>();
    let out = out.trim_end();
    (!out.is_empty()).then(|| out.to_string())
}

/// Renders the recent completed conversation history for `chat_id` into a formatted transcript
/// string, oldest turn first. Returns `None` if there is no prior history.
pub(crate) fn render_conversation_transcript(
    memory: &MemoryStore,
    chat_id: &str,
    limit: usize,
    max_chars: usize,
) -> Option<String> {
    let mut interactions = memory
        .recent_completed_interactions_for_chat(chat_id, limit)
        .ok()?;
    if interactions.is_empty() {
        return None;
    }
    interactions.reverse();
    let transcript = interactions
        .into_iter()
        .map(|item| {
            format!(
                "User: {}\nAssistant: {}",
                truncate_for_context(&item.user_text, max_chars),
                truncate_for_context(&item.ai_text, max_chars)
            )
        })
        .collect::<Vec<_>>()
        .join("\n\n");
    let transcript = transcript.trim();
    (!transcript.is_empty()).then(|| transcript.to_string())
}

/// Builds a structured list of alternating `User` and `Assistant` `ChatMessage`s
/// from the most recent completed interactions in `chat_id`.
/// This enables multi-turn conversation continuity for native tool-calling models
/// (Gemini, Claude, OpenAI, Ollama) by populating the request's `messages` array
/// rather than only flattening prior turns into the system prompt.
pub(crate) fn build_conversation_history_messages(
    memory: &MemoryStore,
    chat_id: &str,
    limit: usize,
    max_chars: usize,
) -> Vec<ChatMessage> {
    let Ok(mut interactions) = memory.recent_completed_interactions_for_chat(chat_id, limit) else {
        return Vec::new();
    };
    if interactions.is_empty() {
        return Vec::new();
    }
    interactions.reverse();

    let mut messages = Vec::with_capacity(interactions.len() * 2);
    for item in interactions {
        let user_text = truncate_for_context(item.user_text.trim(), max_chars);
        if user_text.is_empty() {
            continue;
        }
        let mut ai_text = truncate_for_context(item.ai_text.trim(), max_chars);
        if ai_text.is_empty() {
            ai_text = "(completed)".to_string();
        }
        messages.push(ChatMessage::text(ChatRole::User, user_text));
        messages.push(ChatMessage::text(ChatRole::Assistant, ai_text));
    }
    messages
}

/// Appends saved cross-session memory — the user's profile/preferences (Settings
/// → Memory) and this chat's recent interaction history — onto `system_prompt`.
/// Shared by the typed-chat agent loop and the Gemini Live bridge so a Live
/// session starts with the same "who is this user, what have we already
/// discussed" context instead of starting blank every call.
/// When `include_transcript` is false (e.g. native tool calling with structured
/// `native_messages`), the raw text transcript is omitted to avoid duplicating
/// context tokens.
/// Renders only the compact, static user profile block (`User Name` and `User Preferences & Profile`)
/// suitable for placing in the static system prompt without breaking provider KV/prompt caches
/// or leaking topic-specific facts across chat sessions.
pub(crate) fn render_static_profile_context(memory: &MemoryStore) -> Option<String> {
    let mut name = String::new();
    let mut preferences = String::new();

    if !cfg!(test)
        && let Ok(wiki) = crate::WikiStore::open_default()
        && let Ok(profile) = wiki.read_profile()
    {
        name = profile.name;
        preferences = profile.preferences;
    }

    if name.trim().is_empty()
        && let Ok(Some(db_name)) = memory.get_profile("name")
    {
        name = db_name;
    }
    if preferences.trim().is_empty()
        && let Ok(Some(db_pref)) = memory.get_profile("preferences")
    {
        preferences = db_pref;
    }

    let mut profile_instructions = String::new();
    if !name.trim().is_empty() {
        profile_instructions.push_str(&format!("User Name: {}\n", name.trim()));
    }
    if !preferences.trim().is_empty() {
        profile_instructions.push_str(&format!(
            "User Preferences & Profile:\n{}\n",
            truncate_for_context(preferences.trim(), MAX_PREFERENCES_CHARS)
        ));
    }
    let trimmed = profile_instructions.trim();
    (!trimmed.is_empty()).then(|| format!("User Profile Information:\n{trimmed}"))
}

/// Renders the compact LLM Wiki catalog (`index.md` + optional `.mint/wiki/index.md`)
/// so the agent knows what pages exist and can drill into any page via `memory_recall`.
pub(crate) fn render_wiki_index_context(workspace: Option<&str>) -> Option<String> {
    if cfg!(test) {
        return None;
    }
    let wiki = crate::WikiStore::open_default().ok()?;
    let index = wiki.read_index_for_prompt(workspace, MAX_WIKI_INDEX_CHARS);
    let trimmed = index.trim();
    if trimmed.is_empty() {
        return None;
    }
    Some(format!(
        "Long-term Memory Wiki Index (use `memory_recall` with `{{\"page\":\"pages/...\"}}` to read a page, or `memory_write` to update):\n{trimmed}"
    ))
}

pub(crate) fn append_memory_context(
    system_prompt: &mut String,
    memory: &MemoryStore,
    chat_id: &str,
    workspace: Option<&str>,
    query: Option<&str>,
    semantic_fact_recall: bool,
    include_transcript: bool,
) {
    if let Some(profile_block) = render_static_profile_context(memory) {
        *system_prompt = format!("{}\n\n{}", system_prompt.trim(), profile_block);
    }

    if let Some(wiki_index) = render_wiki_index_context(workspace) {
        *system_prompt = format!("{}\n\n{}", system_prompt.trim(), wiki_index);
    } else if cfg!(test)
        && let Some(facts) = render_memory_facts(
            memory,
            workspace,
            crate::subagent_name(chat_id),
            query,
            semantic_fact_recall,
        )
    {
        *system_prompt = format!("{}\n\nRemembered facts:\n{}", system_prompt.trim(), facts);
    }

    if include_transcript
        && let Some(transcript) = render_conversation_transcript(
            memory,
            chat_id,
            CONTEXT_LIMIT,
            MAX_CONTEXT_MESSAGE_CHARS,
        )
    {
        *system_prompt = format!(
            "{}\n\nRecent conversation context:\n{}",
            system_prompt.trim(),
            transcript
        );
    }
}

/// Returns true if `user_text` looks like it might contain a user name introduction
/// or profile/preference update worth running `auto_extract_and_update_memory` on.
/// Skips trivial greetings and small talk (`"hi"`, `"ok"`, `"what you name"`) so a
/// background LLM call isn't fired on every single conversational turn.
pub(super) fn looks_profile_worthy(user_text: &str) -> bool {
    let trimmed = user_text.trim();
    if trimmed.chars().count() < 10 {
        return false;
    }
    if looks_fact_worthy(trimmed) {
        return true;
    }
    let lowered = trimmed.to_lowercase();
    const PROFILE_MARKERS: &[&str] = &[
        "my name",
        "i am ",
        "i'm ",
        "call me",
        "prefer",
        "language",
        "style",
        "tone",
        "hobby",
        "hobbies",
        "ชื่อ",
        "เรียกฉัน",
        "เรียกผม",
        "เรียกพี่",
        "แทนตัวเอง",
        "ชอบ",
        "ไม่ชอบ",
        "ภาษา",
        "สไตล์",
    ];
    PROFILE_MARKERS.iter().any(|m| lowered.contains(m))
}

pub(super) fn should_run_background_profile_extraction(
    config: &MintConfig,
    user_text: &str,
) -> bool {
    !config.is_small_local_model() && looks_profile_worthy(user_text)
}

pub fn spawn_auto_memory_update(
    config: MintConfig,
    user_text: String,
    ai_text: String,
    workspace: Option<String>,
    chat_id: String,
) {
    if config.is_small_local_model() {
        return;
    }
    let run_profile = should_run_background_profile_extraction(&config, &user_text);
    let run_facts = config.auto_fact_extraction && looks_fact_worthy(&user_text);
    if !run_profile && !run_facts {
        return;
    }
    tokio::spawn(async move {
        if run_profile
            && let Err(e) = auto_extract_and_update_memory(&config, &user_text, &ai_text).await
        {
            crate::log_background_warning(format!("Auto memory update failed: {:?}", e));
        }
        // Second, independent background pass: pull any durable fact/preference/
        // decision the user just stated into the structured `facts` table so it
        // rides every future turn via `render_memory_facts`. Gated by both a
        // config toggle and a cheap keyword pre-filter so it doesn't add an LLM
        // call to every single turn — only ones that look like they carry
        // something worth remembering. See `looks_fact_worthy`.
        if !run_facts {
            return;
        }
        if let Err(e) = auto_extract_facts(
            &config,
            &user_text,
            &ai_text,
            workspace.as_deref(),
            &chat_id,
        )
        .await
        {
            crate::log_background_warning(format!("Auto fact extraction failed: {:?}", e));
        }
    });
}

/// Reflect on a completed task and present a concrete skill diff to the user.
/// The proposal runs within the turn so it uses the surface's approval channel.
pub(super) async fn auto_write_skill(
    config: &MintConfig,
    task: &str,
    summary: &str,
    root: &Path,
    existing_skills: &str,
    approve: &mut (dyn FnMut(&AgentApproval) -> Result<ApprovalOutcome, String> + Send),
) -> Result<Option<String>, OrchestrationError> {
    let system_instruction = r#"You propose instructions for user review and decide whether a just-completed
coding/agent task is worth turning into a reusable skill for future sessions.

A task is skill-worthy only if it was non-trivial (took real investigation or multiple
steps to solve) AND the solution generalizes beyond this one-off instance (a pattern,
workaround, command sequence, or gotcha that will plausibly recur). Do NOT save trivial
tasks, one-off questions, or anything already covered by an existing skill listed below
(reuse that skill's slug to update it instead of creating a near-duplicate).

If this task matches an existing workspace skill (full current content shown below under
"Existing workspace skill contents"), your "content" must be a genuine refinement/merge of
that current version — incorporate whatever is new and useful from this task, correct
anything this task's outcome shows was wrong, and keep everything still correct and worth
keeping. Do not silently discard existing content by writing a from-scratch replacement
that happens to reuse the same slug.

You must return strictly valid JSON with no other text, markers, or markdown, and do NOT
wrap it in ```json fences. Two shapes are allowed:

Not worth saving:
{"should_save": false}

Worth saving:
{
  "should_save": true,
  "slug": "kebab-case-name",
  "description": "one-line summary of when this skill applies",
  "content": "full SKILL.md body as markdown, starting with YAML frontmatter:\n---\ndescription: one-line summary\n---\nthen step-by-step reusable instructions"
}"#
        .to_string();

    let message = format!(
        "Existing skills already known (avoid duplicating these; reuse a slug below to update it instead):\n{}\n\nExisting workspace skill contents (reuse one of these exact slugs, shown as \"--- slug ---\", to refine that skill instead of creating a near-duplicate):\n{}\n\nTask:\n{}\n\nOutcome:\n{}",
        existing_skills,
        existing_workspace_skill_bodies(root),
        task,
        summary
    );

    let request = ChatRequest {
        message,
        system_instruction,
        chat_id: None,
        image_data_uri: None,
        audio_data_uri: None,
        video_data_uri: None,
        document_attachment: None,
        workspace_path: None,
        agent_id: None,
        plan_mode: false,
        pinned_mcp_server: None,
        messages: None,
        tools: None,
        temperature: config.temperature,
        ..Default::default()
    };

    let Some((response, _)) = send_background_chat(config, &request).await? else {
        return Ok(None);
    };
    let text_reply = response.text.trim();

    let clean_json = if text_reply.starts_with("```") {
        let lines: Vec<&str> = text_reply.lines().collect();
        let mut filtered = Vec::new();
        for line in lines {
            let trimmed = line.trim();
            if !trimmed.starts_with("```") {
                filtered.push(trimmed);
            }
        }
        filtered.join("\n")
    } else {
        text_reply.to_string()
    };

    let Ok(value) = serde_json::from_str::<serde_json::Value>(&clean_json) else {
        return Ok(None);
    };
    let Some(obj) = value.as_object() else {
        return Ok(None);
    };
    if !obj
        .get("should_save")
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
    {
        return Ok(None);
    }
    let (Some(slug), Some(content)) = (
        obj.get("slug").and_then(|v| v.as_str()),
        obj.get("content").and_then(|v| v.as_str()),
    ) else {
        return Ok(None);
    };

    let slug = slugify(slug);
    if slug.is_empty() {
        return Ok(None);
    }

    let skill_dir = root.join(".agents").join("skills").join(&slug);
    let skill_path = skill_dir.join("SKILL.md");

    // Computed here rather than trusted to the model's own arithmetic in its
    // JSON response — a running counter is exactly the kind of thing an LLM
    // has no reliable way to get right call after call, but reading the
    // previous file's own `revisions:` line (0 if this slug is brand new)
    // and adding one is trivial and always correct.
    let previous_revision = std::fs::read_to_string(&skill_path)
        .ok()
        .map(|previous| skill_revision(&previous))
        .unwrap_or(0);
    let content = set_skill_revision(content, previous_revision + 1);

    save_skill_proposal(config, root, &skill_path, &content, approve).map(Some)
}

/// Apply only the approved content, rechecking both policy and the current file.
fn save_skill_proposal(
    config: &MintConfig,
    root: &Path,
    path: &Path,
    content: &str,
    approve: &mut (dyn FnMut(&AgentApproval) -> Result<ApprovalOutcome, String> + Send),
) -> Result<String, OrchestrationError> {
    let edit = CodeEdit {
        path: path.to_owned(),
        content: content.to_owned(),
    };
    let proposal = propose_code_edits(root, std::slice::from_ref(&edit), config)
        .map_err(|e| OrchestrationError::Agent(e.to_string()))?;
    let outcome = approve(&AgentApproval::SkillWrite {
        path: path.to_string_lossy().into_owned(),
        content: content.to_owned(),
        diff: proposal.edits[0].diff.clone(),
    })
    .map_err(OrchestrationError::Agent)?;
    if outcome != ApprovalOutcome::Approved || run_control::cancelled() {
        return Ok(format!("Skill proposal was not saved: {}", path.display()));
    }
    apply_code_edits(root, &[edit], &proposal.approval_token, config)
        .map_err(|e| OrchestrationError::Agent(e.to_string()))?;
    Ok(format!(
        "Skill saved with your approval: {}",
        path.display()
    ))
}

/// Full current `SKILL.md` content of every existing workspace skill under
/// `<root>/.agents/skills/`, formatted for [`auto_write_skill`]'s reflection
/// prompt so the model can produce a genuine refinement of one instead of
/// blindly overwriting it from scratch. Deliberately separate from (and
/// richer than) `skills::learned_skills_context`'s general-purpose listing,
/// which intentionally keeps workspace skills to a Path+Status pointer to
/// save context budget on every ordinary agent turn — this one-off
/// reflection call can afford the real content, since `looks_skill_worthy`
/// already filtered for a task substantive enough to be worth the extra
/// tokens.
pub(super) fn existing_workspace_skill_bodies(root: &Path) -> String {
    let skills_dir = root.join(".agents").join("skills");
    let Ok(entries) = std::fs::read_dir(&skills_dir) else {
        return "(none yet)".to_string();
    };
    let mut bodies: Vec<(String, String)> = entries
        .flatten()
        .filter(|entry| entry.path().is_dir())
        .filter_map(|entry| {
            let slug = entry.file_name().to_string_lossy().into_owned();
            let content = std::fs::read_to_string(entry.path().join("SKILL.md")).ok()?;
            Some((slug, content))
        })
        .collect();
    if bodies.is_empty() {
        return "(none yet)".to_string();
    }
    bodies.sort_by(|a, b| a.0.cmp(&b.0));
    bodies
        .into_iter()
        .map(|(slug, content)| format!("--- {slug} ---\n{}", content.trim()))
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// Reads the `revisions: N` line from `content`'s YAML frontmatter (the
/// `---`-delimited block [`set_skill_revision`] maintains), defaulting to
/// `0` if there's no frontmatter or no such line yet. Mirrors
/// `skills::parse_skill_description`'s frontmatter-scanning style.
pub(super) fn skill_revision(content: &str) -> u32 {
    let trimmed = content.trim_start();
    let Some(rest) = trimmed.strip_prefix("---") else {
        return 0;
    };
    let Some(end_idx) = rest.find("---") else {
        return 0;
    };
    rest[..end_idx]
        .lines()
        .find_map(|line| line.trim().strip_prefix("revisions:")?.trim().parse().ok())
        .unwrap_or(0)
}

/// Sets `content`'s frontmatter `revisions:` line to `revision`, replacing
/// an existing one or adding a frontmatter block if `content` doesn't have
/// one (defensive — every skill this module writes always starts with one
/// per its own system prompt above, but a hand-edited `SKILL.md` might
/// not).
pub(super) fn set_skill_revision(content: &str, revision: u32) -> String {
    let trimmed = content.trim_start();
    if let Some(rest) = trimmed.strip_prefix("---")
        && let Some(end_idx) = rest.find("---")
    {
        let frontmatter = &rest[..end_idx];
        let after_closing_marker = &rest[end_idx + 3..];
        let mut lines: Vec<&str> = frontmatter
            .lines()
            .filter(|line| !line.trim_start().starts_with("revisions:"))
            .collect();
        let revision_line = format!("revisions: {revision}");
        lines.push(&revision_line);
        return format!("---{}\n---{}", lines.join("\n"), after_closing_marker);
    }
    format!("---\nrevisions: {revision}\n---\n\n{trimmed}")
}

/// Lowercases, replaces runs of non-alphanumeric characters with a single `-`, and
/// trims leading/trailing `-` — turns an arbitrary model-provided name into a safe
/// directory name under `.agents/skills/`.
pub(super) fn slugify(value: &str) -> String {
    let mut slug = String::with_capacity(value.len());
    let mut last_was_dash = false;
    for ch in value.chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
            last_was_dash = false;
        } else if !last_was_dash && !slug.is_empty() {
            slug.push('-');
            last_was_dash = true;
        }
    }
    if slug.ends_with('-') {
        slug.pop();
    }
    slug
}

pub async fn auto_extract_and_update_memory(
    config: &MintConfig,
    user_text: &str,
    ai_text: &str,
) -> Result<(), OrchestrationError> {
    let wiki = crate::WikiStore::open_from_config(config)
        .map_err(|e| OrchestrationError::Agent(e.to_string()))?;

    // Retrieve current profile values from profile.md
    let existing = wiki.read_profile().unwrap_or_default();
    let current_name = existing.name;
    let current_pref = existing.preferences;

    // System instruction for memory extraction
    let system_instruction = format!(
        r#"You are a background agent responsible for maintaining a user's profile memory.
Analyze the latest conversation turn below.
Determine if the user shared their name, nickname, or any preferences, hobbies, or instructions on how they want the assistant to behave (e.g. language, formatting preference, details).
Update the existing Profile Name and Profile Preferences accordingly.

The preferences list must stay a tight, deduplicated summary, not an ever-growing log:
- Do not just append the new fact to the end. Rewrite/reorganize the whole list each time.
- Merge similar or related points into a single bullet instead of listing near-duplicates separately.
- Drop preferences that are outdated, contradicted, or superseded by a newer statement in this turn.
- Keep the total under about {MAX_PREFERENCES_CHARS} characters. If you're close to the limit, tighten the phrasing of older or less important groups rather than dropping the newest information.

Do not add metadata (like "preferred name") unless it is a generic preference. Keep formatting simple (e.g. list style or bullet points).
You must return the updated profile strictly as a valid JSON object with keys:
- "name": (string) updated name or same if not changed.
- "preferences": (string) updated, consolidated preferences list or same if not changed.

Format the response strictly as valid JSON, with no other text, markers, or markdown.
Do NOT wrap the JSON in ```json ... ``` code blocks. Just output the raw JSON object.

Example response:
{{
  "name": "Pheem",
  "preferences": "Always explain code step-by-step. Prefers TypeScript. Default language is Thai."
}}"#
    );

    let message = format!(
        "Current Name: {}\nCurrent Preferences:\n{}\n\nLatest Turn:\nUser: {}\nAssistant: {}",
        current_name, current_pref, user_text, ai_text
    );

    let request = ChatRequest {
        message,
        system_instruction,
        chat_id: None,
        image_data_uri: None,
        audio_data_uri: None,
        video_data_uri: None,
        document_attachment: None,
        workspace_path: None,
        agent_id: None,
        plan_mode: false,
        pinned_mcp_server: None,
        messages: None,
        tools: None,
        temperature: config.temperature,
        max_tokens: Some(512),
        ..Default::default()
    };

    // Send the chat request to LLM
    let Some((response, _)) = send_background_chat(config, &request).await? else {
        return Ok(());
    };
    let text_reply = response.text.trim();

    // Attempt to parse the JSON response
    let clean_json = if text_reply.starts_with("```") {
        let lines: Vec<&str> = text_reply.lines().collect();
        let mut filtered = Vec::new();
        for line in lines {
            let trimmed = line.trim();
            if !trimmed.starts_with("```") {
                filtered.push(trimmed);
            }
        }
        filtered.join("\n")
    } else {
        text_reply.to_string()
    };

    if let Ok(value) = serde_json::from_str::<serde_json::Value>(&clean_json)
        && let Some(obj) = value.as_object()
    {
        let mut next_name = current_name.clone();
        let mut next_pref = current_pref.clone();
        let mut changed = false;

        if let Some(new_name) = obj.get("name").and_then(|v| v.as_str()) {
            let trimmed_name = new_name.trim();
            if !trimmed_name.is_empty() && trimmed_name != current_name {
                next_name = trimmed_name.to_string();
                changed = true;
            }
        }
        if let Some(new_pref) = obj.get("preferences").and_then(|v| v.as_str()) {
            let trimmed_pref = new_pref.trim();
            if !trimmed_pref.is_empty() && trimmed_pref != current_pref {
                next_pref = if trimmed_pref.chars().count() > MAX_PREFERENCES_CHARS {
                    truncate_for_context(trimmed_pref, MAX_PREFERENCES_CHARS)
                } else {
                    trimmed_pref.to_string()
                };
                changed = true;
            }
        }
        if changed {
            let _ = wiki.write_profile(&next_name, &next_pref);
        }
    }

    Ok(())
}

/// Ceiling on how many fact ops a single turn's extraction is allowed to apply.
/// A background LLM pass occasionally over-reads a chatty turn as five separate
/// "facts"; capping keeps one turn from flooding the always-injected
/// `Remembered facts:` block.
const MAX_FACT_OPS_PER_TURN: usize = 3;

#[cfg(test)]
const FACT_PROMOTE_SIMILARITY: f32 = 0.82;

/// Cheap, no-LLM pre-filter for [`auto_extract_facts`]: only turns whose user
/// message carries a durable-information signal (a stated preference, a naming,
/// a standing instruction, a project convention) are worth spending a second
/// background model call on. Mirrors [`super::looks_skill_worthy`]'s role as a
/// gate in front of a costlier reflection call. Matches English and Thai
/// markers, case-insensitively, and skips very short messages outright.
pub(super) fn looks_fact_worthy(user_text: &str) -> bool {
    let trimmed = user_text.trim();
    if trimmed.chars().count() < 15 {
        return false;
    }
    let lowered = trimmed.to_lowercase();
    const MARKERS: &[&str] = &[
        // English
        "prefer",
        "always",
        "never",
        "i use",
        "we use",
        "my ",
        "i'm ",
        "i am ",
        "call me",
        "remember",
        "from now on",
        "i like",
        "i hate",
        "i don't",
        "i do not",
        "the project uses",
        "this project uses",
        "make sure to",
        "don't ever",
        // Thai
        "ชอบ",
        "ไม่ชอบ",
        "ของฉัน",
        "เรียกฉันว่า",
        "จำไว้",
        "ต่อจากนี้",
        "ตั้งแต่นี้",
        "อย่า",
        "ทุกครั้ง",
        "เสมอ",
    ];
    MARKERS.iter().any(|marker| lowered.contains(marker))
}

/// Applies the `{"ops":[...]}` document produced by [`auto_extract_facts`] to
/// `store`. Pure and side-effect-contained (takes an explicit `store` so it is
/// unit-testable against a temp database) — never panics, silently drops any
/// malformed or disallowed op, and returns how many were actually applied.
///
/// `known_ids` is the set of fact ids that were shown to the model; a
/// `supersede` naming anything outside it is rejected as a hallucinated id.
///
/// `source_chat_id` decides ownership: a `"…::subagent::<name>"` id quarantines
/// every added fact to `<name>` ([`Fact::agent_id`]); an ordinary id adds shared
/// facts and, before each `add`, may instead *promote* a near-identical
/// quarantined fact (see [`FACT_PROMOTE_SIMILARITY`]).
#[cfg(test)]
pub(super) fn apply_fact_ops(
    store: &MemoryStore,
    ops_json: &str,
    workspace: Option<&str>,
    source_chat_id: &str,
    known_ids: &std::collections::HashSet<i64>,
) -> usize {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(ops_json) else {
        return 0;
    };
    let Some(ops) = value.get("ops").and_then(|v| v.as_array()) else {
        return 0;
    };

    let agent_id = crate::subagent_name(source_chat_id);

    let mut applied = 0usize;
    for op in ops.iter().take(MAX_FACT_OPS_PER_TURN) {
        let kind = op.get("op").and_then(|v| v.as_str()).unwrap_or_default();
        match kind {
            "add" => {
                let body = op
                    .get("body")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default()
                    .trim();
                if body.is_empty() {
                    continue;
                }
                let scope = op.get("scope").and_then(|v| v.as_str()).unwrap_or("user");
                if !matches!(scope, "user" | "preference" | "project") {
                    continue;
                }
                // A `project` fact is meaningless without a workspace to pin it
                // to — skip rather than silently reclassify it as global.
                let project_path = if scope == "project" {
                    match workspace {
                        Some(path) if !path.trim().is_empty() => Some(path),
                        _ => continue,
                    }
                } else {
                    None
                };

                // Main agent restating something a subagent already found:
                // promote the subagent's fact (keeps its provenance) instead of
                // inserting a near-duplicate into the shared pool.
                if agent_id.is_none()
                    && let Some(promoted_id) = best_promotion_candidate(store, workspace, body)
                    && store.promote_fact(promoted_id).unwrap_or(false)
                {
                    applied += 1;
                    continue;
                }

                if let Ok(Some(_)) = store.add_fact_for_agent(
                    scope,
                    project_path,
                    body,
                    Some(source_chat_id),
                    None,
                    agent_id,
                ) {
                    applied += 1;
                }
            }
            "supersede" => {
                let Some(old_id) = op.get("id").and_then(|v| v.as_i64()) else {
                    continue;
                };
                if !known_ids.contains(&old_id) {
                    continue;
                }
                let replacement = op
                    .get("replacement")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                // Re-file the replacement under the same scope/workspace/owner as
                // the fact it supersedes, so an updated project (or subagent)
                // fact keeps that classification.
                let (old_scope, old_project, old_agent) = store
                    .live_facts_for_agent(workspace, agent_id)
                    .ok()
                    .and_then(|facts| facts.into_iter().find(|f| f.id == old_id))
                    .map(|f| (f.scope, f.project_path, f.agent_id))
                    .unwrap_or_else(|| ("user".to_string(), None, agent_id.map(str::to_owned)));
                let new_id = match replacement {
                    Some(text) => store
                        .add_fact_for_agent(
                            &old_scope,
                            old_project.as_deref(),
                            text,
                            Some(source_chat_id),
                            None,
                            old_agent.as_deref(),
                        )
                        .ok()
                        .flatten(),
                    None => None,
                };
                if store.supersede_fact(old_id, new_id).is_ok() {
                    applied += 1;
                }
            }
            _ => {}
        }
    }
    applied
}

/// Id of the live quarantined fact whose stored embedding is closest to `body`,
/// if that similarity clears [`FACT_PROMOTE_SIMILARITY`]. Used by
/// [`apply_fact_ops`] to fold a main-agent restatement into an existing
/// subagent fact.
#[cfg(test)]
fn best_promotion_candidate(
    store: &MemoryStore,
    workspace: Option<&str>,
    body: &str,
) -> Option<i64> {
    let candidates = store.quarantined_facts_with_embedding(workspace).ok()?;
    let bv = crate::search::text_embedding::fact_embedding_backend().embed(body);
    candidates
        .iter()
        .map(|(fact, vec)| {
            (
                fact.id,
                crate::search::text_embedding::cosine_similarity(&bv, vec),
            )
        })
        .filter(|(_, score)| *score >= FACT_PROMOTE_SIMILARITY)
        .max_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))
        .map(|(id, _)| id)
}

/// Fire-and-forget 2-stage LLM Wiki capture:
/// 1. Extracts concise durable notes from the turn and appends them to `inbox/`
///    (or `inbox/subagents/<name>/` when running inside a subagent).
/// 2. When main `inbox/` reaches `config.wiki_inbox_compile_threshold`, compiles
///    pending inbox notes into structured wiki pages and refreshes `index.md`/`log.md`.
pub(super) async fn auto_extract_facts(
    config: &MintConfig,
    user_text: &str,
    ai_text: &str,
    workspace: Option<&str>,
    chat_id: &str,
) -> Result<(), OrchestrationError> {
    let wiki = crate::WikiStore::open_from_config(config)
        .map_err(|e| OrchestrationError::Agent(e.to_string()))?;
    let agent_id = crate::subagent_name(chat_id);
    let current_index = wiki.read_index_for_prompt(workspace, 1500);
    let workspace_line = match workspace {
        Some(path) if !path.trim().is_empty() => format!("Active workspace: {path}\n"),
        _ => String::new(),
    };

    let system_instruction = format!(
        r#"You are a lightweight background note-taker for a personal LLM Wiki.
Look at the latest conversation turn and decide whether the USER stated anything durable worth remembering:
a personal detail, standing preference, architectural/project decision, convention, or reusable insight.

Do NOT capture:
- One-off task chatter, transient debugging output, or trivial greetings.
- Speculative or uncertain statements.

{workspace_line}Current Wiki Index:
{current_index}

Return STRICTLY valid JSON, no prose, no ```json fences:
{{"notes": ["concise bullet 1", "concise bullet 2"]}}
Emit {{"notes": []}} if nothing qualifies. At most {MAX_FACT_OPS_PER_TURN} concise notes."#
    );

    let request = ChatRequest {
        message: format!("User: {user_text}\nAssistant: {ai_text}"),
        system_instruction,
        chat_id: None,
        image_data_uri: None,
        audio_data_uri: None,
        video_data_uri: None,
        document_attachment: None,
        workspace_path: None,
        agent_id: None,
        plan_mode: false,
        pinned_mcp_server: None,
        messages: None,
        tools: None,
        temperature: config.temperature,
        max_tokens: Some(384),
        ..Default::default()
    };

    let Some((response, _)) = send_background_chat(config, &request).await? else {
        return Ok(());
    };
    let clean_json = strip_json_fences(response.text.trim());
    if let Ok(value) = serde_json::from_str::<serde_json::Value>(&clean_json)
        && let Some(notes) = value.get("notes").and_then(|v| v.as_array())
    {
        let lines: Vec<String> = notes
            .iter()
            .take(MAX_FACT_OPS_PER_TURN)
            .filter_map(|n| n.as_str().map(str::trim).filter(|s| !s.is_empty()))
            .map(|s| format!("- {s}"))
            .collect();
        if !lines.is_empty() {
            let _ = wiki.append_inbox(chat_id, agent_id, workspace, &lines.join("\n"));
        }
    }

    // Stage 2: auto-compile main inbox when threshold is reached
    let threshold = config.wiki_inbox_compile_threshold.max(1);
    if agent_id.is_none() && wiki.main_inbox_count() >= threshold {
        let _ = compile_wiki_inbox(config, workspace).await;
    }

    Ok(())
}

fn strip_json_fences(raw: &str) -> String {
    if raw.starts_with("```") {
        raw.lines()
            .map(str::trim)
            .filter(|line| !line.starts_with("```"))
            .collect::<Vec<_>>()
            .join("\n")
    } else {
        raw.to_string()
    }
}

/// Compiles pending main `inbox/` notes (or a specific list of inbox IDs) into
/// structured wiki pages under `pages/` and `projects/<slug>/`, updates `index.md`
/// and `log.md`, and removes consumed inbox items.
pub async fn compile_wiki_inbox(
    config: &MintConfig,
    workspace: Option<&str>,
) -> Result<String, OrchestrationError> {
    let wiki = crate::WikiStore::open_from_config(config)
        .map_err(|e| OrchestrationError::Agent(e.to_string()))?;
    let pending: Vec<_> = wiki
        .list_inbox()
        .map_err(|e| OrchestrationError::Agent(e.to_string()))?
        .into_iter()
        .filter(|item| item.agent_id.is_none())
        .collect();
    if pending.is_empty() {
        return Ok("Wiki inbox is empty — nothing to compile.".to_string());
    }

    let schema = wiki.read_schema().unwrap_or_default();
    let index = wiki.read_index_for_prompt(workspace, 2500);
    let inbox_dump = pending
        .iter()
        .map(|item| {
            format!(
                "### Inbox `{}` (workspace: {})\n{}",
                item.id,
                item.workspace.as_deref().unwrap_or("global"),
                item.content
            )
        })
        .collect::<Vec<_>>()
        .join("\n\n");

    let system_instruction = format!(
        r#"You are the librarian maintaining an Obsidian-ready LLM Wiki.
Follow the schema conventions below and compile the pending inbox notes into clean, interlinked Markdown wiki pages.
Merge into existing pages listed in the index when a topic already exists; create new pages under `pages/<slug>.md` or `projects/<project-slug>/<topic>.md` when needed. Use `[[wikilinks]]` to cross-reference related pages.

Schema:
{schema}

Current Index:
{index}

Return STRICTLY valid JSON, no prose, no ```json fences:
{{
  "updates": [
    {{
      "path": "pages/topic.md",
      "title": "Topic Title",
      "tags": ["tag1"],
      "summary": "One-line summary for index.md",
      "body": "Full Markdown body (without YAML frontmatter)"
    }}
  ],
  "notes": "Brief summary of what was compiled"
}}"#
    );

    let request = ChatRequest {
        message: format!("Pending inbox items to compile:\n\n{inbox_dump}"),
        system_instruction,
        chat_id: None,
        image_data_uri: None,
        audio_data_uri: None,
        video_data_uri: None,
        document_attachment: None,
        workspace_path: None,
        agent_id: None,
        plan_mode: false,
        pinned_mcp_server: None,
        messages: None,
        tools: None,
        temperature: config.temperature,
        max_tokens: Some(2048),
        ..Default::default()
    };

    let Some((response, _)) = send_background_chat(config, &request).await? else {
        return Ok("Background LLM unavailable — inbox items kept for later compilation.".into());
    };
    let clean_json = strip_json_fences(response.text.trim());
    let parsed: serde_json::Value = serde_json::from_str(&clean_json).map_err(|e| {
        OrchestrationError::Agent(format!("Failed to parse wiki compile JSON: {e}"))
    })?;

    let mut updated_paths = Vec::new();
    if let Some(updates) = parsed.get("updates").and_then(|v| v.as_array()) {
        for upd in updates {
            let Some(path) = upd.get("path").and_then(|v| v.as_str()) else {
                continue;
            };
            let title = upd.get("title").and_then(|v| v.as_str()).unwrap_or("");
            let summary = upd.get("summary").and_then(|v| v.as_str()).unwrap_or("");
            let body = upd.get("body").and_then(|v| v.as_str()).unwrap_or("");
            if body.trim().is_empty() {
                continue;
            }
            let tags: Vec<String> = upd
                .get("tags")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|t| t.as_str().map(ToString::to_string))
                        .collect()
                })
                .unwrap_or_default();
            if let Ok(page) = wiki.write_page(path, title, &tags, summary, body, "ingest") {
                updated_paths.push(page.path);
            }
        }
    }

    let consumed_ids: Vec<String> = pending.into_iter().map(|i| i.id).collect();
    let _ = wiki.delete_inbox_items(&consumed_ids);

    let note = parsed
        .get("notes")
        .and_then(|v| v.as_str())
        .unwrap_or("Compiled inbox notes into wiki.");
    Ok(format!(
        "Compiled {} inbox item(s) -> updated {} page(s): {}\n{}",
        consumed_ids.len(),
        updated_paths.len(),
        if updated_paths.is_empty() {
            "(none)".to_string()
        } else {
            updated_paths.join(", ")
        },
        note
    ))
}

/// Copies a source document into `raw/` (immutable) and compiles its key takeaways
/// into the wiki.
pub async fn ingest_wiki_source(
    config: &MintConfig,
    workspace: Option<&str>,
    source_path: &Path,
) -> Result<String, OrchestrationError> {
    let wiki = crate::WikiStore::open_from_config(config)
        .map_err(|e| OrchestrationError::Agent(e.to_string()))?;
    let raw_dest = wiki
        .ingest_raw_file(source_path)
        .map_err(|e| OrchestrationError::Agent(e.to_string()))?;
    let raw_text = std::fs::read_to_string(&raw_dest)
        .map_err(|e| OrchestrationError::Agent(format!("Cannot read source file: {e}")))?;
    let truncated_source = truncate_for_context(&raw_text, 12_000);
    let file_name = raw_dest
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("source");

    wiki.append_inbox(
        "ingest",
        None,
        workspace,
        &format!("Source file `raw/{file_name}`:\n\n{truncated_source}"),
    )
    .map_err(|e| OrchestrationError::Agent(e.to_string()))?;

    compile_wiki_inbox(config, workspace).await
}

/// Promotes a specific inbox item (including quarantined subagent drafts) by moving
/// it into the main inbox and compiling it into the wiki.
pub async fn promote_wiki_inbox_item(
    config: &MintConfig,
    workspace: Option<&str>,
    inbox_id: &str,
) -> Result<String, OrchestrationError> {
    let wiki = crate::WikiStore::open_from_config(config)
        .map_err(|e| OrchestrationError::Agent(e.to_string()))?;
    let items = wiki
        .list_inbox()
        .map_err(|e| OrchestrationError::Agent(e.to_string()))?;
    let Some(target) = items.into_iter().find(|i| i.id == inbox_id) else {
        return Err(OrchestrationError::Agent(format!(
            "Inbox item not found: {inbox_id}"
        )));
    };
    wiki.append_inbox(
        "promote",
        None,
        target.workspace.as_deref().or(workspace),
        &target.content,
    )
    .map_err(|e| OrchestrationError::Agent(e.to_string()))?;
    let _ = wiki.delete_inbox_items(&[target.id]);
    compile_wiki_inbox(config, workspace).await
}

/// Runs both deterministic structural checks and an optional LLM semantic lint
/// across the wiki (contradictions, stale claims, orphans, broken links).
pub async fn run_wiki_lint(
    config: &MintConfig,
    workspace: Option<&str>,
) -> Result<String, OrchestrationError> {
    let wiki = crate::WikiStore::open_from_config(config)
        .map_err(|e| OrchestrationError::Agent(e.to_string()))?;
    let structural = wiki
        .lint_structural(workspace)
        .map_err(|e| OrchestrationError::Agent(e.to_string()))?;

    let mut report = String::new();
    report.push_str(&format!(
        "Wiki Health Check ({} pages, {} pending inbox items)\n",
        structural.total_pages, structural.pending_inbox
    ));
    if structural.broken_links.is_empty()
        && structural.orphan_pages.is_empty()
        && structural.empty_pages.is_empty()
    {
        report
            .push_str("- Structural checks: OK (no broken wikilinks, orphans, or empty pages).\n");
    } else {
        if !structural.broken_links.is_empty() {
            report.push_str("- Broken [[wikilinks]]:\n");
            for (src, target) in &structural.broken_links {
                report.push_str(&format!("  - `{src}` -> `[[{target}]]`\n"));
            }
        }
        if !structural.orphan_pages.is_empty() {
            report.push_str(&format!(
                "- Orphan pages (no inbound links): {}\n",
                structural.orphan_pages.join(", ")
            ));
        }
        if !structural.empty_pages.is_empty() {
            report.push_str(&format!(
                "- Empty pages: {}\n",
                structural.empty_pages.join(", ")
            ));
        }
    }

    let index = wiki.read_index_for_prompt(workspace, 3000);
    if !index.trim().is_empty() && !config.is_small_local_model() {
        let request = ChatRequest {
            message: format!("Wiki Index:\n{index}\n\nStructural findings:\n{report}"),
            system_instruction: "You are auditing a personal LLM Wiki. Briefly list any likely contradictions, duplicate topics to merge, missing high-value pages, or suggested next questions in 3-6 concise bullets.".to_string(),
            chat_id: None,
            image_data_uri: None,
            audio_data_uri: None,
            video_data_uri: None,
            document_attachment: None,
            workspace_path: None,
            agent_id: None,
            plan_mode: false,
            pinned_mcp_server: None,
            messages: None,
            tools: None,
            temperature: config.temperature,
            max_tokens: Some(512),
            ..Default::default()
        };
        if let Ok(Some((resp, _))) = send_background_chat(config, &request).await {
            let trimmed = resp.text.trim();
            if !trimmed.is_empty() {
                report.push_str("\nSemantic Lint Suggestions:\n");
                report.push_str(trimmed);
                report.push('\n');
            }
        }
    }

    let _ = wiki.append_log(
        "lint",
        "Wiki health check",
        &format!("{} pages checked", structural.total_pages),
    );
    Ok(report)
}

#[cfg(test)]
mod skill_approval_tests {
    use super::*;

    #[test]
    fn generated_skill_is_saved_only_after_approval_of_the_exact_diff() {
        let root =
            std::env::temp_dir().join(format!("mint-generated-skill-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let config = MintConfig {
            allowed_read_paths: vec![root.clone()],
            allowed_write_paths: vec![root.clone()],
            ..MintConfig::default()
        };
        let path = root.join(".agents/skills/example/SKILL.md");
        let content = "---\ndescription: example\nrevisions: 1\n---\nReusable instructions\n";
        for outcome in [
            ApprovalOutcome::Denied,
            ApprovalOutcome::Intercepted("later".into()),
        ] {
            save_skill_proposal(&config, &root, &path, content, &mut |approval| {
                match approval {
                    AgentApproval::SkillWrite {
                        content: proposed,
                        diff,
                        ..
                    } => {
                        assert_eq!(proposed, content);
                        assert!(diff.contains("+Reusable instructions"));
                    }
                    _ => panic!("skill proposal must use separate approval"),
                }
                Ok(outcome.clone())
            })
            .unwrap();
            assert!(!root.join(".agents").exists());
        }
        save_skill_proposal(&config, &root, &path, content, &mut |_| {
            Ok(ApprovalOutcome::Approved)
        })
        .unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), content);
        let updated = content.replace("revisions: 1", "revisions: 2");
        save_skill_proposal(&config, &root, &path, &updated, &mut |_| {
            Ok(ApprovalOutcome::Denied)
        })
        .unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), content);
        // A concurrent edit while the user is reviewing must never be overwritten.
        let result = save_skill_proposal(&config, &root, &path, &updated, &mut |_| {
            std::fs::write(&path, "Edited by the user").unwrap();
            Ok(ApprovalOutcome::Approved)
        });
        assert!(result.is_err());
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "Edited by the user"
        );
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[cfg(test)]
mod fact_extraction_tests {
    use super::*;
    use std::collections::HashSet;

    fn temp_store(name: &str) -> MemoryStore {
        let path = std::env::temp_dir().join(format!(
            "mint-fact-ops-{name}-{}.sqlite",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&path);
        MemoryStore::open(path)
    }

    fn ids_of(store: &MemoryStore) -> HashSet<i64> {
        store
            .live_facts(None)
            .unwrap()
            .into_iter()
            .map(|f| f.id)
            .collect()
    }

    #[test]
    fn looks_fact_worthy_gates_on_signal_and_length() {
        assert!(looks_fact_worthy(
            "I prefer tabs over spaces in every language"
        ));
        assert!(looks_fact_worthy("From now on, answer me in Thai please"));
        assert!(looks_fact_worthy("เรียกฉันว่าฟีมนะ ต่อจากนี้ตอบสั้น ๆ พอ"));
        assert!(!looks_fact_worthy("fix this failing test for me"));
        assert!(!looks_fact_worthy("run the build"));
        assert!(!looks_fact_worthy("prefer")); // too short even with a marker
    }

    #[test]
    fn looks_profile_worthy_skips_small_talk_and_small_local_models() {
        assert!(!looks_profile_worthy("hi"));
        assert!(!looks_profile_worthy("what you name"));
        assert!(!looks_profile_worthy("สวัสดีครับ"));
        assert!(!looks_profile_worthy("ok thanks"));
        assert!(looks_profile_worthy("My name is Pheem"));
        assert!(looks_profile_worthy("ฉันชื่อภีมนะ ชอบเขียน TypeScript"));
        assert!(looks_profile_worthy(
            "I prefer concise explanations in Thai"
        ));

        let mut small_cfg = MintConfig::default();
        small_cfg.ai_provider = "ollama".into();
        small_cfg.ollama_model = "luna:270m".into();
        assert!(!should_run_background_profile_extraction(
            &small_cfg,
            "My name is Pheem and I prefer TypeScript"
        ));

        let mut large_cfg = MintConfig::default();
        large_cfg.ai_provider = "gemini".into();
        large_cfg.gemini_model = "gemini-2.5-flash".into();
        assert!(should_run_background_profile_extraction(
            &large_cfg,
            "My name is Pheem and I prefer TypeScript"
        ));
        assert!(!should_run_background_profile_extraction(&large_cfg, "hi"));
    }

    #[test]
    fn apply_adds_user_facts_and_dedups_exact_bodies() {
        let store = temp_store("add");
        let json = r#"{"ops":[{"op":"add","scope":"user","body":"prefers Helix editor"}]}"#;
        assert_eq!(
            apply_fact_ops(&store, json, None, "cli", &HashSet::new()),
            1
        );
        // Re-applying the identical body is a silent no-op (dedup unique index).
        assert_eq!(
            apply_fact_ops(&store, json, None, "cli", &HashSet::new()),
            0
        );
        let live = store.live_facts(None).unwrap();
        assert_eq!(live.len(), 1);
        assert_eq!(live[0].body, "prefers Helix editor");
    }

    #[test]
    fn supersede_requires_a_known_id() {
        let store = temp_store("supersede");
        store
            .add_fact("user", None, "deploys on Fridays", None, None)
            .unwrap();
        let known = ids_of(&store);
        let old_id = *known.iter().next().unwrap();

        // Unknown id is rejected outright.
        let bogus = format!(
            r#"{{"ops":[{{"op":"supersede","id":{},"replacement":"x"}}]}}"#,
            old_id + 999
        );
        assert_eq!(apply_fact_ops(&store, &bogus, None, "cli", &known), 0);
        assert_eq!(store.live_facts(None).unwrap().len(), 1);

        // Known id supersedes and files the replacement.
        let good = format!(
            r#"{{"ops":[{{"op":"supersede","id":{old_id},"replacement":"never deploys on Fridays"}}]}}"#
        );
        assert_eq!(apply_fact_ops(&store, &good, None, "cli", &known), 1);
        let live = store.live_facts(None).unwrap();
        assert_eq!(live.len(), 1);
        assert_eq!(live[0].body, "never deploys on Fridays");
    }

    #[test]
    fn caps_at_three_ops_per_turn() {
        let store = temp_store("cap");
        let json = r#"{"ops":[
            {"op":"add","scope":"user","body":"fact one"},
            {"op":"add","scope":"user","body":"fact two"},
            {"op":"add","scope":"user","body":"fact three"},
            {"op":"add","scope":"user","body":"fact four"},
            {"op":"add","scope":"user","body":"fact five"}
        ]}"#;
        assert_eq!(
            apply_fact_ops(&store, json, None, "cli", &HashSet::new()),
            3
        );
        assert_eq!(store.live_facts(None).unwrap().len(), 3);
    }

    #[test]
    fn project_op_without_workspace_is_skipped() {
        let store = temp_store("project");
        let json = r#"{"ops":[{"op":"add","scope":"project","body":"uses pnpm"}]}"#;
        assert_eq!(
            apply_fact_ops(&store, json, None, "cli", &HashSet::new()),
            0
        );
        assert!(store.live_facts(None).unwrap().is_empty());

        // With a workspace it lands and is scoped to that path.
        assert_eq!(
            apply_fact_ops(&store, json, Some("/tmp/repo-a"), "cli", &HashSet::new()),
            1
        );
        assert!(
            store
                .live_facts(Some("/tmp/repo-a"))
                .unwrap()
                .iter()
                .any(|f| f.body == "uses pnpm")
        );
        assert!(store.live_facts(Some("/tmp/repo-b")).unwrap().is_empty());
    }

    #[test]
    fn malformed_json_applies_nothing() {
        let store = temp_store("malformed");
        assert_eq!(
            apply_fact_ops(&store, "not json", None, "cli", &HashSet::new()),
            0
        );
        assert_eq!(
            apply_fact_ops(&store, "{}", None, "cli", &HashSet::new()),
            0
        );
    }

    // --- Part A: semantic fact recall --------------------------------------

    #[test]
    fn semantic_recall_keeps_the_on_topic_buried_fact() {
        let store = temp_store("recall");
        // Needle first, so it is the oldest (last by `updated_at DESC, id DESC`)
        // and well outside the recency-kept window.
        store
            .add_fact(
                "user",
                None,
                "obscure note about flyctl deploys zqxj",
                None,
                None,
            )
            .unwrap();
        // Then plenty of distinct filler to blow past MAX_FACTS_CHARS.
        let filler = "the quick brown fox jumps over the lazy dog thoroughly and repeatedly";
        for i in 0..40 {
            store
                .add_fact("user", None, &format!("{filler} number {i}"), None, None)
                .unwrap();
        }
        assert!(store.live_facts(None).unwrap().len() > FACT_RECENCY_KEEP + 5);

        let query = "how do I deploy with flyctl on this machine";

        let with = render_memory_facts(&store, None, None, Some(query), true).unwrap();
        assert!(
            with.contains("flyctl deploys zqxj"),
            "semantic recall should surface the buried on-topic fact:\n{with}"
        );

        let without = render_memory_facts(&store, None, None, Some(query), false).unwrap();
        assert!(
            !without.contains("flyctl deploys zqxj"),
            "newest-first fill should have dropped the oldest fact:\n{without}"
        );
    }

    // --- Part B: per-agent scoping + promotion ----------------------------

    #[test]
    fn subagent_add_is_quarantined_then_visible_only_to_that_agent() {
        let store = temp_store("quarantine");
        let json = r#"{"ops":[{"op":"add","scope":"user","body":"the researcher trusts arxiv over blogs"}]}"#;
        assert_eq!(
            apply_fact_ops(
                &store,
                json,
                None,
                "cli::subagent::researcher",
                &HashSet::new()
            ),
            1
        );
        assert!(
            store.live_facts_for_agent(None, None).unwrap().is_empty(),
            "a subagent fact must not enter the shared pool"
        );
        let own = store
            .live_facts_for_agent(None, Some("researcher"))
            .unwrap();
        assert_eq!(own.len(), 1);
        assert_eq!(own[0].agent_id.as_deref(), Some("researcher"));
        assert!(
            store
                .live_facts_for_agent(None, Some("other"))
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn main_agent_restatement_promotes_instead_of_duplicating() {
        let store = temp_store("promote-auto");
        // Quarantined subagent fact.
        apply_fact_ops(
            &store,
            r#"{"ops":[{"op":"add","scope":"user","body":"user deploys the app using flyctl and fly io"}]}"#,
            None,
            "cli::subagent::explorer",
            &HashSet::new(),
        );
        let quarantined_id = store.quarantined_facts(None).unwrap()[0].id;

        // Main agent says essentially the same thing (heavy token overlap so the
        // hash embedding clears FACT_PROMOTE_SIMILARITY).
        let n = apply_fact_ops(
            &store,
            r#"{"ops":[{"op":"add","scope":"user","body":"user deploys the app using flyctl and fly io CLI"}]}"#,
            None,
            "cli",
            &HashSet::new(),
        );
        assert_eq!(n, 1);
        assert!(store.quarantined_facts(None).unwrap().is_empty());
        let shared = store.live_facts_for_agent(None, None).unwrap();
        assert_eq!(shared.len(), 1, "promoted, not duplicated");
        assert_eq!(shared[0].id, quarantined_id, "same row, provenance kept");

        // A clearly unrelated main-agent add still inserts a fresh row.
        apply_fact_ops(
            &store,
            r#"{"ops":[{"op":"add","scope":"user","body":"user keyboard layout is Dvorak"}]}"#,
            None,
            "cli",
            &HashSet::new(),
        );
        assert_eq!(store.live_facts_for_agent(None, None).unwrap().len(), 2);
    }

    #[test]
    fn promote_fact_only_touches_quarantined_rows() {
        let store = temp_store("promote-manual");
        let shared_id = store
            .add_fact("user", None, "shared already", None, None)
            .unwrap()
            .unwrap();
        assert_eq!(store.promote_fact(shared_id).unwrap(), false);

        apply_fact_ops(
            &store,
            r#"{"ops":[{"op":"add","scope":"user","body":"quarantined thing"}]}"#,
            None,
            "cli::subagent::plan",
            &HashSet::new(),
        );
        let qid = store.quarantined_facts(None).unwrap()[0].id;
        assert_eq!(store.promote_fact(qid).unwrap(), true);
        assert!(store.quarantined_facts(None).unwrap().is_empty());
        assert_eq!(store.live_facts_for_agent(None, None).unwrap().len(), 2);
    }
}
