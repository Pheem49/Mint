import type { AgentProgress } from '../types'
import type {
  CoopAgent,
  CoopAgentDraft,
  CoopDelegationTask,
  CoopMessage,
  CoopPendingApproval,
  CoopRoom,
  CoopRoomDraft,
  CoopStreamEvent,
} from './types'
import type { CoopTransport } from './transport'

export interface CoopState {
  agents: CoopAgent[]
  rooms: CoopRoom[]
  activeRoomId: string | null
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
    messagesByRoom: {},
    progressByMessage: {},
    delegationsByRoom: {},
    runningByRoom: {},
    pendingApprovals: [],
    loading: false,
    error: null,
  }
}

export function applyCoopStreamEvent(state: CoopState, event: CoopStreamEvent): CoopState {
  switch (event.type) {
    case 'runStarted': {
      const existing = state.messagesByRoom[event.roomId] ?? []
      const nextMsgs = existing.some((m) => m.id === event.userMessage.id)
        ? existing
        : [...existing, event.userMessage]
      return {
        ...state,
        error: null,
        runningByRoom: { ...state.runningByRoom, [event.roomId]: true },
        delegationsByRoom: { ...state.delegationsByRoom, [event.roomId]: [] },
        messagesByRoom: { ...state.messagesByRoom, [event.roomId]: nextMsgs },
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
      const existing = state.messagesByRoom[event.roomId] ?? []
      const exists = existing.some((m) => m.id === event.message.id)
      const nextMsgs = exists
        ? existing.map((m) => (m.id === event.message.id ? event.message : m))
        : [...existing, event.message]
      return {
        ...state,
        messagesByRoom: { ...state.messagesByRoom, [event.roomId]: nextMsgs },
        progressByMessage: { ...state.progressByMessage, [event.message.id]: [] },
      }
    }

    case 'agentChunk': {
      const existing = state.messagesByRoom[event.roomId] ?? []
      const nextMsgs = existing.map((m) =>
        m.id === event.messageId ? { ...m, content: `${m.content}${event.delta}` } : m,
      )
      return {
        ...state,
        messagesByRoom: { ...state.messagesByRoom, [event.roomId]: nextMsgs },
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
          },
        ],
      }
    }

    case 'agentFinished': {
      const existing = state.messagesByRoom[event.roomId] ?? []
      const exists = existing.some((m) => m.id === event.message.id)
      const nextMsgs = exists
        ? existing.map((m) => (m.id === event.message.id ? event.message : m))
        : [...existing, event.message]
      const nextRooms = state.rooms.map((r) =>
        r.id === event.roomId
          ? {
              ...r,
              lastMessagePreview: event.message.content.replace(/\s+/g, ' ').slice(0, 96),
              lastMessageAt: event.message.updatedAt,
            }
          : r,
      )
      return {
        ...state,
        rooms: nextRooms,
        messagesByRoom: { ...state.messagesByRoom, [event.roomId]: nextMsgs },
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
  const listeners = new Set<() => void>()

  const emit = () => {
    for (const listener of listeners) listener()
  }

  const setState = (updater: CoopState | ((prev: CoopState) => CoopState)) => {
    state = typeof updater === 'function' ? updater(state) : updater
    emit()
  }

  const loadMessages = async (roomId: string) => {
    const messages = await transport.coopListMessages(roomId, 120)
    const lastDelegations =
      [...messages].reverse().find((m) => m.delegations && m.delegations.length > 0)?.delegations ?? []
    setState((prev) => {
      const existingById = new Map((prev.messagesByRoom[roomId] ?? []).map((m) => [m.id, m]))
      const merged = prev.runningByRoom[roomId]
        ? messages.map((m) => {
            const live = existingById.get(m.id)
            if (m.status === 'streaming' && live && live.content.length > m.content.length) {
              return { ...m, content: live.content }
            }
            return m
          })
        : messages
      return {
        ...prev,
        messagesByRoom: { ...prev.messagesByRoom, [roomId]: merged },
        delegationsByRoom:
          (prev.delegationsByRoom[roomId]?.length ?? 0) > 0
            ? prev.delegationsByRoom
            : { ...prev.delegationsByRoom, [roomId]: lastDelegations },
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

    async initialize() {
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
          await loadMessages(activeRoomId)
        }
      } catch (err: any) {
        setState((prev) => ({
          ...prev,
          loading: false,
          error: err?.message || String(err),
        }))
      }
    },

    async selectRoom(roomId: string) {
      setState((prev) => ({ ...prev, activeRoomId: roomId, error: null }))
      try {
        await loadMessages(roomId)
      } catch (err: any) {
        setState((prev) => ({ ...prev, error: err?.message || String(err) }))
      }
    },

    async openDm(agentId: string, workspacePath?: string | null) {
      const dmRoom = await transport.coopOpenDm(agentId, workspacePath)
      const rooms = await transport.coopListRooms()
      setState((prev) => ({ ...prev, rooms, activeRoomId: dmRoom.id, error: null }))
      await loadMessages(dmRoom.id)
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
        await loadMessages(activeRoomId)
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
      await loadMessages(room.id)
      return room
    },

    async deleteRoom(roomId: string) {
      await transport.coopDeleteRoom(roomId)
      const rooms = await transport.coopListRooms()
      const activeRoomId =
        state.activeRoomId === roomId ? rooms[0]?.id ?? null : state.activeRoomId
      setState((prev) => ({ ...prev, rooms, activeRoomId, error: null }))
      if (activeRoomId) {
        await loadMessages(activeRoomId)
      }
    },

    async sendMessage(prompt: string, options?: { workspacePath?: string | null; userName?: string | null; fastMode?: boolean }) {
      const roomId = state.activeRoomId
      if (!roomId || !prompt.trim()) return
      setState((prev) => ({
        ...prev,
        error: null,
        runningByRoom: { ...prev.runningByRoom, [roomId]: true },
      }))
      try {
        await transport.coopStreamMessage(
          {
            roomId,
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
