import { describe, expect, it } from 'vitest'
import {
  formatEffortDisplay,
  getConfiguredModelForProvider,
  providerIdentity,
  resolveAgentModelDisplay,
  resolveModelThinkingConfig,
} from './providers'

describe('shared/utils/providers agent model resolution', () => {
  const baseSettings = {
    aiProvider: 'gemini',
    geminiAuthMethod: 'cli',
    geminiModel: 'gemini-4-hydrogen',
    anthropicAuthMethod: 'cli',
    anthropicModel: 'claude-sonnet-4-5',
    openaiAuthMethod: 'api_key',
    openaiModel: 'gpt-5',
    thinkingEnabled: true,
    thinkingEffort: 'medium',
    modelThinkingConfigs: {
      'gemini-4-hydrogen': { enabled: true, effort: 'medium' },
      'claude-sonnet-4-5': { enabled: true, effort: 'high' },
    },
    customProviders: [
      {
        id: 'acme',
        displayName: 'Acme Gateway',
        models: [{ modelId: 'acme/coder-v2' }],
      },
    ],
    customModelSelections: {
      acme: 'acme/coder-v2',
    },
  }

  it('resolves inherited Co-op agent to real Mint active provider, model, auth label, and effort', () => {
    const resolved = resolveAgentModelDisplay(
      { provider: null, model: null },
      baseSettings,
    )

    expect(resolved.isInherited).toBe(true)
    expect(resolved.provider).toBe('gemini')
    expect(resolved.model).toBe('gemini-4-hydrogen')
    expect(resolved.displayModel).toBe('gemini-4-hydrogen')
    expect(resolved.providerName).toBe('Google Gemini')
    expect(resolved.providerWithAuth).toBe('Google Gemini · agy / Gemini CLI')
    expect(resolved.thinkingEnabled).toBe(true)
    expect(resolved.effortLabel).toBe('Medium')
  })

  it('resolves explicit agent provider/model overrides and per-model effort', () => {
    const resolved = resolveAgentModelDisplay(
      { provider: 'anthropic', model: 'claude-sonnet-4-5' },
      baseSettings,
    )

    expect(resolved.isInherited).toBe(false)
    expect(resolved.provider).toBe('anthropic')
    expect(resolved.model).toBe('claude-sonnet-4-5')
    expect(resolved.providerWithAuth).toBe('Anthropic Claude · Claude Code CLI')
    expect(resolved.thinkingEnabled).toBe(true)
    expect(resolved.effortLabel).toBe('High')
  })

  it('resolves custom provider models and short display names', () => {
    expect(getConfiguredModelForProvider('custom:acme', baseSettings)).toBe('acme/coder-v2')

    const resolved = resolveAgentModelDisplay(
      { provider: 'custom:acme', model: null },
      baseSettings,
    )
    expect(resolved.providerName).toBe('Acme Gateway')
    expect(resolved.model).toBe('acme/coder-v2')
    expect(resolved.displayModel).toBe('coder-v2')
  })

  it('performs case-insensitive thinking config lookup and effort formatting', () => {
    const thinking = resolveModelThinkingConfig('GEMINI-4-HYDROGEN', 'gemini', baseSettings)
    expect(thinking.enabled).toBe(true)
    expect(thinking.effortLabel).toBe('Medium')

    expect(formatEffortDisplay('low')).toBe('Low')
    expect(formatEffortDisplay('medium')).toBe('Medium')
    expect(formatEffortDisplay('high')).toBe('High')
    expect(formatEffortDisplay('extra_high')).toBe('Extra High')
  })

  it('derives provider name, @handle, and brand color for built-in and custom providers', () => {
    expect(providerIdentity('gemini')).toEqual({ name: 'Gemini', handle: 'gemini', color: '#4285f4' })
    expect(providerIdentity('anthropic')).toEqual({ name: 'Claude', handle: 'claude', color: '#d97757' })
    expect(providerIdentity('openai')).toEqual({ name: 'OpenAI', handle: 'openai', color: '#10a37f' })
    expect(providerIdentity('custom:acme', baseSettings)).toEqual({
      name: 'Acme Gateway',
      handle: 'acme-gateway',
      color: '#10b981',
    })
  })
})
