/**
 * shared/utils/providers.ts
 * Provider label helpers — shared by both Desktop and Web ChatPanel.
 */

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

