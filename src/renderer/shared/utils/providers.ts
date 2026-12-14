/**
 * shared/utils/providers.ts
 * Provider label & model resolution helpers — shared by Desktop and Web (ChatPanel, Co-op, Settings).
 */

import { getModelMetadata, hasNativeThinkingSupport } from '../constants/models'

/** Minimal shape needed — matches the full ChatResponse in both tauri.ts files. */
interface ProviderResponse {
  provider: string
  fallbackProvider?: string | null
  fallbackReason?: string | null
}

export function badge(provider: string, model: string): string {
  return [provider, model].filter(Boolean).join(' / ')
}

export function providerLabel(provider: string): string {
  if (!provider) return 'Primary provider'
  const normalized = provider.startsWith('custom:') ? provider.replace(/^custom:/, '') : provider
  switch (normalized.toLowerCase()) {
    case 'gemini':       return 'Gemini'
    case 'openai':       return 'OpenAI'
    case 'opencode':     return 'OpenCode'
    case 'openrouter':   return 'OpenRouter'
    case 'deepseek':     return 'DeepSeek'
    case 'anthropic':    return 'Claude'
    case 'huggingface':  return 'Hugging Face'
    case 'local_openai': return 'Local OpenAI'
    case 'ollama':       return 'Ollama'
    case 'groq':         return 'Groq'
    default:             return normalized.charAt(0).toUpperCase() + normalized.slice(1)
  }
}

export function fallbackNotice(
  response: ProviderResponse | null | undefined,
): string {
  if (!response?.fallbackProvider) return ''
  const reasonText = response.fallbackReason ? ` (${response.fallbackReason})` : ''
  return `${providerLabel(response.fallbackProvider)} unavailable${reasonText}, fell back to ${providerLabel(response.provider)}.`
}

export interface ProviderAuthBadgeInfo {
  method: 'api_key' | 'oauth' | 'cli'
  shortLabel: string
  fullLabel: string
}

/**
 * Returns the active authentication mode badge for providers that support
 * API Key / OAuth Subscription / CLI Bridge authentication.
 */
export function providerAuthBadge(
  provider: string,
  config?: {
    geminiAuthMethod?: string
    openaiAuthMethod?: string
    anthropicAuthMethod?: string
    opencodeAuthMethod?: string
  } | null,
): ProviderAuthBadgeInfo | null {
  const p = (provider || '').trim().toLowerCase()
  if (p === 'gemini') {
    const mode = (config?.geminiAuthMethod || 'api_key').toLowerCase()
    if (mode === 'cli') {
      return { method: 'cli', shortLabel: 'agy / CLI', fullLabel: 'agy / Gemini CLI' }
    }
    if (mode === 'oauth') {
      return { method: 'oauth', shortLabel: 'Google OAuth', fullLabel: 'Google Account (OAuth)' }
    }
    return { method: 'api_key', shortLabel: 'API Key', fullLabel: 'API Key' }
  }
  if (p === 'openai') {
    const mode = (config?.openaiAuthMethod || 'api_key').toLowerCase()
    if (mode === 'cli') {
      return { method: 'cli', shortLabel: 'Codex CLI', fullLabel: 'Codex CLI' }
    }
    return { method: 'api_key', shortLabel: 'API Key', fullLabel: 'API Key' }
  }
  if (p === 'anthropic') {
    const mode = (config?.anthropicAuthMethod || 'api_key').toLowerCase()
    if (mode === 'cli') {
      return { method: 'cli', shortLabel: 'Claude CLI', fullLabel: 'Claude Code CLI' }
    }
    return { method: 'api_key', shortLabel: 'API Key', fullLabel: 'API Key' }
  }
  if (p === 'opencode') {
    const mode = (config?.opencodeAuthMethod || 'cli').toLowerCase()
    if (mode === 'api_key') {
      return { method: 'api_key', shortLabel: 'API Key', fullLabel: 'API Key' }
    }
    return { method: 'cli', shortLabel: 'OpenCode CLI', fullLabel: 'OpenCode CLI' }
  }
  return null
}

/** Formats a thinking effort identifier (`low`, `medium`, `high`, `extra_high`) for UI display. */
export function formatEffortDisplay(effort?: string): string {
  if (!effort) return 'Medium'
  const lower = effort.toLowerCase().replace(/[- ]/g, '_')
  if (lower === 'low') return 'Low'
  if (lower === 'high') return 'High'
  if (lower === 'extra_high' || lower === 'extra') return 'Extra High'
  return 'Medium'
}

/** Full display name for a provider (matching ModelSelectorPopover section headings). */
export function providerFullDisplayName(provider: string, settingsConfig?: any): string {
  if (!provider) return 'Primary Provider'
  if (provider.startsWith('custom:')) {
    const id = provider.replace(/^custom:/, '')
    const cp = (settingsConfig?.customProviders ?? []).find(
      (p: any) => p.id === id,
    )
    return cp?.displayName || cp?.name || id
  }
  switch (provider.toLowerCase()) {
    case 'gemini':       return 'Google Gemini'
    case 'anthropic':    return 'Anthropic Claude'
    case 'openai':       return 'OpenAI'
    case 'opencode':     return 'OpenCode'
    case 'openrouter':   return 'OpenRouter'
    case 'deepseek':     return 'DeepSeek'
    case 'huggingface':  return 'Hugging Face'
    case 'local_openai': return 'LM Studio / Local'
    case 'ollama':       return 'Ollama'
    case 'groq':         return 'Groq'
    default:             return providerLabel(provider)
  }
}

/**
 * Resolves the configured default model ID for `provider` from `settingsConfig`.
 * Mirrors `MintConfig::active_model` and `ChatPanel`'s active model lookup.
 */
export function getConfiguredModelForProvider(provider: string, settingsConfig: any): string {
  if (!settingsConfig || !provider) return ''
  switch (provider) {
    case 'gemini':
      return settingsConfig.geminiModel || ''
    case 'openai':
      return settingsConfig.openaiModel || ''
    case 'opencode':
      return settingsConfig.opencodeModel || (settingsConfig.opencodeAuthMethod === 'api_key' ? 'big-pickle' : '')
    case 'openrouter':
      return settingsConfig.openrouterModel || ''
    case 'deepseek':
      return settingsConfig.deepseekModel || ''
    case 'anthropic':
      return settingsConfig.anthropicModel || ''
    case 'huggingface':
      return settingsConfig.hfModel || ''
    case 'local_openai':
      return settingsConfig.localModelName || ''
    case 'ollama':
      return settingsConfig.ollamaModel || ''
    default:
      if (provider.startsWith('custom:')) {
        const id = provider.replace(/^custom:/, '')
        const cp = (settingsConfig.customProviders ?? []).find((p: any) => p.id === id)
        return (settingsConfig.customModelSelections ?? {})[id] ?? cp?.models?.[0]?.modelId ?? ''
      }
      return ''
  }
}

export interface ResolvedModelThinking {
  supported: boolean
  hasNative: boolean
  enabled: boolean
  effort: string
  effortLabel: string
}

/**
 * Resolves whether thinking is enabled and what effort level applies for `(model, provider)`.
 * Mirrors `MintConfig::resolved_thinking_*` (case-insensitive `modelThinkingConfigs` lookup).
 */
export function resolveModelThinkingConfig(
  model: string,
  provider: string,
  settingsConfig: any,
  overrides?: Record<string, { enabled?: boolean; effort?: string }>,
): ResolvedModelThinking {
  const cleanModel = (model || '').trim()
  if (!cleanModel) {
    return { supported: false, hasNative: false, enabled: false, effort: 'medium', effortLabel: 'Medium' }
  }
  const meta = getModelMetadata(cleanModel, provider)
  const hasNative = hasNativeThinkingSupport(cleanModel, provider)
  if (!meta.supportsThinking) {
    return { supported: false, hasNative: false, enabled: false, effort: 'medium', effortLabel: 'Medium' }
  }

  const map = overrides ?? settingsConfig?.modelThinkingConfigs
  let override: { enabled?: boolean; effort?: string } | undefined
  if (map && typeof map === 'object') {
    override = map[cleanModel]
    if (!override) {
      const lower = cleanModel.toLowerCase()
      for (const [k, v] of Object.entries(map)) {
        if (k.toLowerCase() === lower) {
          override = v as { enabled?: boolean; effort?: string }
          break
        }
      }
    }
  }

  if (override) {
    const effort = (override.effort || 'medium').toLowerCase()
    return {
      supported: true,
      hasNative,
      enabled: override.enabled ?? true,
      effort,
      effortLabel: formatEffortDisplay(effort),
    }
  }

  const effort = (settingsConfig?.thinkingEffort || 'medium').toLowerCase()
  return {
    supported: true,
    hasNative,
    enabled: hasNative ? (settingsConfig?.thinkingEnabled ?? true) : false,
    effort,
    effortLabel: formatEffortDisplay(effort),
  }
}

export interface ProviderIdentity {
  name: string
  handle: string
  color: string
}

/**
 * Returns the canonical Co-op display name, `@handle`, and brand accent color for a provider.
 * Mirrors `mint_core::coop::provider_identity`.
 */
export function providerIdentity(provider: string, settingsConfig?: any): ProviderIdentity {
  const trimmed = (provider || '').trim()
  if (trimmed.startsWith('custom:')) {
    const id = trimmed.replace(/^custom:/, '').trim()
    const cp = (settingsConfig?.customProviders ?? []).find((p: any) => p.id === id)
    const name = (cp?.displayName || cp?.name || id || 'Custom').trim()
    const handle = name
      .toLowerCase()
      .replace(/[^a-z0-9_-]+/g, '-')
      .replace(/^-+|-+$/g, '') || 'custom'
    return { name, handle, color: '#10b981' }
  }

  switch (trimmed.toLowerCase()) {
    case 'gemini':
      return { name: 'Gemini', handle: 'gemini', color: '#4285f4' }
    case 'anthropic':
    case 'claude':
      return { name: 'Claude', handle: 'claude', color: '#d97757' }
    case 'openai':
      return { name: 'OpenAI', handle: 'openai', color: '#10a37f' }
    case 'opencode':
      return { name: 'OpenCode', handle: 'opencode', color: '#38bdf8' }
    case 'deepseek':
      return { name: 'DeepSeek', handle: 'deepseek', color: '#4d6bfe' }
    case 'openrouter':
      return { name: 'OpenRouter', handle: 'openrouter', color: '#6366f1' }
    case 'huggingface':
    case 'hf':
      return { name: 'Hugging Face', handle: 'huggingface', color: '#f59e0b' }
    case 'ollama':
      return { name: 'Ollama', handle: 'ollama', color: '#94a3b8' }
    case 'local_openai':
    case 'lmstudio':
      return { name: 'LM Studio', handle: 'lmstudio', color: '#8b5cf6' }
    case 'groq':
      return { name: 'Groq', handle: 'groq', color: '#f97316' }
    default: {
      if (!trimmed) return { name: 'Agent', handle: 'agent', color: '#10b981' }
      const name = providerLabel(trimmed)
      const handle = trimmed
        .toLowerCase()
        .replace(/[^a-z0-9_-]+/g, '-')
        .replace(/^-+|-+$/g, '') || 'agent'
      return { name, handle, color: '#10b981' }
    }
  }
}

export interface ResolvedAgentModel {
  provider: string
  model: string
  displayModel: string
  providerName: string
  providerWithAuth: string
  identity: ProviderIdentity
  authBadge: ProviderAuthBadgeInfo | null
  thinkingEnabled: boolean
  effort: string
  effortLabel: string
  isInherited: boolean
}

/**
 * Resolves an agent's real effective provider, model ID, auth label, and thinking effort.
 * When `agent.provider` / `agent.model` are unset, resolves to Mint's active default
 * instead of displaying generic `"Default model"` placeholders.
 */
export function resolveAgentModelDisplay(
  agent: { provider?: string | null; model?: string | null },
  settingsConfig: any,
  fallbackActiveProvider?: string,
): ResolvedAgentModel {
  const explicitProvider = (agent.provider || '').trim()
  const explicitModel = (agent.model || '').trim()
  const isInherited = !explicitProvider && !explicitModel

  const provider =
    explicitProvider ||
    (settingsConfig?.aiProvider || '').trim() ||
    (fallbackActiveProvider || '').trim()

  const model =
    explicitModel ||
    getConfiguredModelForProvider(provider, settingsConfig)

  const displayModel = model
    ? (model.split('/').pop() || model)
    : (provider ? providerFullDisplayName(provider, settingsConfig) : 'Select model')

  const providerName = providerFullDisplayName(provider, settingsConfig)
  const identity = providerIdentity(provider, settingsConfig)
  const authBadge = provider ? providerAuthBadge(provider, settingsConfig) : null
  const providerWithAuth = authBadge ? `${providerName} · ${authBadge.fullLabel}` : providerName
  const thinking = resolveModelThinkingConfig(model, provider, settingsConfig)

  return {
    provider,
    model,
    displayModel,
    providerName,
    providerWithAuth,
    identity,
    authBadge,
    thinkingEnabled: thinking.enabled,
    effort: thinking.effort,
    effortLabel: thinking.effortLabel,
    isInherited,
  }
}


