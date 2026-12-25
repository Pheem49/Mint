import type {
  CoopAgent,
  CoopAgentDraft,
  CoopMessage,
  CoopRoom,
  CoopRoomDraft,
  CoopSession,
  CoopStreamEvent,
  CoopTurnRequest,
} from './types'

export interface CoopTransportEnvironment {
  isNative: () => boolean
  apiBase: () => string
  fetch: (input: RequestInfo | URL, init?: RequestInit) => Promise<Response>
}

export interface CoopTransport {
  coopListAgents: () => Promise<CoopAgent[]>
  coopSaveAgent: (draft: CoopAgentDraft) => Promise<CoopAgent>
  coopDeleteAgent: (agentId: string) => Promise<boolean>
  coopImportSubagent: (name: string, workspacePath?: string | null) => Promise<CoopAgent>
  coopListRooms: () => Promise<CoopRoom[]>
  coopSaveRoom: (draft: CoopRoomDraft) => Promise<CoopRoom>
  coopDeleteRoom: (roomId: string) => Promise<boolean>
  coopOpenDm: (agentId: string, workspacePath?: string | null) => Promise<CoopRoom>
  coopListSessions: (roomId: string) => Promise<CoopSession[]>
  coopCreateSession: (roomId: string, title?: string | null) => Promise<CoopSession>
  coopRenameSession: (sessionId: string, title: string) => Promise<CoopSession>
  coopDeleteSession: (sessionId: string) => Promise<boolean>
  coopListMessages: (roomId: string, limit?: number, sessionId?: string | null) => Promise<CoopMessage[]>
  coopStreamMessage: (
    request: CoopTurnRequest,
    onEvent: (event: CoopStreamEvent) => void,
  ) => Promise<void>
  coopCancelRun: (roomId: string) => Promise<boolean>
}

async function readJsonOrThrow<T>(res: Response): Promise<T> {
  const data = await res.json().catch(() => null)
  if (!res.ok) {
    throw new Error(data?.error || `HTTP ${res.status}`)
  }
  return data as T
}

async function readNdjsonStream(
  res: Response,
  onEvent: (event: CoopStreamEvent) => void,
): Promise<void> {
  if (!res.ok || !res.body) {
    const errBody = await res.json().catch(() => null)
    throw new Error(errBody?.error || `Co-op stream failed (HTTP ${res.status})`)
  }
  const reader = res.body.getReader()
  const decoder = new TextDecoder()
  let buffer = ''

  const consumeLine = (rawLine: string) => {
    const line = rawLine.trim()
    if (!line) return
    let parsed: CoopStreamEvent
    try {
      parsed = JSON.parse(line) as CoopStreamEvent
    } catch {
      return
    }
    onEvent(parsed)
  }

  try {
    while (true) {
      const { value, done } = await reader.read()
      buffer += done ? decoder.decode() : decoder.decode(value, { stream: true })
      const lines = buffer.split('\n')
      buffer = lines.pop() ?? ''
      for (const line of lines) consumeLine(line)
      if (done) {
        consumeLine(buffer)
        break
      }
    }
  } catch (error) {
    await reader.cancel(error).catch(() => {})
    throw error
  } finally {
    reader.releaseLock()
  }
}

export function createCoopTransport(env: CoopTransportEnvironment): CoopTransport {
  return {
    async coopListAgents() {
      if (env.isNative()) {
        const { invoke } = await import('@tauri-apps/api/core')
        return invoke<CoopAgent[]>('coop_list_agents')
      }
      const data = await readJsonOrThrow<{ agents: CoopAgent[] }>(
        await env.fetch(`${env.apiBase()}/coop/agents`),
      )
      return data.agents ?? []
    },

    async coopSaveAgent(draft) {
      if (env.isNative()) {
        const { invoke } = await import('@tauri-apps/api/core')
        return invoke<CoopAgent>('coop_save_agent', { draft })
      }
      const data = await readJsonOrThrow<{ agent: CoopAgent }>(
        await env.fetch(`${env.apiBase()}/coop/agents`, {
          method: 'POST',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify(draft),
        }),
      )
      return data.agent
    },

    async coopDeleteAgent(agentId) {
      if (env.isNative()) {
        const { invoke } = await import('@tauri-apps/api/core')
        return invoke<boolean>('coop_delete_agent', { agentId })
      }
      const data = await readJsonOrThrow<{ deleted: boolean }>(
        await env.fetch(`${env.apiBase()}/coop/agents/${encodeURIComponent(agentId)}`, {
          method: 'DELETE',
        }),
      )
      return Boolean(data.deleted)
    },

    async coopImportSubagent(name, workspacePath) {
      if (env.isNative()) {
        const { invoke } = await import('@tauri-apps/api/core')
        return invoke<CoopAgent>('coop_import_subagent', {
          name,
          workspacePath: workspacePath ?? null,
        })
      }
      const data = await readJsonOrThrow<{ agent: CoopAgent }>(
        await env.fetch(`${env.apiBase()}/coop/agents/import-subagent`, {
          method: 'POST',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify({ name, workspacePath: workspacePath ?? null }),
        }),
      )
      return data.agent
    },

    async coopListRooms() {
      if (env.isNative()) {
        const { invoke } = await import('@tauri-apps/api/core')
        return invoke<CoopRoom[]>('coop_list_rooms')
      }
      const data = await readJsonOrThrow<{ rooms: CoopRoom[] }>(
        await env.fetch(`${env.apiBase()}/coop/rooms`),
      )
      return data.rooms ?? []
    },

    async coopSaveRoom(draft) {
      if (env.isNative()) {
        const { invoke } = await import('@tauri-apps/api/core')
        return invoke<CoopRoom>('coop_save_room', { draft })
      }
      const data = await readJsonOrThrow<{ room: CoopRoom }>(
        await env.fetch(`${env.apiBase()}/coop/rooms`, {
          method: 'POST',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify(draft),
        }),
      )
      return data.room
    },

    async coopDeleteRoom(roomId) {
      if (env.isNative()) {
        const { invoke } = await import('@tauri-apps/api/core')
        return invoke<boolean>('coop_delete_room', { roomId })
      }
      const data = await readJsonOrThrow<{ deleted: boolean }>(
        await env.fetch(`${env.apiBase()}/coop/rooms/${encodeURIComponent(roomId)}`, {
          method: 'DELETE',
        }),
      )
      return Boolean(data.deleted)
    },

    async coopOpenDm(agentId, workspacePath) {
      if (env.isNative()) {
        const { invoke } = await import('@tauri-apps/api/core')
        return invoke<CoopRoom>('coop_open_dm', {
          agentId,
          workspacePath: workspacePath ?? null,
        })
      }
      const data = await readJsonOrThrow<{ room: CoopRoom }>(
        await env.fetch(`${env.apiBase()}/coop/dm`, {
          method: 'POST',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify({ agentId, workspacePath: workspacePath ?? null }),
        }),
      )
      return data.room
    },

    async coopListSessions(roomId) {
      if (env.isNative()) {
        const { invoke } = await import('@tauri-apps/api/core')
        return invoke<CoopSession[]>('coop_list_sessions', { roomId })
      }
      const data = await readJsonOrThrow<{ sessions: CoopSession[] }>(
        await env.fetch(`${env.apiBase()}/coop/rooms/${encodeURIComponent(roomId)}/sessions`),
      )
      return data.sessions ?? []
    },

    async coopCreateSession(roomId, title) {
      if (env.isNative()) {
        const { invoke } = await import('@tauri-apps/api/core')
        return invoke<CoopSession>('coop_create_session', {
          roomId,
          title: title ?? null,
        })
      }
      const data = await readJsonOrThrow<{ session: CoopSession }>(
        await env.fetch(`${env.apiBase()}/coop/rooms/${encodeURIComponent(roomId)}/sessions`, {
          method: 'POST',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify({ title: title ?? null }),
        }),
      )
      return data.session
    },

    async coopRenameSession(sessionId, title) {
      if (env.isNative()) {
        const { invoke } = await import('@tauri-apps/api/core')
        return invoke<CoopSession>('coop_rename_session', { sessionId, title })
      }
      const data = await readJsonOrThrow<{ session: CoopSession }>(
        await env.fetch(`${env.apiBase()}/coop/sessions/${encodeURIComponent(sessionId)}`, {
          method: 'PUT',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify({ title }),
        }),
      )
      return data.session
    },

    async coopDeleteSession(sessionId) {
      if (env.isNative()) {
        const { invoke } = await import('@tauri-apps/api/core')
        return invoke<boolean>('coop_delete_session', { sessionId })
      }
      const data = await readJsonOrThrow<{ deleted: boolean }>(
        await env.fetch(`${env.apiBase()}/coop/sessions/${encodeURIComponent(sessionId)}`, {
          method: 'DELETE',
        }),
      )
      return Boolean(data.deleted)
    },

    async coopListMessages(roomId, limit = 100, sessionId) {
      if (env.isNative()) {
        const { invoke } = await import('@tauri-apps/api/core')
        return invoke<CoopMessage[]>('coop_list_messages', {
          roomId,
          sessionId: sessionId ?? null,
          limit,
        })
      }
      const qs = new URLSearchParams({ limit: String(limit) })
      if (sessionId) qs.set('sessionId', sessionId)
      const data = await readJsonOrThrow<{ messages: CoopMessage[] }>(
        await env.fetch(
          `${env.apiBase()}/coop/rooms/${encodeURIComponent(roomId)}/messages?${qs.toString()}`,
        ),
      )
      return data.messages ?? []
    },

    async coopStreamMessage(request, onEvent) {
      if (env.isNative()) {
        const { invoke, Channel } = await import('@tauri-apps/api/core')
        const channel = new Channel<CoopStreamEvent>()
        channel.onmessage = (event) => onEvent(event)
        await invoke<string>('coop_stream_message', { request, onEvent: channel })
        return
      }
      const res = await env.fetch(
        `${env.apiBase()}/coop/rooms/${encodeURIComponent(request.roomId)}/stream`,
        {
          method: 'POST',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify({
            sessionId: request.sessionId ?? null,
            prompt: request.prompt,
            workspacePath: request.workspacePath ?? null,
            userName: request.userName ?? null,
            fastMode: request.fastMode ?? false,
          }),
        },
      )
      await readNdjsonStream(res, onEvent)
    },

    async coopCancelRun(roomId) {
      if (env.isNative()) {
        const { invoke } = await import('@tauri-apps/api/core')
        return invoke<boolean>('coop_cancel_run', { roomId })
      }
      const data = await readJsonOrThrow<{ cancelled: boolean }>(
        await env.fetch(
          `${env.apiBase()}/coop/rooms/${encodeURIComponent(roomId)}/cancel`,
          { method: 'POST' },
        ),
      )
      return Boolean(data.cancelled)
    },
  }
}
