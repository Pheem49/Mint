import { describe, expect, it } from 'vitest'
import { createProviderModelsController } from './useProviderModels'

describe('createProviderModelsController', () => {
  it('does not fetch while disabled and fetches once when enabled', async () => {
    const calls: Array<{ provider: string; authMethod?: string; forceRefresh?: boolean }> = []
    const controller = createProviderModelsController(async (provider, _apiKey, _baseUrl, authMethod, forceRefresh) => {
      calls.push({ provider, authMethod, forceRefresh })
      return ['gemini-4-neon', 'gemini-4-hydrogen']
    })

    await controller.configure({ provider: 'gemini', apiKey: '', authMethod: undefined, enabled: false })
    expect(calls).toHaveLength(0)

    await controller.configure({ provider: 'gemini', apiKey: '', authMethod: 'cli', enabled: true })
    expect(calls).toEqual([{ provider: 'gemini', authMethod: 'cli', forceRefresh: false }])
    expect(controller.getSnapshot().models).toEqual(['gemini-4-neon', 'gemini-4-hydrogen'])
  })

  it('passes forceRefresh=true on explicit refresh and keeps current models visible while loading', async () => {
    let release!: (models: string[]) => void
    const calls: Array<boolean | undefined> = []
    const controller = createProviderModelsController((_p, _k, _b, _a, forceRefresh) => {
      calls.push(forceRefresh)
      if (calls.length === 1) {
        return Promise.resolve(['gemini-4-hydrogen'])
      }
      return new Promise<string[]>((resolve) => {
        release = resolve
      })
    })

    await controller.configure({ provider: 'gemini', apiKey: '', authMethod: 'cli', enabled: true })
    expect(controller.getSnapshot().models).toEqual(['gemini-4-hydrogen'])

    const pending = controller.refresh(true)
    expect(controller.getSnapshot().loading).toBe(true)
    expect(controller.getSnapshot().models).toEqual(['gemini-4-hydrogen'])

    release(['gemini-4-neon', 'gemini-4-carbon', 'gemini-4-hydrogen'])
    await pending

    expect(calls).toEqual([false, true])
    expect(controller.getSnapshot().loading).toBe(false)
    expect(controller.getSnapshot().models).toEqual(['gemini-4-neon', 'gemini-4-carbon', 'gemini-4-hydrogen'])
  })

  it('refreshes automatically when stale and skips when fresh', async () => {
    let clock = 1_000
    const calls: Array<boolean | undefined> = []
    const controller = createProviderModelsController(
      async (_p, _k, _b, _a, forceRefresh) => {
        calls.push(forceRefresh)
        return calls.length === 1 ? ['gemini-4-hydrogen'] : ['gemini-4-neon', 'gemini-4-hydrogen']
      },
      { staleMs: 600_000, now: () => clock },
    )

    await controller.configure({ provider: 'gemini', apiKey: '', authMethod: 'cli', enabled: true })
    expect(calls).toHaveLength(1)

    // Within TTL: refreshIfStale is a no-op
    clock += 599_999
    await controller.refreshIfStale()
    expect(calls).toHaveLength(1)

    // Past TTL: refreshIfStale fetches fresh models without force-invalidating
    clock += 1
    await controller.refreshIfStale()
    expect(calls).toEqual([false, false])
    expect(controller.getSnapshot().models).toEqual(['gemini-4-neon', 'gemini-4-hydrogen'])
  })

  it('ignores stale out-of-order responses when a newer refresh finishes first', async () => {
    let resolveFirst!: (models: string[]) => void
    let count = 0
    const controller = createProviderModelsController(() => {
      count += 1
      if (count === 1) {
        return new Promise<string[]>((resolve) => {
          resolveFirst = resolve
        })
      }
      return Promise.resolve(['gemini-4-neon', 'gemini-4-hydrogen'])
    })

    const first = controller.configure({ provider: 'gemini', apiKey: '', authMethod: 'cli', enabled: true })
    await controller.refresh(true)
    expect(controller.getSnapshot().models).toEqual(['gemini-4-neon', 'gemini-4-hydrogen'])

    resolveFirst(['gemini-4-hydrogen'])
    await first
    expect(controller.getSnapshot().models).toEqual(['gemini-4-neon', 'gemini-4-hydrogen'])
  })

  it('cancels in-flight fetches and clears loading when disabled', async () => {
    let resolveInFlight!: (models: string[]) => void
    const controller = createProviderModelsController(
      () =>
        new Promise<string[]>((resolve) => {
          resolveInFlight = resolve
        }),
    )

    const pending = controller.configure({ provider: 'gemini', apiKey: '', authMethod: 'cli', enabled: true })
    expect(controller.getSnapshot().loading).toBe(true)

    await controller.configure({ provider: 'gemini', apiKey: '', authMethod: 'cli', enabled: false })
    expect(controller.getSnapshot().loading).toBe(false)

    resolveInFlight(['stale-after-disable'])
    await pending
    expect(controller.getSnapshot().models).not.toContain('stale-after-disable')
    expect(controller.getSnapshot().loading).toBe(false)
  })
})
