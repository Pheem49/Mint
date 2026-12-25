import { describe, expect, it } from 'vitest'
import {
  applySubagentLiveEvent,
  emptyLiveSubagentsState,
  formatSubagentWakeupPrompt,
} from './controller'
import type { SubagentSessionSnapshot } from './types'

const makeSnap = (overrides: Partial<SubagentSessionSnapshot> = {}): SubagentSessionSnapshot => ({
  subagentId: 'chat-1::subagent::tracer::abcd1234',
  parentChatId: 'chat-1',
  label: 'tracer',
  profile: 'explorer',
  task: 'Trace webhook path',
  status: 'running',
  background: true,
  elapsedMs: 1200,
  steps: 1,
  summaryPreview: '',
  queuedCount: 0,
  createdAtMs: 1000,
  updatedAtMs: 1000,
  ...overrides,
})

describe('applySubagentLiveEvent', () => {
  it('tracks live thinking deltas, tool calls, messages, and background completion wake-ups', () => {
    let state = emptyLiveSubagentsState()
    const snap = makeSnap()

    state = applySubagentLiveEvent(state, {
      type: 'started',
      parentChatId: 'chat-1',
      snapshot: snap,
    })
    expect(state.sessions).toHaveLength(1)

    state = applySubagentLiveEvent(state, {
      type: 'progress',
      parentChatId: 'chat-1',
      subagentId: snap.subagentId,
      label: 'tracer',
      progress: {
        type: 'ThinkingDelta',
        data: { id: 't1', delta: 'Checking ', elapsed_ms: 4000, subagent: 'tracer' },
      },
    })
    state = applySubagentLiveEvent(state, {
      type: 'progress',
      parentChatId: 'chat-1',
      subagentId: snap.subagentId,
      label: 'tracer',
      progress: {
        type: 'ThinkingDelta',
        data: { id: 't1', delta: 'routes...', elapsed_ms: 12000, subagent: 'tracer' },
      },
    })

    const detail = state.detailsById[snap.subagentId]
    expect(detail.progress).toHaveLength(1)
    expect(detail.progress[0]).toMatchObject({
      type: 'ThinkingDelta',
      data: { id: 't1', delta: 'Checking routes...', elapsed_ms: 12000, subagent: 'tracer' },
    })

    state = applySubagentLiveEvent(state, {
      type: 'messageAdded',
      parentChatId: 'chat-1',
      subagentId: snap.subagentId,
      message: {
        id: 'm2',
        role: 'user',
        content: 'Also check auth headers',
        createdAtMs: 2000,
        queued: true,
      },
    })
    expect(state.detailsById[snap.subagentId].messages.at(-1)?.queued).toBe(true)

    const doneSnap = makeSnap({ status: 'completed', elapsedMs: 15000, summaryPreview: 'All clean' })
    state = applySubagentLiveEvent(state, {
      type: 'completed',
      parentChatId: 'chat-1',
      snapshot: doneSnap,
      notice: {
        subagentId: snap.subagentId,
        parentChatId: 'chat-1',
        label: 'tracer',
        profile: 'explorer',
        status: 'completed',
        elapsedMs: 15000,
        steps: 4,
        summary: 'All routes verified cleanly.',
      },
    })

    expect(state.sessions[0].status).toBe('completed')
    expect(state.pendingCompletions).toHaveLength(1)
    const prompt = formatSubagentWakeupPrompt(state.pendingCompletions)
    expect(prompt).toContain('Background Subagent "tracer"')
    expect(prompt).toContain('All routes verified cleanly.')
  })
})
