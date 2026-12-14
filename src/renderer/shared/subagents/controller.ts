import { reduceLiveAgentProgress } from '../agentProgress'
import type { AgentProgress } from '../types'
import type {
  SubagentCompletionNotice,
  SubagentLiveEvent,
  SubagentMessage,
  SubagentSessionDetail,
  SubagentSessionSnapshot,
} from './types'

export interface LiveSubagentsState {
  sessions: SubagentSessionSnapshot[]
  detailsById: Record<string, SubagentSessionDetail>
  pendingCompletions: SubagentCompletionNotice[]
}

export function emptyLiveSubagentsState(): LiveSubagentsState {
  return {
    sessions: [],
    detailsById: {},
    pendingCompletions: [],
  }
}

function upsertSnapshot(
  list: SubagentSessionSnapshot[],
  snapshot: SubagentSessionSnapshot,
): SubagentSessionSnapshot[] {
  const idx = list.findIndex((s) => s.subagentId === snapshot.subagentId)
  if (idx < 0) return [...list, snapshot]
  const next = list.slice()
  next[idx] = snapshot
  return next
}

export function applySubagentLiveEvent(
  state: LiveSubagentsState,
  event: SubagentLiveEvent,
): LiveSubagentsState {
  switch (event.type) {
    case 'started': {
      const existing = state.detailsById[event.snapshot.subagentId]
      const detail: SubagentSessionDetail = existing
        ? { ...existing, ...event.snapshot }
        : {
            ...event.snapshot,
            messages: event.snapshot.task
              ? [
                  {
                    id: `init-${event.snapshot.subagentId}`,
                    role: 'parent',
                    content: event.snapshot.task,
                    createdAtMs: event.snapshot.createdAtMs,
                  },
                ]
              : [],
            progress: [],
            queuedMessages: [],
          }
      return {
        ...state,
        sessions: upsertSnapshot(state.sessions, event.snapshot),
        detailsById: {
          ...state.detailsById,
          [event.snapshot.subagentId]: detail,
        },
      }
    }

    case 'progress': {
      const existing = state.detailsById[event.subagentId]
      if (!existing) return state
      const nextProgress: AgentProgress[] = reduceLiveAgentProgress(
        existing.progress,
        event.progress,
      )
      return {
        ...state,
        detailsById: {
          ...state.detailsById,
          [event.subagentId]: {
            ...existing,
            progress: nextProgress,
          },
        },
      }
    }

    case 'messageAdded': {
      const existing = state.detailsById[event.subagentId]
      if (!existing) return state
      const already = existing.messages.some((m) => m.id === event.message.id)
      const messages: SubagentMessage[] = already
        ? existing.messages.map((m) => (m.id === event.message.id ? event.message : m))
        : [...existing.messages, event.message]
      return {
        ...state,
        detailsById: {
          ...state.detailsById,
          [event.subagentId]: {
            ...existing,
            messages,
          },
        },
      }
    }

    case 'statusChanged': {
      const existing = state.detailsById[event.snapshot.subagentId]
      return {
        ...state,
        sessions: upsertSnapshot(state.sessions, event.snapshot),
        detailsById: existing
          ? {
              ...state.detailsById,
              [event.snapshot.subagentId]: {
                ...existing,
                ...event.snapshot,
              },
            }
          : state.detailsById,
      }
    }

    case 'completed': {
      const existing = state.detailsById[event.snapshot.subagentId]
      const alreadyQueued = state.pendingCompletions.some(
        (n) =>
          n.subagentId === event.notice.subagentId &&
          n.summary === event.notice.summary,
      )
      return {
        sessions: upsertSnapshot(state.sessions, event.snapshot),
        detailsById: existing
          ? {
              ...state.detailsById,
              [event.snapshot.subagentId]: {
                ...existing,
                ...event.snapshot,
              },
            }
          : state.detailsById,
        pendingCompletions:
          event.snapshot.background && !alreadyQueued
            ? [...state.pendingCompletions, event.notice]
            : state.pendingCompletions,
      }
    }
  }
}

export function formatSubagentWakeupPrompt(notices: SubagentCompletionNotice[]): string {
  const blocks = notices.map((n) => {
    const secs = Math.max(1, Math.round(n.elapsedMs / 1000))
    return `[Background Subagent "${n.label}" (${n.profile}) ${n.status} in ${secs}s]\n${n.summary}`
  })
  return (
    `The following background subagent(s) have finished and reported back:\n\n` +
    `${blocks.join('\n\n---\n\n')}\n\n` +
    `Synthesize their findings concisely for the user and address any issues they discovered.`
  )
}
