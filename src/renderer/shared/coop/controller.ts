import type { AgentProgress } from '../types'
import type {
  CoopAgent,
  CoopAgentDraft,
  CoopDelegationTask,
  CoopMessage,
  CoopPendingApproval,
  CoopRoom,
  CoopRoomDraft,
  CoopSession,
  CoopStreamEvent,
} from './types'
import type { CoopTransport } from './transport'

export interface CoopState {
  agents: CoopAgent[]
  rooms: CoopRoom[]
  activeRoomId: string | null
  sessionsByRoom: Record<string, CoopSession[]>
  activeSessionIdByRoom: Record<string, string | null>
  messagesBySession: Record<string, CoopMessage[]>
  /** Kept in sync with the active session of each room for backwards compatibility. */
  messagesByRoom: Record<string, CoopMessage[]>
  progressByMessage: Record<number, AgentProgress[]>
  delegationsByRoom: Record<string, CoopDelegationTask[]>
  runningByRoom: Record<string, boolean>
  pendingApprovals: CoopPendingApproval[]
  loading: boolean
  error: string | null
}

function emptyState(): CoopState {
  return {
    agents: [],
    rooms: [],
    activeRoomId: null,
    sessionsByRoom: {},
    activeSessionIdByRoom: {},
    messagesBySession: {},
    messagesByRoom: {},
    progressByMessage: {},
    delegationsByRoom: {},
    runningByRoom: {},
    pendingApprovals: [],
    loading: false,
    error: null,
  }
}

function resolveEventSessionId(
  state: CoopState,
  roomId: string,
  explicitSessionId?: string | null,
): string | null {
  return explicitSessionId || state.activeSessionIdByRoom[roomId] || null
}

function upsertSessionMessage(
  state: CoopState,
  roomId: string,
  sessionId: string | null,
  updater: (prev: CoopMessage[]) => CoopMessage[],
): Pick<CoopState, 'messagesBySession' | 'messagesByRoom'> {
  if (!sessionId) {
    const nextRoomMsgs = updater(state.messagesByRoom[roomId] ?? [])
    return {
      messagesBySession: state.messagesBySession,
      messagesByRoom: { ...state.messagesByRoom, [roomId]: nextRoomMsgs },
    }
  }
  const nextMsgs = updater(state.messagesBySession[sessionId] ?? [])
  const isActiveSession = state.activeSessionIdByRoom[roomId] === sessionId
  return {
    messagesBySession: { ...state.messagesBySession, [sessionId]: nextMsgs },
    messagesByRoom: isActiveSession
      ? { ...state.messagesByRoom, [roomId]: nextMsgs }
      : state.messagesByRoom,
  }
}

export function applyCoopStreamEvent(state: CoopState, event: CoopStreamEvent): CoopState {
  switch (event.type) {
    case 'runStarted': {
      const sessionId = event.sessionId
      const prevSessions = state.sessionsByRoom[event.roomId] ?? []
      const existingSession = prevSessions.find((s) => s.id === sessionId)
      const nowIso = event.userMessage.createdAt || new Date().toISOString()
      const preview = event.userMessage.content.replace(/\s+/g, ' ').slice(0, 80)
      const updatedSession: CoopSession = existingSession
        ? {
            ...existingSession,
            title: event.sessionTitle || existingSession.title,
            messageCount: existingSession.messageCount + 1,
            lastMessagePreview: preview,
            updatedAt: nowIso,
          }
        : {
            id: sessionId,
            roomId: event.roomId,
            title: event.sessionTitle || 'New session',
            messageCount: 1,
            lastMessagePreview: preview,
            createdAt: nowIso,
            updatedAt: nowIso,
          }
      const nextSessions = [
        updatedSession,
        ...prevSessions.filter((s) => s.id !== sessionId),
      ]
      const nextActiveByRoom = {
        ...state.activeSessionIdByRoom,
        [event.roomId]: sessionId,
      }
      const nextStateForUpsert: CoopState = {
        ...state,
        activeSessionIdByRoom: nextActiveByRoom,
      }
      const msgMaps = upsertSessionMessage(nextStateForUpsert, event.roomId, sessionId, (existing) =>
        existing.some((m) => m.id === event.userMessage.id)
          ? existing
          : [...existing, event.userMessage],
      )
      return {
        ...state,
        error: null,
        sessionsByRoom: { ...state.sessionsByRoom, [event.roomId]: nextSessions },
        activeSessionIdByRoom: nextActiveByRoom,
        runningByRoom: { ...state.runningByRoom, [event.roomId]: true },
        delegationsByRoom: { ...state.delegationsByRoom, [event.roomId]: [] },
        ...msgMaps,
      }
    }

    case 'delegationPlanned': {
      return {
        ...state,
        delegationsByRoom: {
          ...state.delegationsByRoom,
          [event.roomId]: event.tasks,
        },
      }
    }

    case 'delegationUpdated': {
      const current = state.delegationsByRoom[event.roomId] ?? []
      const exists = current.some((t) => t.id === event.task.id)
      const nextTasks = exists
        ? current.map((t) => (t.id === event.task.id ? event.task : t))
        : [...current, event.task]
      return {
        ...state,
        delegationsByRoom: {
          ...state.delegationsByRoom,
          [event.roomId]: nextTasks,
        },
      }
    }

    case 'agentStarted': {
      const sessionId = resolveEventSessionId(state, event.roomId, event.message.sessionId)
      const msgMaps = upsertSessionMessage(state, event.roomId, sessionId, (existing) => {
        const exists = existing.some((m) => m.id === event.message.id)
        return exists
          ? existing.map((m) => (m.id === event.message.id ? event.message : m))
          : [...existing, event.message]
      })
      return {
        ...state,
        ...msgMaps,
        progressByMessage: { ...state.progressByMessage, [event.message.id]: [] },
      }
    }

    case 'agentChunk': {
      // Find whichever session owns event.messageId (falling back to active session).
      let targetSessionId = state.activeSessionIdByRoom[event.roomId] ?? null
      for (const [sid, list] of Object.entries(state.messagesBySession)) {
        if (list.some((m) => m.id === event.messageId)) {
          targetSessionId = sid
          break
        }
      }
      const msgMaps = upsertSessionMessage(state, event.roomId, targetSessionId, (existing) =>
        existing.map((m) =>
          m.id === event.messageId ? { ...m, content: `${m.content}${event.delta}` } : m,
        ),
      )
      return {
        ...state,
        ...msgMaps,
      }
    }

    case 'agentProgress': {
      const prev = state.progressByMessage[event.messageId] ?? []
      return {
        ...state,
        progressByMessage: {
          ...state.progressByMessage,
          [event.messageId]: [...prev, event.progress],
        },
      }
    }

    case 'approvalRequested': {
      const already = state.pendingApprovals.some((a) => a.token === event.token)
      if (already) return state
      return {
        ...state,
        pendingApprovals: [
          ...state.pendingApprovals,
          {
            runId: event.runId,
            roomId: event.roomId,
            agentId: event.agentId,
            agentName: event.agentName,
            token: event.token,
            approval: event.approval,
            remember: event.remember,
            askReason: event.askReason,
          },
        ],
      }
    }

    case 'agentFinished': {
      const sessionId = resolveEventSessionId(state, event.roomId, event.message.sessionId)
      const msgMaps = upsertSessionMessage(state, event.roomId, sessionId, (existing) => {
        const exists = existing.some((m) => m.id === event.message.id)
        return exists
          ? existing.map((m) => (m.id === event.message.id ? event.message : m))
          : [...existing, event.message]
      })
      const preview = event.message.content.replace(/\s+/g, ' ').slice(0, 96)
      const nextRooms = state.rooms.map((r) =>
        r.id === event.roomId
          ? {
              ...r,
              lastMessagePreview: preview,
              lastMessageAt: event.message.updatedAt,
            }
          : r,
      )
      const prevSessions = state.sessionsByRoom[event.roomId] ?? []
      const nextSessions = sessionId
        ? prevSessions.map((s) =>
            s.id === sessionId
              ? {
                  ...s,
                  messageCount: (msgMaps.messagesBySession[sessionId] ?? []).length,
                  lastMessagePreview: preview.slice(0, 80),
                  updatedAt: event.message.updatedAt,
                }
              : s,
          )
        : prevSessions
      return {
        ...state,
        rooms: nextRooms,
        sessionsByRoom: { ...state.sessionsByRoom, [event.roomId]: nextSessions },
        ...msgMaps,
      }
    }

    case 'runFinished': {
      return {
        ...state,
        runningByRoom: { ...state.runningByRoom, [event.roomId]: false },
        pendingApprovals: state.pendingApprovals.filter((a) => a.roomId !== event.roomId),
      }
    }

    case 'error': {
      return {
        ...state,
        error: event.message,
        runningByRoom: { ...state.runningByRoom, [event.roomId]: false },
      }
    }
  }
}

export function createCoopController(transport: CoopTransport) {
  let state: CoopState = emptyState()
  let initialized = false
  let initializePromise: Promise<void> | null = null
  const listeners = new Set<() => void>()

  const emit = () => {
    for (const listener of listeners) listener()
  }

  const setState = (updater: CoopState | ((prev: CoopState) => CoopState)) => {
    state = typeof updater === 'function' ? updater(state) : updater
    emit()
  }

  const loadRoomSessionAndMessages = async (roomId: string, preferredSessionId?: string | null) => {
    const sessions = await transport.coopListSessions(roomId)
    const currentChoice = preferredSessionId ?? state.activeSessionIdByRoom[roomId] ?? null
    const resolvedSessionId =
      currentChoice && sessions.some((s) => s.id === currentChoice)
        ? currentChoice
        : sessions[0]?.id ?? null

    setState((prev) => ({
      ...prev,
      sessionsByRoom: { ...prev.sessionsByRoom, [roomId]: sessions },
      activeSessionIdByRoom: { ...prev.activeSessionIdByRoom, [roomId]: resolvedSessionId },
    }))

    if (!resolvedSessionId) {
      setState((prev) => ({
        ...prev,
        messagesByRoom: { ...prev.messagesByRoom, [roomId]: [] },
        delegationsByRoom: { ...prev.delegationsByRoom, [roomId]: [] },
      }))
      return
    }

    const messages = await transport.coopListMessages(roomId, 120, resolvedSessionId)
    const lastDelegations =
      [...messages].reverse().find((m) => m.delegations && m.delegations.length > 0)?.delegations ?? []
    setState((prev) => {
      const existingById = new Map((prev.messagesBySession[resolvedSessionId] ?? []).map((m) => [m.id, m]))
      const merged = prev.runningByRoom[roomId]
        ? messages.map((m) => {
            const live = existingById.get(m.id)
            if (m.status === 'streaming' && live && live.content.length > m.content.length) {
              return { ...m, content: live.content }
            }
            return m
          })
        : messages
      const isActive = prev.activeSessionIdByRoom[roomId] === resolvedSessionId
      return {
        ...prev,
        messagesBySession: { ...prev.messagesBySession, [resolvedSessionId]: merged },
        messagesByRoom: isActive
          ? { ...prev.messagesByRoom, [roomId]: merged }
          : prev.messagesByRoom,
        delegationsByRoom:
          isActive && (prev.delegationsByRoom[roomId]?.length ?? 0) === 0
            ? { ...prev.delegationsByRoom, [roomId]: lastDelegations }
            : prev.delegationsByRoom,
      }
    })
  }

  return {
    getSnapshot: () => state,
    subscribe: (listener: () => void) => {
      listeners.add(listener)
      return () => {
        listeners.delete(listener)
      }
    },

    async initialize(force = false) {
      if (initialized && !force) return
      if (initializePromise) return initializePromise
      initializePromise = (async () => {
        setState((prev) => ({ ...prev, loading: true, error: null }))
        try {
          const [agents, rooms] = await Promise.all([
            transport.coopListAgents(),
            transport.coopListRooms(),
          ])
          const activeRoomId =
            state.activeRoomId && rooms.some((r) => r.id === state.activeRoomId)
              ? state.activeRoomId
              : rooms[0]?.id ?? null
          setState((prev) => ({ ...prev, agents, rooms, activeRoomId, loading: false }))
          if (activeRoomId) {
            await loadRoomSessionAndMessages(activeRoomId)
          }
          initialized = true
        } catch (err: any) {
          setState((prev) => ({
            ...prev,
            loading: false,
            error: err?.message || String(err),
          }))
        } finally {
          initializePromise = null
        }
      })()
      return initializePromise
    },

    async selectRoom(roomId: string) {
      setState((prev) => ({ ...prev, activeRoomId: roomId, error: null }))
      try {
        await loadRoomSessionAndMessages(roomId)
      } catch (err: any) {
        setState((prev) => ({ ...prev, error: err?.message || String(err) }))
      }
    },

    async selectSession(roomId: string, sessionId: string) {
      setState((prev) => ({
        ...prev,
        activeSessionIdByRoom: { ...prev.activeSessionIdByRoom, [roomId]: sessionId },
        messagesByRoom: {
          ...prev.messagesByRoom,
          [roomId]: prev.messagesBySession[sessionId] ?? [],
        },
        delegationsByRoom: { ...prev.delegationsByRoom, [roomId]: [] },
        error: null,
      }))
      try {
        await loadRoomSessionAndMessages(roomId, sessionId)
      } catch (err: any) {
        setState((prev) => ({ ...prev, error: err?.message || String(err) }))
      }
    },

    async createSession(roomId: string, title?: string | null) {
      try {
        const session = await transport.coopCreateSession(roomId, title)
        const sessions = await transport.coopListSessions(roomId)
        setState((prev) => ({
          ...prev,
          sessionsByRoom: { ...prev.sessionsByRoom, [roomId]: sessions },
          activeSessionIdByRoom: { ...prev.activeSessionIdByRoom, [roomId]: session.id },
          messagesBySession: { ...prev.messagesBySession, [session.id]: [] },
          messagesByRoom: { ...prev.messagesByRoom, [roomId]: [] },
          delegationsByRoom: { ...prev.delegationsByRoom, [roomId]: [] },
          error: null,
        }))
        return session
      } catch (err: any) {
        setState((prev) => ({ ...prev, error: err?.message || String(err) }))
        return null
      }
    },

    async renameSession(roomId: string, sessionId: string, title: string) {
      try {
        const updated = await transport.coopRenameSession(sessionId, title)
        const sessions = await transport.coopListSessions(roomId)
        setState((prev) => ({
          ...prev,
          sessionsByRoom: { ...prev.sessionsByRoom, [roomId]: sessions },
          error: null,
        }))
        return updated
      } catch (err: any) {
        setState((prev) => ({ ...prev, error: err?.message || String(err) }))
        return null
      }
    },

    async deleteSession(roomId: string, sessionId: string) {
      try {
        await transport.coopDeleteSession(sessionId)
        setState((prev) => {
          const nextBySess = { ...prev.messagesBySession }
          delete nextBySess[sessionId]
          const nextDelegations = { ...prev.delegationsByRoom }
          delete nextDelegations[roomId]
          return {
            ...prev,
            messagesBySession: nextBySess,
            delegationsByRoom: nextDelegations,
          }
        })
        await loadRoomSessionAndMessages(roomId, null)
      } catch (err: any) {
        setState((prev) => ({ ...prev, error: err?.message || String(err) }))
      }
    },

    async openDm(agentId: string, workspacePath?: string | null) {
      const dmRoom = await transport.coopOpenDm(agentId, workspacePath)
      const rooms = await transport.coopListRooms()
      setState((prev) => ({ ...prev, rooms, activeRoomId: dmRoom.id, error: null }))
      await loadRoomSessionAndMessages(dmRoom.id)
      return dmRoom
    },

    async saveAgent(draft: CoopAgentDraft) {
      const agent = await transport.coopSaveAgent(draft)
      const [agents, rooms] = await Promise.all([
        transport.coopListAgents(),
        transport.coopListRooms(),
      ])
      setState((prev) => ({ ...prev, agents, rooms, error: null }))
      return agent
    },

    async deleteAgent(agentId: string) {
      await transport.coopDeleteAgent(agentId)
      const [agents, rooms] = await Promise.all([
        transport.coopListAgents(),
        transport.coopListRooms(),
      ])
      const previousRoomId = state.activeRoomId
      const activeRoomId =
        previousRoomId && rooms.some((r) => r.id === previousRoomId)
          ? previousRoomId
          : rooms[0]?.id ?? null
      setState((prev) => ({ ...prev, agents, rooms, activeRoomId, error: null }))
      if (activeRoomId && activeRoomId !== previousRoomId) {
        await loadRoomSessionAndMessages(activeRoomId)
      }
    },

    async importSubagent(name: string, workspacePath?: string | null) {
      const agent = await transport.coopImportSubagent(name, workspacePath)
      const agents = await transport.coopListAgents()
      setState((prev) => ({ ...prev, agents, error: null }))
      return agent
    },

    async saveRoom(draft: CoopRoomDraft) {
      const room = await transport.coopSaveRoom(draft)
      const rooms = await transport.coopListRooms()
      setState((prev) => ({ ...prev, rooms, activeRoomId: room.id, error: null }))
      await loadRoomSessionAndMessages(room.id)
      return room
    },

    async deleteRoom(roomId: string) {
      await transport.coopDeleteRoom(roomId)
      const rooms = await transport.coopListRooms()
      const activeRoomId =
        state.activeRoomId === roomId ? rooms[0]?.id ?? null : state.activeRoomId
      setState((prev) => ({ ...prev, rooms, activeRoomId, error: null }))
      if (activeRoomId) {
        await loadRoomSessionAndMessages(activeRoomId)
      }
    },

    async sendMessage(prompt: string, options?: { workspacePath?: string | null; userName?: string | null; fastMode?: boolean }) {
      const roomId = state.activeRoomId
      if (!roomId || !prompt.trim()) return
      const sessionId = state.activeSessionIdByRoom[roomId] ?? null
      setState((prev) => ({
        ...prev,
        error: null,
        runningByRoom: { ...prev.runningByRoom, [roomId]: true },
      }))
      try {
        await transport.coopStreamMessage(
          {
            roomId,
            sessionId,
            prompt: prompt.trim(),
            workspacePath: options?.workspacePath ?? null,
            userName: options?.userName ?? null,
            fastMode: options?.fastMode ?? false,
          },
          (event) => {
            setState((prev) => applyCoopStreamEvent(prev, event))
          },
        )
      } catch (err: any) {
        setState((prev) => ({
          ...prev,
          error: err?.message || String(err),
          runningByRoom: { ...prev.runningByRoom, [roomId]: false },
        }))
      } finally {
        setState((prev) => ({
          ...prev,
          runningByRoom: { ...prev.runningByRoom, [roomId]: false },
        }))
      }
    },

    async cancelActiveRun() {
      const roomId = state.activeRoomId
      if (!roomId) return
      await transport.coopCancelRun(roomId)
    },

    dismissApproval(token: string) {
      setState((prev) => ({
        ...prev,
        pendingApprovals: prev.pendingApprovals.filter((a) => a.token !== token),
      }))
    },
  }
}

export type CoopController = ReturnType<typeof createCoopController>

let sharedCoopController: CoopController | null = null

export function getSharedCoopController(transport: CoopTransport): CoopController {
  if (!sharedCoopController) {
    sharedCoopController = createCoopController(transport)
  }
  return sharedCoopController
}

export function resetSharedCoopController() {
  sharedCoopController = null
}
