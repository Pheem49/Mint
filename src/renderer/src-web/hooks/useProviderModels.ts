/**
 * src-web/hooks/useProviderModels.ts
 *
 * Web-UI version of the useProviderModels hook.
 * Calls fetchProviderModels from ../tauri (which delegates to /api/models).
 */
import {
  useProviderModelsWithFetcher,
  type UseProviderModelsOptions,
  type UseProviderModelsResult,
} from '../../shared/hooks/useProviderModels'
import { fetchProviderModels } from '../tauri'

export type { UseProviderModelsOptions, UseProviderModelsResult }

export function useProviderModels(
  provider: string,
  apiKey: string,
  baseUrl?: string,
  authMethod?: string,
  options?: UseProviderModelsOptions,
): UseProviderModelsResult {
  return useProviderModelsWithFetcher(
    fetchProviderModels,
    provider,
    apiKey,
    baseUrl,
    authMethod,
    options,
  )
}
