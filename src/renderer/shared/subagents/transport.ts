import type {
  SubagentLiveEvent,
  SubagentSessionDetail,
  SubagentSessionSnapshot,
} from './types'

export interface SubagentLiveTransport {
  subagentsListLive(chatId: string): Promise<SubagentSessionSnapshot[]>
  subagentsGetLive(subagentId: string): Promise<SubagentSessionDetail | null>
  subagentsStopLive(subagentId: string): Promise<boolean>
  subagentsMessageLive(subagentId: string, message: string): Promise<SubagentSessionSnapshot>
  subscribeLiveSubagents(
    chatId: string,
    onEvent: (event: SubagentLiveEvent) => void,
  ): () => void
}

export interface SubagentTransportEnvironment {
  isNative(): boolean
  apiBase(): string
  fetch(input: RequestInfo | URL, init?: RequestInit): Promise<Response>
  listen?: <T>(event: string, handler: (event: { payload: T }) => void) => Promise<() => void>
}

async function readJsonOrThrow<T>(res: Response): Promise<T> {
  const data = await res.json().catch(() => null)
  if (!res.ok) {
    throw new Error(data?.error || `HTTP ${res.status}`)
  }
  return data as T
}

export function createSubagentLiveTransport(
  env: SubagentTransportEnvironment,
): SubagentLiveTransport {
  return {
    async subagentsListLive(chatId) {
      if (!chatId) return []
      if (env.isNative()) {
        const { invoke } = await import('@tauri-apps/api/core')
        return invoke<SubagentSessionSnapshot[]>('subagents_list_live', { chatId })
      }
      const data = await readJsonOrThrow<{ subagents: SubagentSessionSnapshot[] }>(
        await env.fetch(`${env.apiBase()}/subagents/live?chatId=${encodeURIComponent(chatId)}`),
      )
      return data.subagents ?? []
    },

    async subagentsGetLive(subagentId) {
      if (!subagentId) return null
      if (env.isNative()) {
        const { invoke } = await import('@tauri-apps/api/core')
        return invoke<SubagentSessionDetail | null>('subagents_get_live', { subagentId })
      }
      const res = await env.fetch(
        `${env.apiBase()}/subagents/live/${encodeURIComponent(subagentId)}`,
      )
      if (res.status === 404) return null
      const data = await readJsonOrThrow<{ subagent: SubagentSessionDetail }>(res)
      return data.subagent ?? null
    },

    async subagentsStopLive(subagentId) {
      if (!subagentId) return false
      if (env.isNative()) {
        const { invoke } = await import('@tauri-apps/api/core')
        return invoke<boolean>('subagents_stop_live', { subagentId })
      }
      const data = await readJsonOrThrow<{ stopped: boolean }>(
        await env.fetch(
          `${env.apiBase()}/subagents/live/${encodeURIComponent(subagentId)}/stop`,
          { method: 'POST' },
        ),
      )
      return Boolean(data.stopped)
    },

    async subagentsMessageLive(subagentId, message) {
      if (env.isNative()) {
        const { invoke } = await import('@tauri-apps/api/core')
        return invoke<SubagentSessionSnapshot>('subagents_message_live', {
          subagentId,
          message,
        })
      }
      const data = await readJsonOrThrow<{ subagent: SubagentSessionSnapshot }>(
        await env.fetch(
          `${env.apiBase()}/subagents/live/${encodeURIComponent(subagentId)}/message`,
          {
            method: 'POST',
            headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify({ message }),
          },
        ),
      )
      return data.subagent
    },

    subscribeLiveSubagents(chatId, onEvent) {
      let disposed = false
      if (env.isNative() && env.listen) {
        let unlisten: (() => void) | null = null
        void env
          .listen<SubagentLiveEvent>('subagent-live-event', (e) => {
            if (disposed || !e.payload) return
            if (chatId && e.payload.parentChatId !== chatId) return
            onEvent(e.payload)
          })
          .then((fn) => {
            if (disposed) {
              fn()
            } else {
              unlisten = fn
            }
          })
          .catch(() => {})
        return () => {
          disposed = true
          unlisten?.()
        }
      }

      const controller = new AbortController()
      const connect = async () => {
        while (!disposed) {
          try {
            const res = await env.fetch(
              `${env.apiBase()}/subagents/stream?chatId=${encodeURIComponent(chatId)}`,
              { signal: controller.signal },
            )
            if (!res.ok || !res.body) {
              await new Promise((r) => setTimeout(r, 2500))
              continue
            }
            const reader = res.body.getReader()
            const decoder = new TextDecoder()
            let buffer = ''
            try {
              while (!disposed) {
                const { value, done } = await reader.read()
                buffer += done ? decoder.decode() : decoder.decode(value, { stream: true })
                const lines = buffer.split('\n')
                buffer = lines.pop() ?? ''
                for (const raw of lines) {
                  const line = raw.trim()
                  if (!line) continue
                  try {
                    const parsed = JSON.parse(line) as SubagentLiveEvent
                    if (!chatId || parsed.parentChatId === chatId) {
                      onEvent(parsed)
                    }
                  } catch {
                    // ignore keepalive / malformed lines
                  }
                }
                if (done) break
              }
            } finally {
              reader.releaseLock()
            }
          } catch {
            if (disposed) break
          }
          if (!disposed) {
            await new Promise((r) => setTimeout(r, 2000))
          }
        }
      }
      void connect()
      return () => {
        disposed = true
        controller.abort()
      }
    },
  }
}
