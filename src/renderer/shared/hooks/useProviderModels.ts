import { useEffect, useRef, useCallback, useSyncExternalStore } from 'react'
import { PROVIDER_MODELS } from '../constants/models'

export type ProviderModelsFetcher = (
  provider: string,
  apiKey: string,
  baseUrl?: string,
  authMethod?: string,
  forceRefresh?: boolean,
) => Promise<string[]>

export interface UseProviderModelsOptions {
  enabled?: boolean
  staleMs?: number
}

export interface UseProviderModelsResult {
  models: string[]
  loading: boolean
  refresh: (force?: boolean) => Promise<void>
  refreshIfStale: () => Promise<void>
}

export interface ProviderModelsConfig {
  provider: string
  apiKey: string
  baseUrl?: string
  authMethod?: string
  enabled?: boolean
}

export interface ProviderModelsSnapshot {
  models: string[]
  loading: boolean
  lastFetchedAt: number | null
}

export interface ProviderModelsControllerOptions {
  initialProvider?: string
  staleMs?: number
  now?: () => number
}

export const DEFAULT_PROVIDER_MODELS_STALE_MS = 10 * 60 * 1000

function getPresets(provider: string): string[] {
  return [...((PROVIDER_MODELS as Record<string, readonly string[]>)[provider] ?? [])]
}

function isStaticLocalProvider(provider: string): boolean {
  return provider === 'ollama' || provider === 'huggingface'
}

export function createProviderModelsController(
  fetcher: ProviderModelsFetcher,
  options: ProviderModelsControllerOptions = {},
) {
  const staleMs = options.staleMs ?? DEFAULT_PROVIDER_MODELS_STALE_MS
  const now = options.now ?? (() => Date.now())

  let snapshot: ProviderModelsSnapshot = {
    models: options.initialProvider ? getPresets(options.initialProvider) : [],
    loading: false,
    lastFetchedAt: null,
  }
  let config: ProviderModelsConfig | null = null
  let reqId = 0
  const listeners = new Set<() => void>()

  const emit = () => {
    for (const listener of listeners) listener()
  }

  const setSnapshot = (next: ProviderModelsSnapshot) => {
    snapshot = next
    emit()
  }

  const canFetch = (cfg: ProviderModelsConfig | null): cfg is ProviderModelsConfig =>
    Boolean(cfg && cfg.enabled !== false && !isStaticLocalProvider(cfg.provider))

  const runFetch = async (forceRefresh: boolean): Promise<void> => {
    if (!canFetch(config)) return
    const currentConfig = config
    const id = ++reqId
    setSnapshot({ ...snapshot, loading: true })

    try {
      const available = await fetcher(
        currentConfig.provider,
        currentConfig.apiKey,
        currentConfig.baseUrl,
        currentConfig.authMethod,
        forceRefresh,
      )
      if (id !== reqId) return
      setSnapshot({
        models: available.length > 0 ? available : snapshot.models,
        loading: false,
        lastFetchedAt: now(),
      })
    } catch {
      if (id !== reqId) return
      setSnapshot({ ...snapshot, loading: false })
    }
  }

  return {
    getSnapshot: () => snapshot,
    subscribe: (listener: () => void) => {
      listeners.add(listener)
      return () => {
        listeners.delete(listener)
      }
    },
    configure: async (next: ProviderModelsConfig): Promise<void> => {
      const prev = config
      const enabled = next.enabled ?? true
      const providerChanged = !prev || prev.provider !== next.provider
      const paramsChanged =
        providerChanged ||
        prev.apiKey !== next.apiKey ||
        prev.baseUrl !== next.baseUrl ||
        prev.authMethod !== next.authMethod
      const newlyEnabled = (prev?.enabled === false || !prev) && enabled

      config = { ...next, enabled }

      if (providerChanged) {
        reqId += 1
        setSnapshot({
          models: getPresets(next.provider),
          loading: false,
          lastFetchedAt: null,
        })
      }

      if (!canFetch(config)) {
        if (!enabled) {
          reqId += 1
          if (snapshot.loading) {
            setSnapshot({ ...snapshot, loading: false })
          }
        }
        return
      }

      if (paramsChanged || newlyEnabled) {
        await runFetch(false)
      }
    },
    refresh: async (force = true): Promise<void> => {
      await runFetch(force)
    },
    refreshIfStale: async (): Promise<void> => {
      if (!canFetch(config) || snapshot.loading) return
      if (snapshot.lastFetchedAt !== null && now() - snapshot.lastFetchedAt < staleMs) {
        return
      }
      await runFetch(false)
    },
  }
}

export function useProviderModelsWithFetcher(
  fetcher: ProviderModelsFetcher,
  provider: string,
  apiKey: string,
  baseUrl?: string,
  authMethod?: string,
  options?: UseProviderModelsOptions,
): UseProviderModelsResult {
  const enabled = options?.enabled ?? true
  const staleMs = options?.staleMs ?? DEFAULT_PROVIDER_MODELS_STALE_MS
  const controllerRef = useRef<ReturnType<typeof createProviderModelsController> | null>(null)

  if (!controllerRef.current) {
    controllerRef.current = createProviderModelsController(fetcher, {
      initialProvider: provider,
      staleMs,
    })
  }

  const controller = controllerRef.current
  const snapshot = useSyncExternalStore(
    controller.subscribe,
    controller.getSnapshot,
    controller.getSnapshot,
  )

  useEffect(() => {
    void controller.configure({ provider, apiKey, baseUrl, authMethod, enabled })
  }, [controller, provider, apiKey, baseUrl, authMethod, enabled])

  const refresh = useCallback(
    (force = true) => controller.refresh(force),
    [controller],
  )
  const refreshIfStale = useCallback(
    () => controller.refreshIfStale(),
    [controller],
  )

  return {
    models: snapshot.models,
    loading: snapshot.loading,
    refresh,
    refreshIfStale,
  }
}
