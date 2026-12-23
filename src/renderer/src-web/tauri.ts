import { createWorkspaceMediaReader } from '../shared/utils/workspaceMedia'
import { createWorkspaceImageReader } from '../shared/utils/workspaceImage'
import { createLibraryTransport } from '../shared/library/transport'
import { createCoopTransport } from '../shared/coop/transport'
import { createSubagentLiveTransport } from '../shared/subagents/transport'
import { createSourcesTransport } from '../shared/conversation/sourcesTransport'
import { createExternalLinkInterceptor } from '../shared/utils/externalLinks'
export * from '../shared/types'
import type { MintPlatformApi } from '../shared/platform'
import { createConversationTransport } from '../shared/conversation/transport'
import type {

  RuntimeStatus,
  ChatResponse,
  TtsUrl,
  DocumentAttachment,
  AgentProgress,
  InteractionMemory,
  ConversationSnapshot,
  ConversationChanges,
  ChatSession,
  PictureEntry,
  ImageGenRequest,
  ImageGenProviders,
  ImageGenResponse,
  CodeEdit,
  CodeEditProposal,
  LearnedSkill,
  AuthUser,
  CronJob,
  CronJobDraft,
  LinkedFolder,
  LinkedFolderDraft,
  LinkedFolderNote,
  LinkedFolderStatus,
  GitCheckpoint,
  GitBranchInfo,
  GitBranchChangeOutcome,
} from '../shared/types'


export type { GeminiLiveEvent } from '../shared/utils/useGeminiLiveVoice'
import type { GeminiLiveEvent } from '../shared/utils/useGeminiLiveVoice'


export const isTauriRuntime = () => (
  typeof window !== 'undefined' && Boolean((window as any).__TAURI_INTERNALS__)
)

const WEB_SETTINGS_CHANGED_EVENT = 'mint:web-settings-changed'

function dispatchWebSettingsChanged(config: any) {
  window.dispatchEvent(new CustomEvent(WEB_SETTINGS_CHANGED_EVENT, { detail: config }))
}

import { sendBrowserNotification, clearBrowserNotifications, openNotificationChat } from '../shared/utils/notifications'

/**
 * Root-relative: the web build's SPA fallback serves index-web.html at deep
 * paths like /chat/<id>, and a page-relative "./assets/..." would resolve
 * against that path instead of the site root, 404ing on those routes.
 */
export const APP_ICON_PATH = '/assets/icon.png'

export const getLocalApiBase = () => {
  if (typeof window !== 'undefined') {
    // When served via Vite dev/preview (port 9000), behind a reverse proxy,
    // or over HTTPS, using relative '/api' leverages Vite's proxy, avoids CORS
    // preflight OPTIONS round-trips, and eliminates mixed-content issues.
    if (window.location.port === '9000' || !window.location.port || window.location.protocol === 'https:') {
      return '/api';
    }
  }
  const host = typeof window !== 'undefined' ? window.location.hostname : 'localhost';
  return `http://${host}:3000/api`;
};

const getApiBase = getLocalApiBase

const AUTH_TOKEN_KEY = 'mint_auth_token'

function getStoredAuthToken(): string | null {
  if (typeof window === 'undefined') return null
  try {
    return window.localStorage.getItem(AUTH_TOKEN_KEY)
  } catch {
    return null
  }
}

function setStoredAuthToken(token: string | null) {
  if (typeof window === 'undefined') return
  try {
    if (token) window.localStorage.setItem(AUTH_TOKEN_KEY, token)
    else window.localStorage.removeItem(AUTH_TOKEN_KEY)
  } catch {
    // ignore storage errors (e.g. private browsing)
  }
}

interface AuthFetchInit extends RequestInit {
  timeoutMs?: number
}

/**
 * fetch() wrapper that attaches the signed-in user's session token to every
 * request to this app's own local API server. Without this, the server has
 * no way to know who's calling and logs every request as "auth:anonymous"
 * even while a user is signed in, since only a handful of /auth/* endpoints
 * used to send the header explicitly.
 */
function authFetch(input: RequestInfo | URL, init: AuthFetchInit = {}): Promise<Response> {
  const token = getStoredAuthToken()
  const headers = new Headers(init.headers)
  if (token && !headers.has('Authorization')) headers.set('Authorization', `Bearer ${token}`)
  
  let signal = init.signal
  let timer: any = null
  if (!signal && init.timeoutMs && typeof AbortController !== 'undefined') {
    const controller = new AbortController()
    signal = controller.signal
    timer = setTimeout(() => controller.abort(new Error(`Request timed out after ${init.timeoutMs}ms`)), init.timeoutMs)
  }
  const fetchPromise = fetch(input, { ...init, headers, signal })
  if (timer) {
    return fetchPromise.finally(() => clearTimeout(timer))
  }
  return fetchPromise
}

export async function authRegister(
  name: string | undefined,
  email: string,
  password: string,
): Promise<AuthUser> {
  if (!isTauriRuntime()) {
    const res = await authFetch(`${getApiBase()}/auth/register`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ name, email, password }),
    })
    const data = await res.json()
    if (!res.ok) throw new Error(data.message || 'Failed to register.')
    setStoredAuthToken(data.token)
    return data.user
  }
  const { invoke } = await import('@tauri-apps/api/core')
  return invoke<AuthUser>('auth_register', { name, email, password })
}

export async function authLogin(email: string, password: string): Promise<AuthUser> {
  if (!isTauriRuntime()) {
    const res = await authFetch(`${getApiBase()}/auth/login`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ email, password }),
    })
    const data = await res.json()
    if (!res.ok) throw new Error(data.message || 'Invalid email or password.')
    setStoredAuthToken(data.token)
    return data.user
  }
  const { invoke } = await import('@tauri-apps/api/core')
  return invoke<AuthUser>('auth_login', { email, password })
}

export async function authLogout(): Promise<void> {
  if (!isTauriRuntime()) {
    const token = getStoredAuthToken()
    setStoredAuthToken(null)
    if (token) {
      await authFetch(`${getApiBase()}/auth/logout`, {
        method: 'POST',
        headers: { Authorization: `Bearer ${token}` },
      }).catch(() => {})
    }
    return
  }
  const { invoke } = await import('@tauri-apps/api/core')
  await invoke('auth_logout')
}

export async function authGetCurrentUser(): Promise<AuthUser | null> {
  if (!isTauriRuntime()) {
    const token = getStoredAuthToken()
    if (!token) return null
    try {
      const res = await authFetch(`${getApiBase()}/auth/session`, {
        headers: { Authorization: `Bearer ${token}` },
        timeoutMs: 5000,
      })
      if (!res.ok) return null
      const data = await res.json()
      return data.user ?? null
    } catch {
      return null
    }
  }
  const { invoke } = await import('@tauri-apps/api/core')
  return invoke<AuthUser | null>('auth_current_user')
}

export async function authUpdateProfile(name?: string, image?: string): Promise<AuthUser> {
  if (!isTauriRuntime()) {
    const token = getStoredAuthToken()
    if (!token) throw new Error('Not logged in')
    const res = await authFetch(`${getApiBase()}/auth/profile`, {
      method: 'PUT',
      headers: { 'Content-Type': 'application/json', Authorization: `Bearer ${token}` },
      body: JSON.stringify({ name, image }),
    })
    const data = await res.json()
    if (!res.ok) throw new Error(data.message || 'Failed to update profile.')
    return data.user
  }
  const { invoke } = await import('@tauri-apps/api/core')
  return invoke<AuthUser>('auth_update_profile', { name, image })
}

export async function authUploadAvatar(fileDataUri: string, fileName: string): Promise<AuthUser> {
  const dataBase64 = fileDataUri.split(',')[1] ?? fileDataUri
  if (!isTauriRuntime()) {
    const token = getStoredAuthToken()
    if (!token) throw new Error('Not logged in')
    const res = await authFetch(`${getApiBase()}/auth/avatar`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json', Authorization: `Bearer ${token}` },
      body: JSON.stringify({ fileName, dataBase64 }),
    })
    const data = await res.json()
    if (!res.ok) throw new Error(data.message || 'Failed to upload avatar.')
    return data.user
  }
  const { invoke } = await import('@tauri-apps/api/core')
  return invoke<AuthUser>('auth_upload_avatar', { fileName, dataBase64 })
}

/**
 * `AuthUser.image` is a relative `/api/avatar?key=...` path scoped to
 * whichever Mint app the account's avatar was uploaded from. Re-point it at
 * this app's own API server so it resolves regardless of origin (this app's
 * `/api/avatar` route reads from the same shared Pictures folder).
 */
export function resolveAvatarUrl(image?: string | null): string | null {
  if (!image) return null
  if (/^https?:\/\//i.test(image)) return image
  const match = image.match(/[?&]key=([^&]+)/)
  if (!match) return image
  return `${getApiBase()}/avatar?key=${match[1]}`
}

export async function getRuntimeStatus(): Promise<RuntimeStatus> {
  if (typeof window === 'undefined' || !isTauriRuntime()) {
    const API_BASE = getApiBase();
    try {
      const res = await authFetch(`${API_BASE}/status`, { timeoutMs: 5000 });
      return await res.json();
    } catch (e) {
      console.error("Failed to fetch runtime status from local server:", e);
      return {
        backend: 'browser-fallback',
        configPath: '',
        activeProvider: '',
        availableProviders: [],
        integrations: {}
      };
    }
  }
  const { invoke } = await import('@tauri-apps/api/core')
  return invoke<RuntimeStatus>('get_runtime_status')
}

export async function discoverEnvironment(): Promise<import('../shared/platform').EnvironmentDiscovery> {
  if (typeof window === 'undefined' || !isTauriRuntime()) {
    const API_BASE = getApiBase()
    try {
      const res = await authFetch(`${API_BASE}/discover-environment`, { timeoutMs: 3000 })
      if (res.ok) return await res.json()
    } catch {
      // fall through to safe default
    }
    return { hasConfiguredProvider: true, detected: [] }
  }
  const { invoke } = await import('@tauri-apps/api/core')
  return invoke<import('../shared/platform').EnvironmentDiscovery>('discover_environment')
}

export async function testBridgeConnection(channel: string): Promise<{ ok: boolean; detail: string }> {
  if (typeof window === 'undefined' || !isTauriRuntime()) {
    const API_BASE = getApiBase()
    try {
      const res = await authFetch(`${API_BASE}/bridges/test`, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ channel }),
        timeoutMs: 8000,
      })
      if (res.ok) return await res.json()
    } catch (error) {
      return { ok: false, detail: String(error) }
    }
    return { ok: false, detail: 'Bridge test failed' }
  }
  const { invoke } = await import('@tauri-apps/api/core')
  return invoke<{ ok: boolean; detail: string }>('test_bridge_connection', { channel })
}

export async function getProviderAuthStatus(): Promise<import('../shared/platform').ProviderAuthStatus[]> {
  if (typeof window === 'undefined' || !isTauriRuntime()) {
    const API_BASE = getApiBase()
    try {
      const res = await authFetch(`${API_BASE}/provider-auth/status`, { timeoutMs: 8000 })
      if (res.ok) {
        const data = await res.json()
        return Array.isArray(data?.statuses) ? data.statuses : []
      }
    } catch {
      return []
    }
    return []
  }
  const { invoke } = await import('@tauri-apps/api/core')
  return invoke<import('../shared/platform').ProviderAuthStatus[]>('get_provider_auth_status')
}

export async function getProviderUsage(
  forceRefresh = false,
): Promise<import('../shared/platform').ProviderUsageReport> {
  if (typeof window === 'undefined' || !isTauriRuntime()) {
    const API_BASE = getApiBase()
    try {
      const qs = forceRefresh ? '?refresh=1' : ''
      const res = await authFetch(`${API_BASE}/provider-auth/usage${qs}`, { timeoutMs: 25000 })
      if (res.ok) return await res.json()
    } catch {
      return { providers: [], fetchedAt: 0 }
    }
    return { providers: [], fetchedAt: 0 }
  }
  const { invoke } = await import('@tauri-apps/api/core')
  return invoke<import('../shared/platform').ProviderUsageReport>('get_provider_usage', {
    forceRefresh,
  })
}

export async function getUsageAnalytics(
  days = 30,
  provider?: string,
): Promise<import('../shared/platform').UsageAnalyticsReport> {
  if (typeof window === 'undefined' || !isTauriRuntime()) {
    const API_BASE = getApiBase()
    try {
      const params = new URLSearchParams({ days: String(days) })
      if (provider && provider !== 'all') params.set('provider', provider)
      const res = await authFetch(`${API_BASE}/provider-auth/analytics?${params.toString()}`, { timeoutMs: 12000 })
      if (res.ok) return await res.json()
    } catch {
      // fall through
    }
    return {
      days,
      totalCostUsd: 0,
      totalSessions: 0,
      totalTurns: 0,
      totals: { inputTokens: 0, outputTokens: 0, cachedTokens: 0, thinkingTokens: 0, totalTokens: 0, uncachedTokens: 0 },
      byProvider: [],
      byModel: [],
      daily: [],
      firstRecordedAt: null,
      generatedAt: Math.floor(Date.now() / 1000),
    }
  }
  const { invoke } = await import('@tauri-apps/api/core')
  return invoke<import('../shared/platform').UsageAnalyticsReport>('get_usage_analytics', {
    days,
    provider: provider && provider !== 'all' ? provider : null,
  })
}

export async function startProviderOAuth(provider: string): Promise<import('../shared/platform').ProviderAuthStatus> {
  if (typeof window === 'undefined' || !isTauriRuntime()) {
    const API_BASE = getApiBase()
    const res = await authFetch(`${API_BASE}/provider-auth/oauth/start`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ provider }),
      timeoutMs: 190000,
    })
    const data = await res.json()
    if (!res.ok || !data?.ok) {
      throw new Error(data?.error || 'OAuth sign-in failed')
    }
    return data.status
  }
  const { invoke } = await import('@tauri-apps/api/core')
  return invoke<import('../shared/platform').ProviderAuthStatus>('start_provider_oauth', { provider })
}

export async function beginProviderOAuth(
  provider: string,
  openBrowser = false,
): Promise<import('../shared/platform').OAuthSessionStart> {
  if (typeof window === 'undefined' || !isTauriRuntime()) {
    const API_BASE = getApiBase()
    const res = await authFetch(`${API_BASE}/provider-auth/oauth/begin`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ provider, openBrowser: false }),
      timeoutMs: 12000,
    })
    const data = await res.json()
    if (!res.ok || !data?.ok || !data?.session) {
      throw new Error(data?.error || 'Failed to start OAuth session')
    }
    return data.session
  }
  const { invoke } = await import('@tauri-apps/api/core')
  return invoke<import('../shared/platform').OAuthSessionStart>('begin_provider_oauth', {
    provider,
    openBrowser,
  })
}

export async function pollProviderOAuth(
  sessionId: string,
): Promise<import('../shared/platform').OAuthSessionPollResult> {
  if (typeof window === 'undefined' || !isTauriRuntime()) {
    const API_BASE = getApiBase()
    const res = await authFetch(
      `${API_BASE}/provider-auth/oauth/poll?sessionId=${encodeURIComponent(sessionId)}`,
      { timeoutMs: 8000 },
    )
    if (!res.ok) return { state: 'not_found' }
    return res.json()
  }
  const { invoke } = await import('@tauri-apps/api/core')
  return invoke<import('../shared/platform').OAuthSessionPollResult>('poll_provider_oauth', {
    sessionId,
  })
}

export async function completeProviderOAuthManual(
  sessionId: string,
  callbackInput: string,
): Promise<import('../shared/platform').ProviderAuthStatus> {
  if (typeof window === 'undefined' || !isTauriRuntime()) {
    const API_BASE = getApiBase()
    const res = await authFetch(`${API_BASE}/provider-auth/oauth/complete`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ sessionId, callbackInput }),
      timeoutMs: 15000,
    })
    const data = await res.json()
    if (!res.ok || !data?.ok) {
      throw new Error(data?.error || 'Failed to complete OAuth sign-in')
    }
    return data.status
  }
  const { invoke } = await import('@tauri-apps/api/core')
  return invoke<import('../shared/platform').ProviderAuthStatus>('complete_provider_oauth_manual', {
    sessionId,
    callbackInput,
  })
}

export async function refreshProviderOAuth(
  provider: string,
): Promise<import('../shared/platform').ProviderAuthStatus> {
  if (typeof window === 'undefined' || !isTauriRuntime()) {
    const API_BASE = getApiBase()
    const res = await authFetch(`${API_BASE}/provider-auth/refresh`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ provider }),
      timeoutMs: 15000,
    })
    const data = await res.json()
    if (!res.ok || !data?.ok) {
      throw new Error(data?.error || 'Failed to refresh OAuth token')
    }
    return data.status
  }
  const { invoke } = await import('@tauri-apps/api/core')
  return invoke<import('../shared/platform').ProviderAuthStatus>('refresh_provider_oauth', {
    provider,
  })
}

export async function disconnectProviderOAuth(
  provider: string,
): Promise<import('../shared/platform').ProviderDisconnectResult> {
  if (typeof window === 'undefined' || !isTauriRuntime()) {
    const API_BASE = getApiBase()
    const res = await authFetch(`${API_BASE}/provider-auth/disconnect`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ provider }),
      timeoutMs: 10000,
    })
    const data = await res.json().catch(() => ({}))
    if (!res.ok || !data?.ok) {
      throw new Error(data?.error || 'Failed to disconnect OAuth session')
    }
    return (
      data.result || {
        removedLocal: true,
        revokedRemotely: false,
        detail: 'Disconnected stored OAuth session.',
      }
    )
  }
  const { invoke } = await import('@tauri-apps/api/core')
  return invoke<import('../shared/platform').ProviderDisconnectResult>('disconnect_provider_oauth', {
    provider,
  })
}

export async function testProviderConnection(
  provider: string,
  authMethod?: string,
): Promise<import('../shared/platform').ProviderConnectionTestResult> {
  if (typeof window === 'undefined' || !isTauriRuntime()) {
    const API_BASE = getApiBase()
    try {
      const res = await authFetch(`${API_BASE}/provider-auth/test`, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ provider, authMethod }),
        timeoutMs: 12000,
      })
      if (res.ok) return await res.json()
    } catch (error) {
      return { ok: false, provider, authMethod: authMethod || 'api_key', detail: String(error) }
    }
    return { ok: false, provider, authMethod: authMethod || 'api_key', detail: 'Connection test failed' }
  }
  const { invoke } = await import('@tauri-apps/api/core')
  return invoke<import('../shared/platform').ProviderConnectionTestResult>('test_provider_connection', {
    provider,
    authMethod: authMethod ?? null,
  })
}

export async function setActiveModel(provider: string, model?: string): Promise<string> {
  if (typeof window === 'undefined' || !isTauriRuntime()) {
    const API_BASE = getApiBase()
    try {
      const res = await authFetch(`${API_BASE}/active-model`, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ provider, model }),
      })
      const data = await res.json()
      return data.displayName || `Changed model to ${provider}`
    } catch (e) {
      console.error('Failed to set active model via API:', e)
      return `Changed model to ${provider}`
    }
  }
  const { invoke } = await import('@tauri-apps/api/core')
  return invoke<string>('set_active_model', { provider, model })
}

export async function uploadFile(file: File): Promise<string> {
  const API_BASE = getApiBase();
  const res = await authFetch(`${API_BASE}/uploads?filename=${encodeURIComponent(file.name)}`, {
    method: 'POST',
    body: file,
  });
  if (!res.ok) {
    const data = await res.json().catch(() => null);
    throw new Error(data?.error || `HTTP ${res.status}`);
  }
  const data = await res.json();
  return data.url;
}

export interface DetectedTools {
  docker: boolean
  git: boolean
  gh: boolean
  node: boolean
}

export async function detectSystemTools(): Promise<DetectedTools> {
  if (typeof window === 'undefined' || !isTauriRuntime()) {
    const API_BASE = getApiBase();
    try {
      const res = await authFetch(`${API_BASE}/detect-tools`);
      return await res.json();
    } catch (e) {
      console.error("Failed to detect tools from local server:", e);
      return { docker: false, git: false, gh: false, node: false };
    }
  }
  const { invoke } = await import('@tauri-apps/api/core')
  return invoke<DetectedTools>('detect_system_tools')
}

/**
 * Re-runs a configured MCP server's OAuth login in the foreground — fixes a
 * stale/expired refresh token (e.g. `invalid_grant` from a Gmail MCP
 * server). Opens the OAuth URL in the user's browser and blocks server-side
 * until the flow completes, so callers should keep the UI responsive
 * (disable just the triggering button) rather than blocking the whole view.
 */
export async function reauthMcpServer(serverName: string): Promise<boolean> {
  if (typeof window === 'undefined' || !isTauriRuntime()) {
    const API_BASE = getApiBase()
    const res = await authFetch(`${API_BASE}/mcp/reauth`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ serverName }),
    })
    const data = await res.json().catch(() => null)
    if (!res.ok) {
      throw new Error(data?.error || `Re-authentication failed: HTTP ${res.status}`)
    }
    return Boolean(data?.success)
  }
  const { invoke } = await import('@tauri-apps/api/core')
  return invoke<boolean>('reauth_mcp_server', { serverName })
}

/** Tool names a configured MCP server exposes — feeds the "Discover tools"
 *  picker in the MCP tool-allowlist UI. Can be slow or fail if the server is
 *  unreachable. */
export async function listMcpServerTools(name: string): Promise<string[]> {
  if (typeof window === 'undefined' || !isTauriRuntime()) {
    const API_BASE = getApiBase()
    const res = await authFetch(`${API_BASE}/mcp/${encodeURIComponent(name)}/tools`)
    const data = await res.json().catch(() => null)
    if (!res.ok) {
      throw new Error(data?.error || `Could not list tools: HTTP ${res.status}`)
    }
    return Array.isArray(data?.tools) ? data.tools : []
  }
  const { invoke } = await import('@tauri-apps/api/core')
  return invoke<string[]>('list_mcp_server_tools', { name })
}

/** Test remote MCP connection by URL and optional headers */
export async function testMcpConnection(
  url: string,
  headers?: Record<string, string>,
): Promise<{ ok: boolean; error?: string; server_info?: any; tools_count?: number; tools?: any[] }> {
  if (typeof window === 'undefined' || !isTauriRuntime()) {
    const API_BASE = getApiBase()
    const res = await authFetch(`${API_BASE}/mcp/test`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ url, headers }),
    })
    const data = await res.json().catch(() => null)
    if (!res.ok) {
      return { ok: false, error: data?.error || `HTTP ${res.status}` }
    }
    return data
  }
  const { invoke } = await import('@tauri-apps/api/core')
  return invoke('test_mcp_connection', { url, headers })
}

/** Fetch the live model list for `provider` from its API.
 *  Returns a dynamic list on success, falling back to static presets on any
 *  network or auth error.  Results are cached for 1 hour on the Rust side. */
export async function fetchProviderModels(
  provider: string,
  apiKey: string,
  baseUrl?: string,
  authMethod?: string,
  forceRefresh?: boolean,
): Promise<string[]> {
  if (typeof window === 'undefined' || !isTauriRuntime()) {
    const params = new URLSearchParams({ provider, apiKey })
    if (baseUrl) params.set('baseUrl', baseUrl)
    if (authMethod) params.set('authMethod', authMethod)
    if (forceRefresh) params.set('refresh', '1')
    const API_BASE = getApiBase()
    const res = await fetch(`${API_BASE}/models?${params.toString()}`)
    if (!res.ok) throw new Error(`HTTP ${res.status}`)
    const data = await res.json().catch(() => null)
    return Array.isArray(data?.models) ? data.models : []
  }
  const { invoke } = await import('@tauri-apps/api/core')
  return invoke<string[]>('fetch_provider_models', {
    provider,
    apiKey,
    baseUrl,
    authMethod: authMethod ?? null,
    forceRefresh: forceRefresh ?? false,
  })
}

/** Fetch image model choices from the shared Rust catalog.
 *  Discovered models precede missing presets; blank overrides use the saved key.
 *  Provider discovery is cached for 1 hour on the Rust side. */
export async function fetchImageProviderModels(
  provider: string,
  apiKey: string = '',
): Promise<string[]> {
  if (typeof window === 'undefined' || !isTauriRuntime()) {
    const params = new URLSearchParams({ provider, apiKey: apiKey || '' })
    const API_BASE = getApiBase()
    const res = await fetch(`${API_BASE}/image-models?${params.toString()}`)
    if (!res.ok) throw new Error(`HTTP ${res.status}`)
    const data = await res.json().catch(() => null)
    return Array.isArray(data?.models) ? data.models : []
  }
  const { invoke } = await import('@tauri-apps/api/core')
  return invoke<string[]>('fetch_image_provider_models', { provider, apiKey: apiKey || '' })
}

/** Fetch video model choices from the shared Rust catalog.
 *  Discovered models precede missing presets; blank overrides use the saved key.
 *  Provider discovery is cached for 1 hour on the Rust side. */
export async function fetchVideoProviderModels(
  provider: string,
  apiKey: string = '',
): Promise<string[]> {
  if (typeof window === 'undefined' || !isTauriRuntime()) {
    const params = new URLSearchParams({ provider, apiKey: apiKey || '' })
    const API_BASE = getApiBase()
    const res = await fetch(`${API_BASE}/video-models?${params.toString()}`)
    if (!res.ok) throw new Error(`HTTP ${res.status}`)
    const data = await res.json().catch(() => null)
    return Array.isArray(data?.models) ? data.models : []
  }
  const { invoke } = await import('@tauri-apps/api/core')
  return invoke<string[]>('fetch_video_provider_models', { provider, apiKey: apiKey || '' })
}

/** Fetch Gemini Live model choices from the shared Rust catalog.
 *  Discovered models precede missing presets; blank overrides use the saved key.
 *  Provider discovery is cached for 1 hour on the Rust side. */
export async function fetchGeminiLiveModels(apiKey: string): Promise<string[]> {
  if (typeof window === 'undefined' || !isTauriRuntime()) {
    const params = new URLSearchParams({ apiKey: apiKey || '' })
    const API_BASE = getApiBase()
    const res = await fetch(`${API_BASE}/live-models?${params.toString()}`)
    if (!res.ok) throw new Error(`HTTP ${res.status}`)
    const data = await res.json().catch(() => null)
    return Array.isArray(data?.models) ? data.models : []
  }
  const { invoke } = await import('@tauri-apps/api/core')
  return invoke<string[]>('fetch_gemini_live_models', { apiKey: apiKey || '' })
}

export const { sendChatMessage, streamChatMessage } = createConversationTransport({
  isNative: isTauriRuntime,
  apiBase: getLocalApiBase,
  fetch: authFetch,
  ownerToken: getStoredAuthToken,
})

export async function speechRequest(request: import('../shared/speech/types').SpeechRequest): Promise<import('../shared/speech/types').SpeechReply> {
  if (isTauriRuntime()) {
    const { invoke } = await import('@tauri-apps/api/core')
    return invoke('speech_request', { request })
  }
  const response = await authFetch(`${getLocalApiBase()}/speech`, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(request) })
  const result = await response.json()
  if (!response.ok) throw new Error(result.error || 'Speech request failed')
  return result
}

export async function getTtsUrls(text: string): Promise<TtsUrl[]> {
  if (typeof window === 'undefined') return []
  if (!isTauriRuntime()) return []
  const { invoke } = await import('@tauri-apps/api/core')
  return invoke<TtsUrl[]>('get_tts_urls', { text })
}

// Gemini Live has no Tauri IPC to ride on in the browser build, so it talks directly to a
// WebSocket route on the local API server (crates/mint-core/src/api_server.rs, "/api/gemini-live"),
// which bridges to the same gemini_live::start_session used by the desktop build.
const geminiLiveSockets = new Map<string, WebSocket>()

function geminiLiveWsUrl(params: URLSearchParams): string {
  const wsBase = getLocalApiBase().replace(/^http/, 'ws')
  return `${wsBase}/gemini-live?${params.toString()}`
}

/**
 * Starts a Gemini Live realtime voice session (beta). Returns a session id used by
 * `sendGeminiLiveAudioChunk`/`stopGeminiLiveSession`; `onEvent` receives audio replies,
 * transcripts, and tool-call status for the lifetime of the session.
 */
export async function startGeminiLiveSession(
  onEvent: (event: GeminiLiveEvent) => void,
  workspacePath?: string | null,
  chatId?: string | null,
): Promise<string> {
  const params = new URLSearchParams()
  const token = getStoredAuthToken()
  if (token) params.set('token', token)
  if (workspacePath) params.set('workspacePath', workspacePath)
  if (chatId) params.set('chatId', chatId)

  const sessionId = `gemini-live-${Date.now()}-${Math.random().toString(36).slice(2)}`
  const ws = new WebSocket(geminiLiveWsUrl(params))

  return new Promise((resolve, reject) => {
    let opened = false
    ws.onopen = () => {
      opened = true
      geminiLiveSockets.set(sessionId, ws)
      resolve(sessionId)
    }
    ws.onmessage = (event) => {
      try {
        onEvent(JSON.parse(event.data as string) as GeminiLiveEvent)
      } catch (error) {
        console.error('Failed to parse Gemini Live event', error)
      }
    }
    ws.onclose = () => {
      geminiLiveSockets.delete(sessionId)
      if (!opened) {
        reject(new Error('Failed to connect to Gemini Live (check your Gemini API key and sign-in status).'))
      } else {
        // Safety net for abnormal drops — the server also sends an explicit
        // {"type":"closed"} message on a clean shutdown, so this may fire twice;
        // the hook's handler is idempotent.
        onEvent({ type: 'closed' })
      }
    }
    ws.onerror = () => {
      // onclose always follows onerror for WebSocket; handled there.
    }
  })
}

/** Pushes a chunk of base64-encoded PCM16 (16kHz, mono) mic audio into a running session. */
export async function sendGeminiLiveAudioChunk(sessionId: string, chunkBase64: string): Promise<void> {
  const ws = geminiLiveSockets.get(sessionId)
  if (!ws || ws.readyState !== WebSocket.OPEN) return
  ws.send(JSON.stringify({ type: 'audio', data: chunkBase64 }))
}

export async function stopGeminiLiveSession(sessionId: string): Promise<void> {
  const ws = geminiLiveSockets.get(sessionId)
  if (!ws) return
  geminiLiveSockets.delete(sessionId)
  ws.close()
}

export async function cancelChatMessage(chatId: string): Promise<void> {
  if (typeof window === 'undefined' || !isTauriRuntime()) {
    const API_BASE = getApiBase();
    await authFetch(`${API_BASE}/cancel-chat`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ chatId })
    });
    return;
  }
  const { invoke } = await import('@tauri-apps/api/core')
  await invoke('cancel_chat_message', { chatId })
}

export async function getRecentInteractions(limit = 50, chatId?: string | null, workspacePath?: string | null): Promise<InteractionMemory[]> {
  if (typeof window === 'undefined' || !isTauriRuntime()) {
    const API_BASE = getApiBase();
    try {
      const params = new URLSearchParams({ limit: String(limit) });
      if (chatId) params.set('chatId', chatId);
      if (workspacePath) params.set('workspacePath', workspacePath);
      const res = await authFetch(`${API_BASE}/interactions?${params.toString()}`);
      return await res.json();
    } catch (e) {
      console.error("Failed to fetch chat history from local server:", e);
      return [];
    }
  }
  const { invoke } = await import('@tauri-apps/api/core')
  return invoke<InteractionMemory[]>('get_recent_interactions', { limit, chatId, workspacePath })
}

export async function getConversationSnapshot(chatId: string, beforeId?: number | null, limit = 50): Promise<ConversationSnapshot> {
  if (typeof window === 'undefined' || !isTauriRuntime()) {
    const params = new URLSearchParams({ chatId, limit: String(limit) })
    if (beforeId != null) params.set('beforeId', String(beforeId))
    const response = await authFetch(`${getApiBase()}/conversation-snapshot?${params}`)
    if (!response.ok) throw new Error(`Conversation snapshot failed: ${response.status}`)
    return response.json()
  }
  const { invoke } = await import('@tauri-apps/api/core')
  return invoke<ConversationSnapshot>('get_conversation_snapshot', { chatId, beforeId, limit })
}

export async function getConversationChanges(chatId: string, after: number, limit = 100): Promise<ConversationChanges> {
  if (typeof window === 'undefined' || !isTauriRuntime()) {
    const params = new URLSearchParams({ chatId, after: String(after), limit: String(limit) })
    const response = await authFetch(`${getApiBase()}/conversation-changes?${params}`)
    if (!response.ok) throw new Error(`Conversation changes failed: ${response.status}`)
    return response.json()
  }
  const { invoke } = await import('@tauri-apps/api/core')
  return invoke<ConversationChanges>('get_conversation_changes', { chatId, after, limit })
}

export async function saveSystemInteraction(
  chatId: string,
  userText: string,
  aiText: string,
  provider: string,
  model: string,
): Promise<any> {
  if (typeof window === 'undefined' || !isTauriRuntime()) {
    const API_BASE = getApiBase();
    try {
      const res = await authFetch(`${API_BASE}/interactions`, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ chatId, userText, aiText, provider, model }),
      });
      return await res.json();
    } catch (e) {
      console.error("Failed to save system interaction on local server:", e);
      return { success: false };
    }
  }
  const { invoke } = await import('@tauri-apps/api/core')
  return invoke('save_system_interaction', { chatId, userText, aiText, provider, model })
}

export async function saveInteractionAgentActivity(
  interactionId: number,
  activity: AgentProgress[],
): Promise<void> {
  if (typeof window === 'undefined' || !isTauriRuntime()) {
    const API_BASE = getApiBase();
    try {
      const res = await authFetch(`${API_BASE}/interactions/agent-activity`, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ interactionId, activity }),
      });
      if (!res.ok) {
        throw new Error(`HTTP ${res.status}`);
      }
    } catch (error) {
      console.error('Failed to persist agent activity:', error);
    }
    return;
  }
  const { invoke } = await import('@tauri-apps/api/core')
  await invoke('save_interaction_agent_activity', { interactionId, activity })
}

export async function pendingCompanionChat(acknowledgedId?: string): Promise<string | null> {
  if (!isTauriRuntime()) return null
  const { invoke } = await import('@tauri-apps/api/core')
  return invoke<string | null>('pending_companion_chat', { acknowledgedId: acknowledgedId ?? null })
}

export async function listChatSessions(): Promise<ChatSession[]> {
  if (typeof window === 'undefined' || !isTauriRuntime()) {
    const API_BASE = getApiBase();
    try {
      const res = await authFetch(`${API_BASE}/chat-sessions`);
      const data = await res.json();
      return Array.isArray(data) ? data : [];
    } catch (e) {
      console.error("Failed to fetch chat sessions from local server:", e);
      return [];
    }
  }
  const { invoke } = await import('@tauri-apps/api/core')
  return invoke<ChatSession[]>('list_chat_sessions')
}

export async function updateChatSessionWorkspace(chatId: string, workspacePath: string | null): Promise<void> {
  if (typeof window === 'undefined' || !isTauriRuntime()) {
    const res = await authFetch(`${getApiBase()}/chat-sessions/workspace`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ chatId, workspacePath })
    })
    if (!res.ok) {
      const data = await res.json().catch(() => null)
      throw new Error(data?.error || `Could not save conversation workspace (HTTP ${res.status})`)
    }
    return
  }
  const { invoke } = await import('@tauri-apps/api/core')
  await invoke('update_chat_session_workspace', { chatId, workspacePath })
}

export async function deleteChatSession(chatId: string): Promise<number> {
  if (typeof window === 'undefined' || !isTauriRuntime()) {
    const API_BASE = getApiBase();
    try {
      const params = new URLSearchParams({ chatId });
      const res = await authFetch(`${API_BASE}/chat-sessions/delete?${params.toString()}`, { method: 'POST' });
      const data = await res.json();
      return typeof data?.deleted === 'number' ? data.deleted : 0;
    } catch (e) {
      console.error("Failed to delete chat session on local server:", e);
      return 0;
    }
  }
  const { invoke } = await import('@tauri-apps/api/core')
  return invoke<number>('delete_chat_session', { chatId })
}

export async function renameChatSession(chatId: string, newTitle: string): Promise<number> {
  if (typeof window === 'undefined' || !isTauriRuntime()) {
    const API_BASE = getApiBase();
    try {
      const res = await authFetch(`${API_BASE}/chat-sessions/rename`, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ chatId, newTitle })
      });
      const data = await res.json();
      return typeof data?.updated === 'number' ? data.updated : 0;
    } catch (e) {
      console.error("Failed to rename chat session on local server:", e);
      return 0;
    }
  }
  const { invoke } = await import('@tauri-apps/api/core')
  return invoke<number>('rename_chat_session', { chatId, newTitle })
}

export async function getProfileValue(key: string): Promise<string> {
  if (typeof window === 'undefined' || !isTauriRuntime()) {
    const API_BASE = getApiBase();
    try {
      const params = new URLSearchParams({ key });
      const res = await authFetch(`${API_BASE}/profile?${params.toString()}`);
      const data = await res.json();
      return data.value || '';
    } catch (e) {
      console.error("Failed to get profile key from local server:", e);
      return '';
    }
  }
  const { invoke } = await import('@tauri-apps/api/core')
  return invoke<string | null>('get_profile_value', { key }).then(res => res || '')
}

export async function setProfileValue(key: string, value: string): Promise<boolean> {
  if (typeof window === 'undefined' || !isTauriRuntime()) {
    const API_BASE = getApiBase();
    try {
      const res = await authFetch(`${API_BASE}/profile`, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ key, value })
      });
      const data = await res.json();
      return data.status === 'ok';
    } catch (e) {
      console.error("Failed to set profile key on local server:", e);
      return false;
    }
  }
  const { invoke } = await import('@tauri-apps/api/core')
  return invoke<void>('set_profile_value', { key, value }).then(() => true).catch(() => false)
}

export async function wikiOverview(workspace?: string | null) {
  if (typeof window === 'undefined' || !isTauriRuntime()) {
    const params = new URLSearchParams();
    if (workspace) params.set('workspace', workspace);
    const res = await authFetch(`${getApiBase()}/wiki/overview?${params.toString()}`);
    if (!res.ok) throw new Error(`Failed to load wiki overview (${res.status})`);
    return res.json();
  }
  const { invoke } = await import('@tauri-apps/api/core');
  return invoke('wiki_overview', { workspace: workspace || null });
}

export async function wikiReadPage(path: string, workspace?: string | null) {
  if (typeof window === 'undefined' || !isTauriRuntime()) {
    const params = new URLSearchParams({ path });
    if (workspace) params.set('workspace', workspace);
    const res = await authFetch(`${getApiBase()}/wiki/page?${params.toString()}`);
    if (!res.ok) throw new Error(`Failed to read wiki page (${res.status})`);
    return res.json();
  }
  const { invoke } = await import('@tauri-apps/api/core');
  return invoke('wiki_read_page', { path, workspace: workspace || null });
}

export async function wikiWritePage(payload: {
  path: string;
  title?: string;
  tags?: string[];
  summary?: string;
  body?: string;
  rawContent?: string;
}) {
  if (typeof window === 'undefined' || !isTauriRuntime()) {
    const res = await authFetch(`${getApiBase()}/wiki/page`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(payload),
    });
    if (!res.ok) throw new Error(`Failed to save wiki page (${res.status})`);
    return res.json();
  }
  const { invoke } = await import('@tauri-apps/api/core');
  return invoke('wiki_write_page', {
    path: payload.path,
    title: payload.title ?? null,
    tags: payload.tags ?? null,
    summary: payload.summary ?? null,
    body: payload.body ?? null,
    rawContent: payload.rawContent ?? null,
  });
}

export async function wikiDeletePage(path: string): Promise<void> {
  if (typeof window === 'undefined' || !isTauriRuntime()) {
    const params = new URLSearchParams({ path });
    const res = await authFetch(`${getApiBase()}/wiki/page?${params.toString()}`, {
      method: 'DELETE',
    });
    if (!res.ok) throw new Error(`Failed to delete wiki page (${res.status})`);
    return;
  }
  const { invoke } = await import('@tauri-apps/api/core');
  await invoke('wiki_delete_page', { path });
}

export async function wikiSaveProfile(name: string, preferences: string) {
  if (typeof window === 'undefined' || !isTauriRuntime()) {
    const res = await authFetch(`${getApiBase()}/wiki/profile`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ name, preferences }),
    });
    if (!res.ok) throw new Error(`Failed to save wiki profile (${res.status})`);
    return res.json();
  }
  const { invoke } = await import('@tauri-apps/api/core');
  return invoke('wiki_save_profile', { name, preferences });
}

export async function wikiIngest(workspace?: string | null, sourcePath?: string | null): Promise<string> {
  if (typeof window === 'undefined' || !isTauriRuntime()) {
    const res = await authFetch(`${getApiBase()}/wiki/ingest`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ workspace: workspace || null, sourcePath: sourcePath || null }),
    });
    const data = await res.json();
    if (!res.ok || data.ok === false) throw new Error(data.error || 'Wiki ingest failed');
    return data.report || '';
  }
  const { invoke } = await import('@tauri-apps/api/core');
  return invoke<string>('wiki_ingest', { workspace: workspace || null, sourcePath: sourcePath || null });
}

export async function wikiLint(workspace?: string | null): Promise<string> {
  if (typeof window === 'undefined' || !isTauriRuntime()) {
    const res = await authFetch(`${getApiBase()}/wiki/lint`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ workspace: workspace || null }),
    });
    const data = await res.json();
    if (!res.ok || data.ok === false) throw new Error(data.error || 'Wiki lint failed');
    return data.report || '';
  }
  const { invoke } = await import('@tauri-apps/api/core');
  return invoke<string>('wiki_lint', { workspace: workspace || null });
}

export async function wikiPromoteInbox(inboxId: string, workspace?: string | null): Promise<string> {
  if (typeof window === 'undefined' || !isTauriRuntime()) {
    const res = await authFetch(`${getApiBase()}/wiki/promote`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ inboxId, workspace: workspace || null }),
    });
    const data = await res.json();
    if (!res.ok || data.ok === false) throw new Error(data.error || 'Wiki promote failed');
    return data.report || '';
  }
  const { invoke } = await import('@tauri-apps/api/core');
  return invoke<string>('wiki_promote_inbox', { inboxId, workspace: workspace || null });
}

export async function wikiOpenFolder(): Promise<string> {
  if (typeof window === 'undefined' || !isTauriRuntime()) {
    const overview = await wikiOverview();
    return overview.wikiPath || '';
  }
  const { invoke } = await import('@tauri-apps/api/core');
  return invoke<string>('wiki_open_folder');
}

export async function clearChatHistory(chatId?: string | null): Promise<number> {
  if (typeof window === 'undefined' || !isTauriRuntime()) {
    const API_BASE = getApiBase();
    try {
      const params = new URLSearchParams();
      if (chatId) params.set('chatId', chatId);
      const suffix = params.toString() ? `?${params.toString()}` : '';
      const res = await authFetch(`${API_BASE}/interactions/clear${suffix}`, { method: 'POST' });
      const data = await res.json();
      return data.status === 'ok' ? 1 : 0;
    } catch (e) {
      console.error("Failed to clear chat history on local server:", e);
      return 0;
    }
  }
  const { invoke } = await import('@tauri-apps/api/core')
  return invoke<number>('clear_chat_history', { chatId })
}

export async function truncateInteractionsFrom(chatId: string | null | undefined, fromId: number): Promise<number> {
  if (typeof window === 'undefined' || !isTauriRuntime()) {
    const API_BASE = getApiBase();
    try {
      const params = new URLSearchParams();
      if (chatId) params.set('chatId', chatId);
      params.set('fromId', String(fromId));
      const res = await authFetch(`${API_BASE}/interactions/truncate?${params.toString()}`, { method: 'POST' });
      const data = await res.json();
      return data.status === 'ok' ? 1 : 0;
    } catch (e) {
      console.error("Failed to truncate interactions on web:", e);
      return 0;
    }
  }
  const { invoke } = await import('@tauri-apps/api/core')
  return invoke<number>('truncate_interactions_from', { chatId, fromId })
}

export async function listSavedPictures(): Promise<PictureEntry[]> {
  if (typeof window === 'undefined' || !isTauriRuntime()) {
    const API_BASE = getApiBase();
    try {
      const res = await authFetch(`${API_BASE}/pictures?_t=${Date.now()}`);
      const pictures = await res.json();
      const timestamp = Date.now();
      return Array.isArray(pictures)
        ? pictures.map((picture) => {
            const pictureUrl = picture.url ? `${API_BASE.replace('/api', '')}${picture.url}?_t=${timestamp}` : undefined
            return {
              ...picture,
              path: pictureUrl || picture.path,
              thumbnailPath: undefined,
              thumbnailUrl: pictureUrl,
              url: pictureUrl || picture.url,
            }
          })
        : [];
    } catch (e) {
      console.error("Failed to fetch saved pictures from local server:", e);
      return [];
    }
  }
  const { invoke } = await import('@tauri-apps/api/core')
  return invoke<PictureEntry[]>('list_pictures')
}

export async function deleteSavedPicture(id: string): Promise<void> {
  if (typeof window === 'undefined' || !isTauriRuntime()) {
    const API_BASE = getApiBase();
    await authFetch(`${API_BASE}/pictures/${encodeURIComponent(id)}`, { method: 'DELETE' });
    return;
  }
  const { invoke } = await import('@tauri-apps/api/core')
  return invoke<void>('delete_picture', { id })
}

export async function generateImages(
  request: ImageGenRequest
): Promise<ImageGenResponse> {
  if (typeof window === 'undefined' || !isTauriRuntime()) {
    const API_BASE = getApiBase()
    const res = await authFetch(`${API_BASE}/image-generate`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({
        prompt: request.prompt,
        negativePrompt: request.negativePrompt,
        aspectRatio: request.aspectRatio ?? '1:1',
        numImages: request.numImages ?? 1,
        model: request.model,
        provider: request.provider,
      }),
    })
    if (!res.ok) {
      const err = await res.json().catch(() => null)
      throw new Error(err?.error || `Image generation failed: HTTP ${res.status}`)
    }
    const data = await res.json()
    // Normalize image URLs for web mode
    const images: PictureEntry[] = Array.isArray(data.images)
      ? data.images.map((pic: PictureEntry) => {
          const pictureUrl = pic.url ? `${API_BASE.replace('/api', '')}${pic.url}` : pic.url
          return { ...pic, url: pictureUrl, thumbnailUrl: pictureUrl }
        })
      : []
    return { ...data, images }
  }
  // Desktop / Tauri mode
  const { invoke } = await import('@tauri-apps/api/core')
  return invoke<ImageGenResponse>('generate_images', { request })
}

/** Fetch which image-generation providers are currently configured on the backend. */
export async function getImageGenProviders(): Promise<ImageGenProviders> {
  if (typeof window === 'undefined' || !isTauriRuntime()) {
    const API_BASE = getApiBase()
    try {
      const res = await authFetch(`${API_BASE}/image-gen/providers`)
      if (res.ok) return await res.json()
    } catch (_) { /* ignore */ }
    return { active: 'nanobanana', available: ['nanobanana'] }
  }
  // Desktop / Tauri: read config to know which keys are set
  try {
    const { invoke } = await import('@tauri-apps/api/core')
    const config = await invoke<Record<string, string>>('get_config')
    const available: string[] = []
    if (config.api_key)            available.push('nanobanana')
    if (config.openai_api_key)     available.push('dalle')
    if (config.stability_api_key)  available.push('stability')
    if (config.ideogram_api_key)   available.push('ideogram')
    if (config.replicate_api_key)  available.push('replicate')
    if (available.length === 0)    available.push('nanobanana')
    const active = available.includes(config.image_gen_provider)
      ? config.image_gen_provider
      : available[0]
    return { active, available }
  } catch (_) {
    return { active: 'nanobanana', available: ['nanobanana'] }
  }
}

/** Updates the default image generation provider in the configuration. */
export async function setDefaultImageProvider(provider: string): Promise<boolean> {
  if (typeof window === 'undefined' || !isTauriRuntime()) {
    const API_BASE = getApiBase()
    try {
      const getRes = await authFetch(`${API_BASE}/config`)
      if (!getRes.ok) return false
      const config = await getRes.json()
      config.image_gen_provider = provider
      const saveRes = await authFetch(`${API_BASE}/config`, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify(config)
      })
      return saveRes.ok
    } catch (_) {
      return false
    }
  }

  // Desktop / Tauri
  try {
    const { invoke } = await import('@tauri-apps/api/core')
    const config = await invoke<any>('get_config')
    config.image_gen_provider = provider
    await invoke('update_config', { config })
    return true
  } catch (_) {
    return false
  }
}



export async function submitToolApproval(token: string, approved: boolean, answer?: string): Promise<void> {
  if (typeof window === 'undefined' || !isTauriRuntime()) {
    const API_BASE = getApiBase();
    await authFetch(`${API_BASE}/submit-approval`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ token, approved, answer }),
    });
    return;
  }
  const { invoke } = await import('@tauri-apps/api/core')
  return invoke('submit_tool_approval', { token, approved, answer })
}

export async function proposeCodeEdits(root: string, edits: CodeEdit[]): Promise<CodeEditProposal> {
  if (typeof window === 'undefined' || !isTauriRuntime()) {
    return { approvalRequired: false, approvalToken: '', edits: [] };
  }
  const { invoke } = await import('@tauri-apps/api/core')
  return invoke<CodeEditProposal>('propose_desktop_code_edits', { root, edits })
}

export async function applyCodeEdits(root: string, edits: CodeEdit[], approvalToken: string) {
  if (typeof window === 'undefined' || !isTauriRuntime()) {
    return;
  }
  const { invoke } = await import('@tauri-apps/api/core')
  return invoke('apply_desktop_code_edits', { root, edits, approvalToken })
}

export async function listen<T>(event: string, handler: (event: { payload: T }) => void): Promise<() => void> {
  if (typeof window === 'undefined' || !isTauriRuntime()) {
    return () => {};
  }
  const { listen: tauriListen } = await import('@tauri-apps/api/event');
  return tauriListen<T>(event, handler);
}

export function convertFileSrc(filePath: string, protocol = 'asset'): string {
  if (!filePath) return ''
  if (
    filePath.startsWith('http://') ||
    filePath.startsWith('https://') ||
    filePath.startsWith('blob:') ||
    filePath.startsWith('data:')
  ) {
    return filePath
  }
  // If it's already an API route (/api/...)
  if (filePath.startsWith('/api/')) {
    const apiBase = getLocalApiBase()
    const prefix = apiBase.replace(/\/api\/?$/, '')
    return prefix ? `${prefix}${filePath}` : filePath
  }
  // If it's a web-relative path or root-relative static asset (/assets/...)
  if (
    filePath.startsWith('/') &&
    !filePath.startsWith('/home/') &&
    !filePath.startsWith('/root/') &&
    !filePath.startsWith('/tmp/') &&
    !filePath.startsWith('/var/') &&
    !filePath.startsWith('/usr/')
  ) {
    return filePath
  }
  // If filePath points to a picture in Mint pictures directory
  if (filePath.includes('/pictures/') || filePath.includes('\\pictures\\')) {
    const filename = filePath.split(/[/\\]/).pop()
    if (filename) {
      const apiBase = getLocalApiBase()
      if (filename.endsWith('.thumb.png')) {
        return `${apiBase}/thumbnails/${encodeURIComponent(filename)}`
      }
      return `${apiBase}/pictures/${encodeURIComponent(filename)}`
    }
  }
  if (typeof window === 'undefined' || !isTauriRuntime()) {
    const API_BASE = getApiBase()
    return `${API_BASE}/media?path=${encodeURIComponent(filePath)}`
  }
  const internals = (window as any).__TAURI_INTERNALS__;
  if (internals && typeof internals.convertFileSrc === 'function') {
    return internals.convertFileSrc(filePath, protocol);
  }
  const path = filePath.startsWith('\\\\?\\') ? filePath.substring(4) : filePath;
  return `https://asset.localhost/${encodeURIComponent(path)}`;
}

/**
 * Opens an external URL in the system's default browser (via Tauri desktop action in Tauri runtime,
 * or window.open in fallback browser environments).
 */
export async function openExternal(url: string): Promise<any> {
  if (isTauriRuntime()) {
    const { invoke } = await import('@tauri-apps/api/core')
    return invoke('run_desktop_action', { action: { type: 'open_url', target: url } })
  }
  if (typeof window !== 'undefined') {
    return window.open(url, '_blank', 'noopener,noreferrer')
  }
}

let activeWebLinkInterceptorCleanup: (() => void) | null = null

const baseInstallExternalLinkInterceptor = createExternalLinkInterceptor(openExternal)

/**
 * Global link interceptor: Catches clicks on anchor tags pointing to external URLs
 * and opens them via Tauri desktop actions when running in a Tauri webview.
 */
export const installExternalLinkInterceptor = (
  targetDocument: Document | null = typeof document !== 'undefined' ? document : null
): () => void => {
  if (!targetDocument || !isTauriRuntime()) return () => {}
  return baseInstallExternalLinkInterceptor(targetDocument)
}

export function installTauriAdapters() {
  if (typeof document !== 'undefined' && isTauriRuntime()) {
    if (activeWebLinkInterceptorCleanup) {
      activeWebLinkInterceptorCleanup()
    }
    activeWebLinkInterceptorCleanup = installExternalLinkInterceptor(document)
  }

  if (typeof window === 'undefined' || !isTauriRuntime()) {
    console.warn(`Not running inside Tauri. Connecting to local API server fallback at ${getApiBase()}.`);
    const API_BASE = getApiBase();

    (window as any).settingsApi = {
      getSettings: async () => {
        try {
          const res = await authFetch(`${API_BASE}/config`, { timeoutMs: 5000 });
          return await res.json();
        } catch (e) {
          console.error("Failed to fetch settings from local server:", e);
          return {};
        }
      },
      getUpdaterStatus: async () => ({ supported: false, message: 'Desktop updates are only available in the Tauri app.' }),
      checkForUpdates: async () => ({ available: false, supported: false, message: 'Desktop updates are only available in the Tauri app.' }),
      installAvailableUpdate: async () => 'Desktop updates are only available in the Tauri app.',
      saveSettings: async (config: any) => {
        try {
          const res = await authFetch(`${API_BASE}/config`, {
            method: 'POST',
            headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify(config)
          });
          const data = await res.json();
          if (res.ok) dispatchWebSettingsChanged(config)
          return data;
        } catch (e) {
          console.error("Failed to save settings to local server:", e);
          return {};
        }
      },
      closeSettings: () => {
        window.location.hash = '#/';
      },
      quitApp: () => undefined,
      openExternal: (url: string) => openExternal(url),
      openFolder: async () => ({ success: false, message: 'Opening local folders is only available in the desktop app.' }),
    };

    (window as any).spotlightAPI = {
      submit: () => {},
      executeAction: async (action: any) => {
        try {
          const res = await authFetch(`${API_BASE}/action`, {
            method: 'POST',
            headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify(action)
          });
          return await res.json();
        } catch (e) {
          return { success: false, message: String(e) };
        }
      },
      close: () => {},
      hide: () => {},
      resize: () => {},
      getSettings: async () => {
        try {
          const res = await authFetch(`${API_BASE}/config`);
          return await res.json();
        } catch (e) {
          return {};
        }
      },
      onSettingsChanged: () => {},
    };

    (window as any).widgetAPI = {
      onStateChange: () => {},
      openChat: async () => {},
      setVisible: async () => {},
      startDragging: async () => {},
    };

    (window as any).api = {
      sendMessage: async (message: string, imageDataUri?: string | null, audioDataUri?: string | null, documentAttachment?: DocumentAttachment | null) => {
        try {
          const res = await authFetch(`${API_BASE}/chat`, {
            method: 'POST',
            headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify({ message, imageDataUri, audioDataUri, documentAttachment })
          });
          const data = await res.json().catch(() => null);
          if (!res.ok) {
            return {
              provider: 'error',
              model: 'error',
              text: data?.text || data?.message || data?.status || `Local API returned HTTP ${res.status}`,
            };
          }
          if (!data || typeof data.text !== 'string') {
            return { provider: 'error', model: 'error', text: 'Local API returned an invalid chat response.' };
          }
          return data;
        } catch (e) {
          console.error("Failed to send message to local server:", e);
          return { provider: 'error', model: 'error', text: `Failed to connect to Local API Server: ${e}` };
        }
      },
      closeWindow: () => {},
      minimizeWindow: () => {},
      quitApp: () => undefined,
      maximizeWindow: () => {},
      resetChat: async () => {
        try {
          const res = await authFetch(`${API_BASE}/interactions/clear`, { method: 'POST' });
          const data = await res.json();
          return data.status === 'ok' ? 1 : 0;
        } catch (e) {
          return 0;
        }
      },
      getChatHistory: async () => {
        try {
          const res = await authFetch(`${API_BASE}/interactions`);
          return await res.json();
        } catch (e) {
          console.error("Failed to fetch chat history from local server:", e);
          return [];
        }
      },
      listSavedPictures,
      deleteSavedPicture,
      openSettings: () => {
        window.location.hash = '#/settings';
      },
      readClipboard: async () => '',
      writeClipboard: async () => {},
      getSystemInfo: async () => {
        try {
          const res = await authFetch(`${API_BASE}/status`);
          return await res.json();
        } catch (e) {
          return { backend: 'browser-fallback' };
        }
      },
      getWeather: async (city: string) => {
        try {
          const res = await authFetch(`${API_BASE}/weather?city=${encodeURIComponent(city)}`);
          return await res.json();
        } catch (e) {
          return { error: String(e) };
        }
      },
      getSettings: async () => {
        try {
          const res = await authFetch(`${API_BASE}/config`);
          return await res.json();
        } catch (e) {
          return {};
        }
      },
      saveSettings: async (config: any) => {
        try {
          const res = await authFetch(`${API_BASE}/config`, {
            method: 'POST',
            headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify(config)
          });
          const data = await res.json();
          if (res.ok) dispatchWebSettingsChanged(config)
          return data;
        } catch (e) {
          return {};
        }
      },
      closeSettings: async () => {
        if (window.location.hash.includes('settings')) {
          window.history.replaceState(null, '', window.location.pathname + window.location.search)
        }
      },
      onSettingsChanged: (callback: (config: any) => void) => {
        window.addEventListener(WEB_SETTINGS_CHANGED_EVENT, (event) => {
          callback((event as CustomEvent).detail)
        })
      },
      startVision: () => {},
      getSmartContext: async () => {
        try {
          const res = await authFetch(`${API_BASE}/smart-context`);
          return await res.json();
        } catch (e) {
          return {};
        }
      },
      onProactiveSuggestion: async () => () => {},
      onProactiveNotification: async () => () => {},
      toggleProactive: () => {},
      recordBehavior: () => {},
      executeProactiveAction: async (action: any) => {
        try {
          const res = await authFetch(`${API_BASE}/action`, {
            method: 'POST',
            headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify(action)
          });
          return await res.json();
        } catch (e) {
          return { success: false, message: String(e) };
        }
      },
      executeApprovedAction: async (action: any) => {
        try {
          const res = await authFetch(`${API_BASE}/action`, {
            method: 'POST',
            headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify(action)
          });
          return await res.json();
        } catch (e) {
          return { success: false, message: String(e) };
        }
      },
      onSpotlightToChat: async () => () => {},
      notifyAiResponse: (preview: string, chatId?: string) => sendBrowserNotification(preview, chatId, openNotificationChat),
      clearAiNotifications: clearBrowserNotifications,
      getTtsUrls: async () => [],
      setAiState: () => {},
      openExternal: (url: string) => openExternal(url),
    };
    return;
  }

  const settingsChanged = async (callback: (config: any) => void) => {
    const { listen } = await import('@tauri-apps/api/event')
    void listen<any>('settings-changed', (event) => callback(event.payload))
  }
  const executeAction = async (action: any, approved = false) => {
    const { invoke } = await import('@tauri-apps/api/core')
    return invoke('run_desktop_action', { action: { ...action, approved } })
  }

  window.settingsApi = {
    getSettings: async () => {
      const { invoke } = await import('@tauri-apps/api/core')
      return invoke('get_config')
    },
    getUpdaterStatus: async () => {
      const { invoke } = await import('@tauri-apps/api/core')
      return invoke('get_updater_status')
    },
    checkForUpdates: async () => {
      const { invoke } = await import('@tauri-apps/api/core')
      return invoke('check_for_updates')
    },
    installAvailableUpdate: async () => {
      const { invoke } = await import('@tauri-apps/api/core')
      return invoke('install_available_update', { approved: true })
    },
    saveSettings: async (config) => {
      const { invoke } = await import('@tauri-apps/api/core')
      return invoke('update_config', { config })
    },
    closeSettings: async () => {
      const { invoke } = await import('@tauri-apps/api/core')
      const { getCurrentWindow } = await import('@tauri-apps/api/window')
      return invoke('close_desktop_window', { label: getCurrentWindow().label })
    },
    quitApp: async () => {
      const { invoke } = await import('@tauri-apps/api/core')
      return void invoke('exit_app')
    },
    openExternal: (url: string) => openExternal(url),
    openFolder: async (path) => {
      const { invoke } = await import('@tauri-apps/api/core')
      return invoke('open_folder', { path })
    },
  }

  window.spotlightAPI = {
    submit: async (query) => {
      const { invoke } = await import('@tauri-apps/api/core')
      return void invoke('submit_spotlight', { query })
    },
    executeAction: async (action) => {
      const { invoke } = await import('@tauri-apps/api/core')
      if (action.type === 'clipboard_write') {
        await navigator.clipboard.writeText(action.target)
        return { success: true }
      }
      return invoke('run_desktop_action', { action })
    },
    close: async () => {
      const { invoke } = await import('@tauri-apps/api/core')
      const { getCurrentWindow } = await import('@tauri-apps/api/window')
      return invoke('close_desktop_window', { label: getCurrentWindow().label })
    },
    hide: async () => {
      const { invoke } = await import('@tauri-apps/api/core')
      const { getCurrentWindow } = await import('@tauri-apps/api/window')
      return invoke('hide_desktop_window', { label: getCurrentWindow().label })
    },
    resize: async (width, height) => {
      const { invoke } = await import('@tauri-apps/api/core')
      const { getCurrentWindow } = await import('@tauri-apps/api/window')
      return void invoke('resize_desktop_window', {
        label: getCurrentWindow().label,
        width,
        height,
      })
    },
    getSettings: async () => {
      const { invoke } = await import('@tauri-apps/api/core')
      return invoke('get_config')
    },
    onSettingsChanged: settingsChanged,
  }

  window.widgetAPI = {
    onStateChange: async (callback) => {
      const { listen } = await import('@tauri-apps/api/event')
      void listen<string>('widget-state', (event) => callback(event.payload))
    },
    openChat: async () => {},
    setVisible: async () => {},
    startDragging: async () => {},
  }

  window.api = {
    sendMessage: (message, imageDataUri, audioDataUri, documentAttachment) => sendChatMessage(message, imageDataUri, audioDataUri, undefined, documentAttachment),
    closeWindow: async () => {
      const { invoke } = await import('@tauri-apps/api/core')
      const { getCurrentWindow } = await import('@tauri-apps/api/window')
      return invoke('hide_desktop_window', { label: getCurrentWindow().label })
    },
    minimizeWindow: async () => {
      const { getCurrentWindow } = await import('@tauri-apps/api/window')
      return void getCurrentWindow().minimize()
    },
    quitApp: async () => {
      const { invoke } = await import('@tauri-apps/api/core')
      return void invoke('exit_app')
    },
    maximizeWindow: async () => {
      const { getCurrentWindow } = await import('@tauri-apps/api/window')
      return void getCurrentWindow().toggleMaximize()
    },
    resetChat: clearChatHistory,
    getChatHistory: () => getRecentInteractions(50),
    listSavedPictures,
    deleteSavedPicture,
    openSettings: async () => {
      const { invoke } = await import('@tauri-apps/api/core')
      return invoke('open_window', { kind: 'settings' })
    },
    readClipboard: () => navigator.clipboard.readText(),
    writeClipboard: (text) => navigator.clipboard.writeText(text),
    getSystemInfo: async () => ({ backend: 'rust' }),
    getWeather: async (city) => {
      const { invoke } = await import('@tauri-apps/api/core')
      return invoke('get_weather', { city })
    },
    getSettings: async () => {
      const { invoke } = await import('@tauri-apps/api/core')
      return invoke('get_config')
    },
    saveSettings: async (config) => {
      const { invoke } = await import('@tauri-apps/api/core')
      return invoke('update_config', { config })
    },
    onSettingsChanged: settingsChanged,
    startVision: async () => {
      const { invoke } = await import('@tauri-apps/api/core')
      return invoke('start_live_translate')
    },
    getSmartContext: async () => {
      const { invoke } = await import('@tauri-apps/api/core')
      return invoke('get_smart_context')
    },
    onProactiveSuggestion: async (callback) => {
      const { listen } = await import('@tauri-apps/api/event')
      return listen<any>('proactive-suggestion', (event) => callback(event.payload))
    },
    onProactiveNotification: async (callback) => {
      const { listen } = await import('@tauri-apps/api/event')
      return listen<any>('proactive-notification', (event) => callback(event.payload))
    },
    toggleProactive: async (enabled) => {
      const { invoke } = await import('@tauri-apps/api/core')
      return void invoke('toggle_proactive', { enabled })
    },
    recordBehavior: async (context) => {
      const { invoke } = await import('@tauri-apps/api/core')
      return void invoke('save_behavior_context', { context })
    },
    executeProactiveAction: (action) => executeAction(action),
    executeApprovedAction: (action) => executeAction(action, true),
    onSpotlightToChat: async (callback) => {
      const { listen } = await import('@tauri-apps/api/event')
      return listen<string>('spotlight-to-chat', (event) => callback(event.payload))
    },
    notifyAiResponse: async (preview, chatId) => {
      const { invoke } = await import('@tauri-apps/api/core')
      await invoke('send_mint_notification', { body: preview, chatId: chatId ?? null })
    },
    clearAiNotifications: () => {},
    getTtsUrls: async (text) => {
      const { invoke } = await import('@tauri-apps/api/core')
      return invoke('get_tts_urls', { text })
    },
    setAiState: async (state) => {
      const { invoke } = await import('@tauri-apps/api/core')
      return void invoke('set_ai_state', { state })
    },
    openExternal: (url: string) => openExternal(url),
  }
}

export async function listLearnedSkills(workspacePath?: string): Promise<LearnedSkill[]> {
  if (typeof window === 'undefined' || !isTauriRuntime()) {
    try {
      const API_BASE = getLocalApiBase()
      const params = new URLSearchParams()
      if (workspacePath?.trim()) params.set('workspacePath', workspacePath)
      const suffix = params.size ? `?${params.toString()}` : ''
      const res = await authFetch(`${API_BASE}/learned-skills${suffix}`)
      if (res.ok) {
        return await res.json()
      }
      const val = await getProfileValue('learned-skills-web-mock')
      if (val) {
        return JSON.parse(val)
      }
      return []
    } catch (e) {
      console.error("Failed to load web skills:", e)
      return []
    }
  }
  const { invoke } = await import('@tauri-apps/api/core')
  return invoke<LearnedSkill[]>('list_learned_skills', { workspacePath })
}

export async function addLearnedSkill(name: string, content: string): Promise<LearnedSkill> {
  if (typeof window === 'undefined' || !isTauriRuntime()) {
    try {
      const list = await listLearnedSkills()
      const newSkill: LearnedSkill = {
        id: Date.now(),
        name,
        sourcePath: 'ui_manual',
        content,
        updatedAt: new Date().toISOString()
      }
      list.push(newSkill)
      await setProfileValue('learned-skills-web-mock', JSON.stringify(list))
      return newSkill
    } catch (e) {
      console.error("Failed to add web mock skill:", e)
      throw e
    }
  }
  const { invoke } = await import('@tauri-apps/api/core')
  return invoke<LearnedSkill>('add_learned_skill', { name, content })
}

export async function deleteLearnedSkill(name: string): Promise<number> {
  if (typeof window === 'undefined' || !isTauriRuntime()) {
    try {
      const list = await listLearnedSkills()
      const filtered = list.filter(s => s.name !== name)
      const deletedCount = list.length - filtered.length
      await setProfileValue('learned-skills-web-mock', JSON.stringify(filtered))
      return deletedCount
    } catch (e) {
      console.error("Failed to delete web mock skill:", e)
      return 0
    }
  }
  const { invoke } = await import('@tauri-apps/api/core')
  return invoke<number>('delete_learned_skill', { name })
}

export interface SubagentDefinition {
  name: string
  description: string
  tools: string[] | null
  model: string | null
  provider: string | null
  systemPrompt: string
  sourcePath: string
}

export interface SubagentDraft {
  name: string
  description: string
  tools: string[] | null
  model: string | null
  provider: string | null
  systemPrompt: string
  scope: 'global' | 'workspace'
  previousSourcePath?: string | null
}

export async function listSubagents(workspacePath?: string): Promise<SubagentDefinition[]> {
  if (typeof window === 'undefined' || !isTauriRuntime()) {
    const res = await authFetch(`${getLocalApiBase()}/subagents`)
    if (!res.ok) return []
    return res.json()
  }
  const { invoke } = await import('@tauri-apps/api/core')
  return invoke<SubagentDefinition[]>('list_subagents', { workspacePath })
}

export async function saveSubagent(draft: SubagentDraft, workspacePath?: string): Promise<SubagentDefinition> {
  if (typeof window === 'undefined' || !isTauriRuntime()) {
    const res = await authFetch(`${getLocalApiBase()}/subagents`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(draft)
    })
    if (!res.ok) {
      const err = await res.json().catch(() => ({ error: 'Failed to save subagent.' }))
      throw new Error(err.error || 'Failed to save subagent.')
    }
    return res.json()
  }
  const { invoke } = await import('@tauri-apps/api/core')
  return invoke<SubagentDefinition>('save_subagent', { draft, workspacePath })
}

export async function deleteSubagent(sourcePath: string): Promise<void> {
  if (typeof window === 'undefined' || !isTauriRuntime()) {
    const res = await authFetch(`${getLocalApiBase()}/subagents/${encodeURIComponent(sourcePath)}`, {
      method: 'DELETE'
    })
    if (!res.ok) throw new Error('Failed to delete subagent.')
    return
  }
  const { invoke } = await import('@tauri-apps/api/core')
  await invoke('delete_subagent', { sourcePath })
}

export async function runSlashCommand(
  input: string,
  cwd?: string | null,
  chatId?: string | null
): Promise<import('../shared/platform').SlashResponse> {
  if (typeof window === 'undefined' || !isTauriRuntime()) {
    const res = await authFetch(`${getLocalApiBase()}/slash`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ input, cwd: cwd ?? null, chat_id: chatId ?? null })
    })
    if (!res.ok) return { kind: 'not_handled' }
    return res.json()
  }
  const { invoke } = await import('@tauri-apps/api/core')
  return invoke('run_slash_command', { input, cwd: cwd ?? null, chatId: chatId ?? null })
}

export async function listCronJobs(): Promise<CronJob[]> {
  if (typeof window === 'undefined' || !isTauriRuntime()) {
    const res = await authFetch(`${getLocalApiBase()}/cron`)
    if (!res.ok) return []
    return res.json()
  }
  const { invoke } = await import('@tauri-apps/api/core')
  return invoke<CronJob[]>('list_cron_jobs')
}

export async function addCronJob(draft: CronJobDraft): Promise<CronJob> {
  if (typeof window === 'undefined' || !isTauriRuntime()) {
    const res = await authFetch(`${getLocalApiBase()}/cron`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(draft)
    })
    if (!res.ok) {
      const err = await res.json().catch(() => ({ error: 'Failed to create scheduled task.' }))
      throw new Error(err.error || 'Failed to create scheduled task.')
    }
    return res.json()
  }
  const { invoke } = await import('@tauri-apps/api/core')
  return invoke<CronJob>('add_cron_job', { draft })
}

export async function updateCronJob(id: string, draft: CronJobDraft): Promise<CronJob | null> {
  if (typeof window === 'undefined' || !isTauriRuntime()) {
    const res = await authFetch(`${getLocalApiBase()}/cron/${encodeURIComponent(id)}`, {
      method: 'PATCH',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(draft)
    })
    if (!res.ok) {
      const err = await res.json().catch(() => ({ error: 'Failed to update scheduled task.' }))
      throw new Error(err.error || 'Failed to update scheduled task.')
    }
    return res.json()
  }
  const { invoke } = await import('@tauri-apps/api/core')
  return invoke<CronJob | null>('update_cron_job', { id, draft })
}

export async function removeCronJob(id: string): Promise<void> {
  if (typeof window === 'undefined' || !isTauriRuntime()) {
    const res = await authFetch(`${getLocalApiBase()}/cron/${encodeURIComponent(id)}`, {
      method: 'DELETE'
    })
    if (!res.ok) throw new Error('Failed to remove scheduled task.')
    return
  }
  const { invoke } = await import('@tauri-apps/api/core')
  await invoke('remove_cron_job', { id })
}

export async function setCronJobEnabled(id: string, enabled: boolean): Promise<CronJob | null> {
  if (typeof window === 'undefined' || !isTauriRuntime()) {
    const res = await authFetch(`${getLocalApiBase()}/cron/${encodeURIComponent(id)}/${enabled ? 'enable' : 'disable'}`, {
      method: 'POST'
    })
    if (!res.ok) throw new Error('Failed to update scheduled task.')
    return res.json()
  }
  const { invoke } = await import('@tauri-apps/api/core')
  return invoke<CronJob | null>('set_cron_job_enabled', { id, enabled })
}

export async function listLinkedFolders(): Promise<Record<string, LinkedFolder>> {
  if (typeof window === 'undefined' || !isTauriRuntime()) {
    const res = await authFetch(`${getLocalApiBase()}/linked-folders`)
    if (!res.ok) throw new Error('Failed to load linked folders')
    return res.json()
  }
  const { invoke } = await import('@tauri-apps/api/core')
  return invoke<Record<string, LinkedFolder>>('list_linked_folders')
}

export async function addLinkedFolder(draft: LinkedFolderDraft): Promise<void> {
  if (typeof window === 'undefined' || !isTauriRuntime()) {
    const res = await authFetch(`${getLocalApiBase()}/linked-folders`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(draft)
    })
    if (!res.ok) {
      const err = await res.json().catch(() => ({ error: 'Failed to link folder.' }))
      throw new Error(err.error || 'Failed to link folder.')
    }
    return
  }
  const { invoke } = await import('@tauri-apps/api/core')
  await invoke('add_linked_folder', { draft })
}

export async function updateLinkedFolderDescription(name: string, description: string | null): Promise<LinkedFolder> {
  if (typeof window === 'undefined' || !isTauriRuntime()) {
    const res = await authFetch(`${getLocalApiBase()}/linked-folders/${encodeURIComponent(name)}`, {
      method: 'PATCH',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ description })
    })
    if (!res.ok) {
      const err = await res.json().catch(() => ({ error: 'Failed to update folder description.' }))
      throw new Error(err.error || 'Failed to update folder description.')
    }
    return res.json()
  }
  const { invoke } = await import('@tauri-apps/api/core')
  return invoke<LinkedFolder>('update_linked_folder_description', { name, description })
}

export async function removeLinkedFolder(name: string): Promise<void> {
  if (typeof window === 'undefined' || !isTauriRuntime()) {
    const res = await authFetch(`${getLocalApiBase()}/linked-folders/${encodeURIComponent(name)}`, {
      method: 'DELETE'
    })
    if (!res.ok) throw new Error('Failed to unlink folder.')
    return
  }
  const { invoke } = await import('@tauri-apps/api/core')
  await invoke('remove_linked_folder', { name })
}

export async function linkedFolderStatus(name: string): Promise<LinkedFolderStatus> {
  const res = await authFetch(`${getLocalApiBase()}/linked-folders/${encodeURIComponent(name)}/status`)
  if (!res.ok) throw new Error('Failed to load folder status')
  return res.json()
}

export async function refreshLinkedFolder(name: string): Promise<LinkedFolderStatus> {
  const res = await authFetch(`${getLocalApiBase()}/linked-folders/${encodeURIComponent(name)}/refresh`, { method: 'POST' })
  if (!res.ok) throw new Error('Failed to refresh folder')
  return res.json()
}

export async function listLinkedFolderNotes(name: string): Promise<LinkedFolderNote[]> {
  const res = await authFetch(`${getLocalApiBase()}/linked-folders/${encodeURIComponent(name)}/notes`)
  if (!res.ok) throw new Error('Failed to load notes')
  return res.json()
}

export async function readLinkedFolderNote(name: string, id: string): Promise<string> {
  const res = await authFetch(`${getLocalApiBase()}/linked-folders/${encodeURIComponent(name)}/notes/${encodeURIComponent(id)}`)
  if (!res.ok) throw new Error('Failed to read note')
  return (await res.json()).content
}

export async function openLinkedFolderNote(name: string, id: string): Promise<void> {
  if (!isTauriRuntime()) return
  const { invoke } = await import('@tauri-apps/api/core')
  await invoke('open_linked_folder_note', { name, id })
}

export async function getWorkspaceSnapshot(operation: import('../shared/types').WorkspaceOperation): Promise<import('../shared/types').WorkspaceSnapshot> {
  if (typeof window === 'undefined' || !isTauriRuntime()) {
    return {
      path: operation.root, revision: operation.revision,
      git: { isRepository: false, currentBranch: null, detachedHead: null, branches: [], remoteBranches: [], isDirty: false },
      tree: { name: 'Workspace', path: '.', kind: 'directory', children: [] },
    }
  }
  const { invoke } = await import('@tauri-apps/api/core')
  return invoke('get_workspace_snapshot', { operation })
}

export async function getWorkspaceGitDiff(workspacePath: string): Promise<import('../shared/types').FileChange[]> {
  if (typeof window === 'undefined' || !isTauriRuntime()) {
    try {
      const res = await fetch(`/api/git/diff?workspace=${encodeURIComponent(workspacePath)}`)
      if (res.ok) {
        return (await res.json()) || []
      }
    } catch {
      // fallback
    }
    return []
  }
  const { invoke } = await import('@tauri-apps/api/core')
  return invoke<import('../shared/types').FileChange[]>('get_workspace_git_diff', { workspacePath })
}

export async function getGitBranchInfo(workspacePath: string): Promise<GitBranchInfo> {
  if (typeof window === 'undefined' || !isTauriRuntime()) {
    return { isRepository: false, currentBranch: null, detachedHead: null, branches: [], remoteBranches: [], isDirty: false }
  }
  const { invoke } = await import('@tauri-apps/api/core')
  return invoke<GitBranchInfo>('get_git_branch_info', { workspacePath })
}

export async function switchGitBranch(
  workspacePath: string,
  branch: string,
  confirmedDirtyWorkspace = false,
): Promise<GitBranchChangeOutcome> {
  if (typeof window === 'undefined' || !isTauriRuntime()) {
    throw new Error('Branch switching is only available in the desktop app.')
  }
  const { invoke } = await import('@tauri-apps/api/core')
  return invoke<GitBranchChangeOutcome>('switch_git_branch', { workspacePath, branch, confirmedDirtyWorkspace })
}

export async function createGitBranch(
  workspacePath: string,
  branch: string,
  confirmedDirtyWorkspace = false,
): Promise<GitBranchChangeOutcome> {
  if (typeof window === 'undefined' || !isTauriRuntime()) {
    throw new Error('Branch creation is only available in the desktop app.')
  }
  const { invoke } = await import('@tauri-apps/api/core')
  return invoke<GitBranchChangeOutcome>('create_git_branch', { workspacePath, branch, confirmedDirtyWorkspace })
}

export async function checkoutRemoteGitBranch(
  workspacePath: string,
  remoteBranch: string,
  confirmedDirtyWorkspace = false,
): Promise<GitBranchChangeOutcome> {
  if (typeof window === 'undefined' || !isTauriRuntime()) {
    throw new Error('Remote branch checkout is only available in the desktop app.')
  }
  const { invoke } = await import('@tauri-apps/api/core')
  return invoke<GitBranchChangeOutcome>('checkout_remote_git_branch', { workspacePath, remoteBranch, confirmedDirtyWorkspace })
}

export async function getGitGraph(workspacePath: string): Promise<string[]> {
  if (typeof window === 'undefined' || !isTauriRuntime()) return []
  const { invoke } = await import('@tauri-apps/api/core')
  return invoke<string[]>('get_git_graph', { workspacePath })
}

export async function createWorkspaceFile(operation: import('../shared/types').WorkspaceOperation): Promise<import('../shared/types').WorkspaceSnapshot> {
  if (typeof window === 'undefined' || !isTauriRuntime()) throw new Error('Workspace files are only available in the desktop app.')
  const { invoke } = await import('@tauri-apps/api/core')
  return invoke('create_workspace_file', { operation })
}

export async function createWorkspaceFolder(operation: import('../shared/types').WorkspaceOperation): Promise<import('../shared/types').WorkspaceSnapshot> {
  if (typeof window === 'undefined' || !isTauriRuntime()) throw new Error('Workspace folders are only available in the desktop app.')
  const { invoke } = await import('@tauri-apps/api/core')
  return invoke('create_workspace_folder', { operation })
}

export async function deleteWorkspaceItem(operation: import('../shared/types').WorkspaceOperation): Promise<import('../shared/types').WorkspaceSnapshot> {
  if (typeof window === 'undefined' || !isTauriRuntime()) throw new Error('Workspace files are only available in the desktop app.')
  const { invoke } = await import('@tauri-apps/api/core')
  return invoke('delete_workspace_item', { operation })
}

export async function moveWorkspaceItem(operation: import('../shared/types').WorkspaceOperation, destination: string): Promise<import('../shared/types').WorkspaceSnapshot> {
  if (!isTauriRuntime()) throw new Error('Workspace file management is only available in the desktop app.')
  const { invoke } = await import('@tauri-apps/api/core')
  return invoke('move_workspace_item', { operation, destination })
}

export async function listWorkspaceHistory(root: string): Promise<import('../shared/types').WorkspaceHistoryEntry[]> {
  if (!isTauriRuntime()) {
    const response = await authFetch(`${getApiBase()}/workspace-history?root=${encodeURIComponent(root)}`)
    const data = await response.json()
    if (!response.ok) throw new Error(data.message || 'Failed to read workspace history.')
    return data
  }
  const { invoke } = await import('@tauri-apps/api/core')
  return invoke('list_workspace_history', { root })
}

export async function undoWorkspaceAction(root: string, revision: number, expectedId?: string): Promise<import('../shared/types').WorkspaceSnapshot> {
  if (!isTauriRuntime()) {
    const response = await authFetch(`${getApiBase()}/workspace-history/undo`, {
      method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ root, revision, expectedId }),
    })
    const data = await response.json()
    if (!response.ok) throw new Error(data.message || 'Failed to undo workspace action.')
    return data
  }
  const { invoke } = await import('@tauri-apps/api/core')
  return invoke('undo_workspace_action', { root, revision, expectedId })
}

export async function selectWorkspaceDirectory(): Promise<string | null> {
  if (typeof window === 'undefined' || !isTauriRuntime()) {
    return null
  }
  const { invoke } = await import('@tauri-apps/api/core')
  const selected = await invoke<string | null>('select_workspace_directory')
  return selected
}

/** Folder picker for the Linked Folders "Browse…" button. The browser can't
 * hand back a real filesystem path, but `mint web` runs on this same machine,
 * so ask the server to open its own native dialog (that route is gated to
 * loopback callers server-side). Returns null on cancel or if no picker /
 * display is available. */
export async function selectLinkedFolderPath(): Promise<string | null> {
  if (typeof window !== 'undefined' && isTauriRuntime()) {
    const { invoke } = await import('@tauri-apps/api/core')
    const selected = await invoke<string | null>('select_workspace_directory')
    return selected?.trim() || null
  }
  try {
    const res = await authFetch(`${getLocalApiBase()}/select-folder`, { method: 'POST' })
    if (!res.ok) return null
    const data = await res.json().catch(() => null)
    const path = data && typeof data.path === 'string' ? data.path.trim() : ''
    return path || null
  } catch {
    return null
  }
}

export async function readClipboardImage(): Promise<string | null> {
  if (typeof window === 'undefined' || !isTauriRuntime()) {

    return null
  }
  const { invoke } = await import('@tauri-apps/api/core')
  try {
    return await invoke<string>('read_clipboard_image')
  } catch (err) {
    console.warn('Failed to read clipboard image via Tauri command:', err)
    return null
  }
}

// ─── Veo Studio — Video Generation (stub; real Tauri command in follow-up) ───

export interface VideoGenRequest {
  prompt: string
  negativePrompt?: string
  aspectRatio: '16:9' | '9:16' | '1:1'
  duration: 5 | 8
  model?: string
  provider: string
}

export interface VideoGenEntry {
  id: string
  url: string
  path: string
  message?: string
  createdAt?: string
}

export interface VideoGenResponse {
  videos: VideoGenEntry[]
  provider: string
  model: string
  description?: string
}

export interface VideoGenProviders {
  active: string
  available: string[]
}

/**
 * Generate a video using the configured provider.
 * NOTE: This is a frontend stub — the real Tauri backend command will be
 * added in a follow-up PR once the Veo REST API integration is ready.
 */
export async function generateVideo(request: VideoGenRequest): Promise<VideoGenResponse> {
  const apiBase = getLocalApiBase()
  const response = await authFetch(`${apiBase}/video-generate`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(request)
  })
  if (!response.ok) {
    const errorData = await response.json().catch(() => ({}))
    throw new Error(errorData.error || `HTTP ${response.status} from API`)
  }
  return response.json()
}

export async function getVideoGenProviders(): Promise<VideoGenProviders> {
  if (typeof window === 'undefined' || !isTauriRuntime()) {
    const API_BASE = getApiBase()
    try {
      const res = await authFetch(`${API_BASE}/video-gen/providers`)
      if (res.ok) return await res.json()
    } catch (_) { /* ignore */ }
  }
  return { active: 'veo', available: ['veo'] }
}

// ─── AI Video Editor — Edit API ────────────────────────────────────────────

export interface VideoInfo {
  path: string
  duration: number
  fps: number
  width: number
  height: number
  hasAudio: boolean
  audioStreams: number
  sizeBytes: number
  format: string
}

export interface VideoEditResult {
  outputPath: string
  duration?: number
  sizeBytes?: number
}

export interface VideoTrimRequest {
  input: string
  output: string
  start: number
  end: number
}

export interface VideoResizeRequest {
  input: string
  output: string
  width: number
  height: number
}

export interface VideoMergeRequest {
  inputs: string[]
  output: string
}

export interface VideoExtractAudioRequest {
  input: string
  output: string
}

export interface VideoRemoveSilenceRequest {
  input: string
  output: string
  thresholdDb?: number
  minSilenceSecs?: number
}

export interface VideoExportRequest {
  input: string
  output: string
  resolution?: string
  fps?: number
  codec?: string
  crf?: number
}

export interface TimelineClip {
  source: string
  trimStart?: number
  trimEnd?: number
  order?: number
  scale?: { width: number; height: number }
}

export interface TimelineSubtitle {
  start: number
  end: number
  text: string
}

export interface TimelineAudio {
  music?: string
  duck?: boolean
  musicVolume?: number
  duckVolume?: number
}

export interface TimelineOutput {
  path: string
  resolution?: string
  fps?: number
  codec?: string
  crf?: number
}

export interface VideoTimeline {
  clips: TimelineClip[]
  subtitles?: TimelineSubtitle[]
  audio?: TimelineAudio
  output: TimelineOutput
}

export interface RenderTimelineResult {
  outputPath: string
  clipsRendered: number
  duration?: number
  sizeBytes?: number
}

async function videoEditPost<T>(route: string, body: unknown): Promise<T> {
  const apiBase = getLocalApiBase()
  const res = await authFetch(`${apiBase}${route}`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(body),
  })
  if (!res.ok) {
    const data = await res.json().catch(() => ({}))
    throw new Error((data as any).error || `HTTP ${res.status}`)
  }
  return res.json()
}

export async function videoLoad(path: string): Promise<VideoInfo> {
  return videoEditPost<VideoInfo>('/video/load', { path })
}

export async function videoTrim(req: VideoTrimRequest): Promise<VideoEditResult> {
  return videoEditPost<VideoEditResult>('/video/trim', req)
}

export async function videoResize(req: VideoResizeRequest): Promise<VideoEditResult> {
  return videoEditPost<VideoEditResult>('/video/resize', req)
}

export async function videoMerge(req: VideoMergeRequest): Promise<VideoEditResult> {
  return videoEditPost<VideoEditResult>('/video/merge', req)
}

export async function videoExtractAudio(req: VideoExtractAudioRequest): Promise<VideoEditResult> {
  return videoEditPost<VideoEditResult>('/video/extract-audio', req)
}

export async function videoRemoveSilence(req: VideoRemoveSilenceRequest): Promise<VideoEditResult> {
  return videoEditPost<VideoEditResult>('/video/remove-silence', req)
}

export async function videoExport(req: VideoExportRequest): Promise<VideoEditResult> {
  return videoEditPost<VideoEditResult>('/video/export', req)
}

export async function videoRenderTimeline(timeline: VideoTimeline): Promise<RenderTimelineResult> {
  return videoEditPost<RenderTimelineResult>('/video/render-timeline', { timeline })
}

// ─── Speech & Subtitle API ──────────────────────────────────────────────────

export interface TranscriptSegment {
  id: number
  start: number
  end: number
  text: string
  speaker?: string
}

export interface TranscriptionResult {
  text: string
  language: string
  duration: number
  segments: TranscriptSegment[]
}

export interface TranscribeRequest {
  input: string
  language?: string
  prompt?: string
}

export interface DetectSilenceRequest {
  input: string
  thresholdDb?: number
  minDurationSecs?: number
}

export interface SilenceRange {
  start: number
  end: number
  duration: number
}

export interface SubtitleStyle {
  fontName?: string
  fontSize?: number
  primaryColor?: string
  outlineColor?: string
  outline?: number
  alignment?: number
  marginV?: number
}

export interface BurnSubtitleRequest {
  inputVideo: string
  srtInput: string
  outputVideo: string
  style?: SubtitleStyle
  preset?: string
}

export interface TranslateSubtitleRequest {
  srtContent: string
  targetLanguage: string
}

export async function speechTranscribe(req: TranscribeRequest): Promise<TranscriptionResult> {
  return videoEditPost<TranscriptionResult>('/speech/transcribe', req)
}

export async function speechDetectSilence(req: DetectSilenceRequest): Promise<SilenceRange[]> {
  return videoEditPost<SilenceRange[]>('/speech/detect-silence', req)
}

export async function subtitleGenerate(segments: TranscriptSegment[]): Promise<{ srt: string }> {
  return videoEditPost<{ srt: string }>('/subtitle/generate', { segments })
}

export async function subtitleTranslate(req: TranslateSubtitleRequest): Promise<{ srt: string }> {
  return videoEditPost<{ srt: string }>('/subtitle/translate', req)
}

export async function subtitleBurn(req: BurnSubtitleRequest): Promise<VideoEditResult> {
  return videoEditPost<VideoEditResult>('/subtitle/burn', req)
}

// ─── Auto Shorts API ────────────────────────────────────────────────────────

export interface MakeShortsRequest {
  input: string
  outputDir?: string
  maxClips?: number
  targetDuration?: number
  burnSubtitles?: boolean
  width?: number
  height?: number
}

export interface ShortClipInfo {
  id: number
  path: string
  start: number
  end: number
  duration: number
  title: string
}

export interface MakeShortsResult {
  clips: ShortClipInfo[]
}

export async function videoMakeShorts(req: MakeShortsRequest): Promise<MakeShortsResult> {
  return videoEditPost<MakeShortsResult>('/video/make-shorts', req)
}

export interface VideoAiEditRequest {
  input: string
  output?: string
  instruction: string
}

export interface AiEditStepResult {
  step: number
  operation: string
  description: string
  outputPath: string
}

export interface AiEditVideoResult {
  outputPath: string
  stepsPerformed: AiEditStepResult[]
  summary: string
}

export async function videoAiEdit(req: VideoAiEditRequest): Promise<AiEditVideoResult> {
  return videoEditPost<AiEditVideoResult>('/video/ai-edit', req)
}

export async function listGitCheckpoints(chatId: string): Promise<GitCheckpoint[]> {
  if (typeof window === 'undefined' || !isTauriRuntime()) {
    const API_BASE = getApiBase()
    try {
      const res = await authFetch(`${API_BASE}/checkpoints?chatId=${encodeURIComponent(chatId)}`)
      if (!res.ok) return []
      return await res.json()
    } catch (e) {
      console.error('Failed to list git checkpoints:', e)
      return []
    }
  }
  const { invoke } = await import('@tauri-apps/api/core')
  return invoke('list_git_checkpoints', { chatId })
}

export async function rollbackGitCheckpoint(
  chatId: string,
  step: number,
  workspacePath?: string,
): Promise<{ status: string; message: string }> {
  if (typeof window === 'undefined' || !isTauriRuntime()) {
    const API_BASE = getApiBase()
    try {
      const res = await authFetch(`${API_BASE}/checkpoints/rollback`, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ chatId, step, workspacePath }),
      })
      return await res.json()
    } catch (e: any) {
      console.error('Failed to rollback git checkpoint:', e)
      return { status: 'error', message: e?.message || String(e) }
    }
  }
  const { invoke } = await import('@tauri-apps/api/core')
  try {
    const message = await invoke<string>('rollback_git_checkpoint', {
      chatId,
      step,
      workspacePath,
    })
    return { status: 'ok', message }
  } catch (e: any) {
    return { status: 'error', message: e?.message || String(e) }
  }
}

export async function undoGitCheckpoint(
  workspacePath?: string,
): Promise<{ status: string; message: string }> {
  if (typeof window === 'undefined' || !isTauriRuntime()) {
    const API_BASE = getApiBase()
    try {
      const res = await authFetch(`${API_BASE}/checkpoints/undo`, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ workspacePath }),
      })
      return await res.json()
    } catch (e: any) {
      console.error('Failed to undo git checkpoint:', e)
      return { status: 'error', message: e?.message || String(e) }
    }
  }
  const { invoke } = await import('@tauri-apps/api/core')
  try {
    const message = await invoke<string>('undo_git_checkpoint', {
      workspacePath,
    })
    return { status: 'ok', message }
  } catch (e: any) {
    return { status: 'error', message: e?.message || String(e) }
  }
}

export const readWorkspaceMedia = createWorkspaceMediaReader({ isNative: isTauriRuntime, apiBase: getLocalApiBase, fetch: authFetch, convertFileSrc })

export const readWorkspaceImage = createWorkspaceImageReader({ isNative: isTauriRuntime, apiBase: getLocalApiBase, fetch: authFetch })

export const readWorkspaceFile = async (path: string, workspacePath?: string): Promise<string> => {
  if (!isTauriRuntime()) {
    try {
      let url = `${getLocalApiBase()}/file/read?path=${encodeURIComponent(path)}`
      if (workspacePath) {
        url += `&workspace=${encodeURIComponent(workspacePath)}`
      }
      const res = await fetch(url)
      if (!res.ok) {
        const errorData = await res.json().catch(() => null)
        throw new Error(errorData?.error || `Failed to read file: ${res.statusText}`)
      }
      const data = await res.json()
      return data.content || ''
    } catch (e: any) {
      console.error('Failed to read workspace file:', e)
      throw e
    }
  }
  const { invoke } = await import('@tauri-apps/api/core')
  return invoke('read_workspace_file', { path, workspacePath })
}

export async function modsOperation(operation: import('../shared/mods').ModOperation): Promise<import('../shared/mods').ModResponse> {
  if (isTauriRuntime()) {
    const { invoke } = await import('@tauri-apps/api/core')
    return invoke('mods_operation', { operation })
  }
  const res = await authFetch(`${getApiBase()}/mods`, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(operation) })
  const value = await res.json()
  if (!res.ok) throw new Error(value.error || 'Mod operation failed')
  return value
}

export const { listLibrary, getLibraryItem, setLibraryTrashed, removeLibraryItem, readLibraryFile } = createLibraryTransport({ isNative: isTauriRuntime, apiBase: getApiBase, fetch: authFetch })

export const {
  coopListAgents,
  coopSaveAgent,
  coopDeleteAgent,
  coopImportSubagent,
  coopListRooms,
  coopSaveRoom,
  coopDeleteRoom,
  coopOpenDm,
  coopListSessions,
  coopCreateSession,
  coopRenameSession,
  coopDeleteSession,
  coopListMessages,
  coopStreamMessage,
  coopCancelRun,
} = createCoopTransport({ isNative: isTauriRuntime, apiBase: getApiBase, fetch: authFetch })

export const {
  subagentsListLive,
  subagentsGetLive,
  subagentsStopLive,
  subagentsMessageLive,
  subscribeLiveSubagents,
} = createSubagentLiveTransport({ isNative: isTauriRuntime, apiBase: getApiBase, fetch: authFetch })

export const { getConversationSources, saveSourceAttachments } = createSourcesTransport({ isNative: isTauriRuntime, apiBase: getApiBase, fetch: authFetch })

// Enforce compile-time check against the shared platform interface
const _apiCheck: MintPlatformApi = {
  listLibrary, getLibraryItem, setLibraryTrashed, removeLibraryItem, readLibraryFile,
  coopListAgents, coopSaveAgent, coopDeleteAgent, coopImportSubagent, coopListRooms, coopSaveRoom, coopDeleteRoom, coopOpenDm, coopListSessions, coopCreateSession, coopRenameSession, coopDeleteSession, coopListMessages, coopStreamMessage, coopCancelRun,
  subagentsListLive, subagentsGetLive, subagentsStopLive, subagentsMessageLive, subscribeLiveSubagents,
  getConversationSources, saveSourceAttachments,
  modsOperation,
  readMcpArtifact,
  listBackgroundJobs, getBackgroundJob, stopBackgroundJob, deleteBackgroundJob,
  listWorktreeTasks, startWorktreeTask, getWorktreeTaskDiff, mergeWorktreeTask, discardWorktreeTask, cancelWorktreeTask,
  suggestCommitMessage, gitCommitWorkspace, gitPushWorkspace,
  runSlashCommand,
  authRegister,
  authLogin,
  authLogout,
  authGetCurrentUser,
  authUpdateProfile,
  authUploadAvatar,
  getRuntimeStatus,
  discoverEnvironment,
  testBridgeConnection,
  getProviderAuthStatus,
  getProviderUsage,
  getUsageAnalytics,
  startProviderOAuth,
  beginProviderOAuth,
  pollProviderOAuth,
  completeProviderOAuthManual,
  refreshProviderOAuth,
  disconnectProviderOAuth,
  testProviderConnection,
  detectSystemTools,
  sendChatMessage,
  streamChatMessage,
  getTtsUrls, speechRequest,
  cancelChatMessage,
  getRecentInteractions,
  getConversationSnapshot,
  getConversationChanges,
  saveSystemInteraction,
  saveInteractionAgentActivity,
  listChatSessions, pendingCompanionChat,
  updateChatSessionWorkspace,
  deleteChatSession,
  renameChatSession,
  getProfileValue,
  setProfileValue,
  wikiOverview,
  wikiReadPage,
  wikiWritePage,
  wikiDeletePage,
  wikiSaveProfile,
  wikiIngest,
  wikiLint,
  wikiPromoteInbox,
  wikiOpenFolder,
  listLearnedSkills,
  addLearnedSkill,
  deleteLearnedSkill,
  listSubagents,
  saveSubagent,
  deleteSubagent,
  clearChatHistory,
  truncateInteractionsFrom,
  listSavedPictures,
  deleteSavedPicture,
  generateImages,
  getImageGenProviders,
  setDefaultImageProvider,
  getWorkspaceSnapshot,
  getWorkspaceGitDiff,
  getGitBranchInfo,
  switchGitBranch,
  createGitBranch,
  checkoutRemoteGitBranch,
  getGitGraph,
  createWorkspaceFile,
  createWorkspaceFolder,
  deleteWorkspaceItem,
  moveWorkspaceItem,
  listWorkspaceHistory,
  startHtmlPreview,
  undoWorkspaceAction,
  selectWorkspaceDirectory,
  selectLinkedFolderPath,
  submitToolApproval,
  proposeCodeEdits,
  applyCodeEdits,
  listen,
  readClipboardImage,
  listGitCheckpoints,
  rollbackGitCheckpoint,
  undoGitCheckpoint,
  readWorkspaceFile, readWorkspaceImage, readWorkspaceMedia,
  openExternal,
  testMcpConnection,
}


async function backgroundRequest<T>(path: string, method = 'GET'): Promise<T> {
  const response = await authFetch(`${getLocalApiBase()}/background-jobs${path}`, { method })
  const value = await response.json()
  if (!response.ok) throw new Error(`${response.status}: ${value.message || 'Background terminal request failed'}`)
  return value as T
}
export async function listBackgroundJobs(workspace?: string): Promise<import('../shared/types').BackgroundJob[]> {
  const value = await backgroundRequest<{jobs: import('../shared/types').BackgroundJob[]}>(workspace ? `?workspace=${encodeURIComponent(workspace)}` : '')
  return value.jobs
}
export function getBackgroundJob(id: string) { return backgroundRequest<import('../shared/types').BackgroundJobOutput>(`/${encodeURIComponent(id)}`) }
export function stopBackgroundJob(id: string) { return backgroundRequest<import('../shared/types').BackgroundJob>(`/${encodeURIComponent(id)}/stop`, 'POST') }
export function deleteBackgroundJob(id: string) { return backgroundRequest<{deleted: boolean}>(`/${encodeURIComponent(id)}`, 'DELETE').then(() => undefined) }

async function worktreeTaskRequest<T>(path: string, method = 'GET', body?: unknown): Promise<T> {
  const response = await authFetch(`${getLocalApiBase()}/worktree-tasks${path}`, {
    method,
    headers: body !== undefined ? { 'Content-Type': 'application/json' } : undefined,
    body: body !== undefined ? JSON.stringify(body) : undefined,
  })
  const value = await response.json()
  if (!response.ok) throw new Error(`${response.status}: ${value.message || 'Worktree task request failed'}`)
  return value as T
}
export async function listWorktreeTasks(workspace?: string): Promise<import('../shared/types').WorktreeTask[]> {
  const value = await worktreeTaskRequest<{ tasks: import('../shared/types').WorktreeTask[] }>(workspace ? `?workspace=${encodeURIComponent(workspace)}` : '')
  return value.tasks
}
export async function startWorktreeTask(workspace: string, prompt: string, baseBranch?: string): Promise<import('../shared/types').WorktreeTask> {
  const value = await worktreeTaskRequest<{ task: import('../shared/types').WorktreeTask }>('', 'POST', { workspace, prompt, baseBranch })
  return value.task
}
export async function getWorktreeTaskDiff(id: string): Promise<import('../shared/types').WorkspaceFileChange[]> {
  const value = await worktreeTaskRequest<{ changes: import('../shared/types').WorkspaceFileChange[] }>(`/${encodeURIComponent(id)}/diff`)
  return value.changes
}
export async function mergeWorktreeTask(id: string): Promise<import('../shared/types').WorktreeMergeOutcome> {
  const value = await worktreeTaskRequest<{ outcome: import('../shared/types').WorktreeMergeOutcome }>(`/${encodeURIComponent(id)}/merge`, 'POST')
  return value.outcome
}
export async function discardWorktreeTask(id: string): Promise<void> {
  await worktreeTaskRequest<{ ok: boolean }>(`/${encodeURIComponent(id)}/discard`, 'POST')
}
export async function cancelWorktreeTask(id: string): Promise<boolean> {
  const value = await worktreeTaskRequest<{ cancelled: boolean }>(`/${encodeURIComponent(id)}/cancel`, 'POST')
  return value.cancelled
}

async function gitOpsRequest<T>(path: string, method = 'GET', body?: unknown): Promise<T> {
  const response = await authFetch(`${getLocalApiBase()}/git${path}`, {
    method,
    headers: body !== undefined ? { 'Content-Type': 'application/json' } : undefined,
    body: body !== undefined ? JSON.stringify(body) : undefined,
  })
  const value = await response.json()
  if (!response.ok) throw new Error(`${response.status}: ${value.message || 'Git operation failed'}`)
  return value as T
}
export function suggestCommitMessage(workspace: string) {
  return gitOpsRequest<{ message: string; branch: string }>(`/commit-message?workspace=${encodeURIComponent(workspace)}`)
}
export function gitCommitWorkspace(workspace: string, message: string, push = false) {
  return gitOpsRequest<{ commitHash: string; branch: string; pushed: boolean; message: string }>('/commit', 'POST', { workspace, message, push })
}
export function gitPushWorkspace(workspace: string) {
  return gitOpsRequest<{ commitHash: string; branch: string; pushed: boolean; message: string }>('/push', 'POST', { workspace })
}

export async function startHtmlPreview(root: string, relativePath: string, _mintBrowser = false): Promise<{url: string; jobId: string}> {
  const response = await authFetch(`${getLocalApiBase()}/html-preview`, { method: 'POST', headers: {'Content-Type':'application/json'}, body: JSON.stringify({root, relativePath}) })
  const value = await response.json()
  if (!response.ok) throw new Error(value.message || 'Could not start HTML preview')
  return value
}

/** Loads artifacts by ID; no server-provided filesystem path is accepted. */
export async function readMcpArtifact(id: string, chatId?: string): Promise<string> {
  if (isTauriRuntime()) {
    const { invoke } = await import('@tauri-apps/api/core')
    return invoke<string>('read_mcp_artifact', { id, chatId })
  }
  const response = await authFetch(`${getApiBase()}/mcp-artifacts/${encodeURIComponent(id)}${chatId ? `?chatId=${encodeURIComponent(chatId)}` : ''}`)
  if (!response.ok) throw new Error('Artifact unavailable')
  return URL.createObjectURL(await response.blob())
}
