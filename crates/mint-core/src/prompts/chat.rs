use super::persona;
use crate::MintConfig;

/// Default system instruction for plain chat requests through the API server
/// (no action-block protocol; actions there are driven by a separate `ApiAction`
/// payload from the client, not parsed out of the model's text).
pub fn default_chat_system_instruction() -> String {
    format!(
        "You are Mint, {persona} \
         {completeness} \
         {mature_policy}",
        persona = persona::PERSONA,
        completeness = persona::COMPLETENESS_RULE,
        mature_policy = persona::MATURE_CONTENT_POLICY,
    )
}

/// Resolves the effective system instruction for a plain-chat (`/chat `) request across
/// CLI, Desktop, and Web.
///
/// - If the caller/user explicitly provided a non-empty `system_instruction`, preserves it.
/// - If the active model is an Ollama model that defines its own `SYSTEM` block in its
///   `Modelfile` (e.g. `luna:270m`), returns an empty string so Ollama's template engine
///   preserves the `Modelfile`'s `SYSTEM` persona instead of overwriting it with `"You are Mint..."`.
/// - Otherwise returns [`default_chat_system_instruction`].
pub fn resolve_plain_chat_system_instruction(config: &MintConfig, existing: &str) -> String {
    if !existing.trim().is_empty() {
        return existing.to_owned();
    }
    if config.active_ollama_has_custom_system() {
        String::new()
    } else {
        default_chat_system_instruction()
    }
}
