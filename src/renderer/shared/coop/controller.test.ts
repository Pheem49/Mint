import { describe, expect, it } from 'vitest'
import { createCoopController } from './controller'
import type { CoopTransport } from './transport'
import type { CoopAgent, CoopMessage, CoopRoom, CoopStreamEvent } from './types'

const atlas: CoopAgent = {
  id: 'agent-atlas',
  handle: 'atlas',
  name: 'Atlas',
  role: 'Team lead',
  color: '#f59e0b',
  avatar: '◆',
  systemPrompt: 'Lead',
  createdAt: '2026-12-14T00:00:00Z',
  updatedAt: '2026-12-14T00:00:00Z',
}

const forge: CoopAgent = {
  id: 'agent-forge',
  handle: 'forge',
  name: 'Forge',
  role: 'Builder',
  color: '#10b981',
  avatar: '■',
  systemPrompt: 'Build',
  createdAt: '2026-12-14T00:00:00Z',
  updatedAt: '2026-12-14T00:00:00Z',
}

const generalRoom: CoopRoom = {
  id: 'room-general',
  kind: 'channel',
  name: 'general',
  topic: 'Team room',
  routingMode: 'lead',
  leadAgentId: 'agent-atlas',
  memberAgentIds: ['agent-atlas', 'agent-forge'],
  createdAt: '2026-12-14T00:00:00Z',
  updatedAt: '2026-12-14T00:00:00Z',
}

function makeMessage(partial: Partial<CoopMessage> & { id: number; senderKind: CoopMessage['senderKind'] }): CoopMessage {
  return {
    roomId: 'room-general',
    content: '',
    status: 'streaming',
    createdAt: '2026-12-14T00:00:00Z',
    updatedAt: '2026-12-14T00:00:00Z',
    ...partial,
  }
}

function stubTransport(events: CoopStreamEvent[]): CoopTransport {
  return {
    coopListAgents: async () => [atlas, forge],
    coopSaveAgent: async () => atlas,
    coopDeleteAgent: async () => true,
    coopImportSubagent: async () => forge,
    coopListRooms: async () => [generalRoom],
    coopSaveRoom: async () => generalRoom,
    coopDeleteRoom: async () => true,
    coopOpenDm: async () => ({ ...generalRoom, id: 'dm-agent-forge', kind: 'dm', name: 'Forge' }),
    coopListMessages: async () => [],
    coopStreamMessage: async (_req, onEvent) => {
      for (const ev of events) onEvent(ev)
    },
    coopCancelRun: async () => true,
  }
}

describe('createCoopController', () => {
  it('streams concurrent multi-agent chunks into separate messages without interleaving', async () => {
    const events: CoopStreamEvent[] = [
      {
        type: 'runStarted',
        runId: 'run-1',
        roomId: 'room-general',
        mode: 'lead',
        userMessage: makeMessage({ id: 1, senderKind: 'user', content: 'Ship Friday launch', status: 'completed' }),
      },
      {
        type: 'agentStarted',
        runId: 'run-1',
        roomId: 'room-general',
        message: makeMessage({ id: 2, senderKind: 'agent', agentId: 'agent-atlas', agentName: 'Atlas' }),
      },
      {
        type: 'delegationPlanned',
        runId: 'run-1',
        roomId: 'room-general',
        leadAgentId: 'agent-atlas',
        tasks: [
          {
            id: 'del-1',
            runId: 'run-1',
            agentId: 'agent-forge',
            agentHandle: 'forge',
            agentName: 'Forge',
            instruction: 'Verify build',
            status: 'queued',
          },
        ],
      },
      {
        type: 'agentStarted',
        runId: 'run-1',
        roomId: 'room-general',
        taskId: 'del-1',
        message: makeMessage({ id: 3, senderKind: 'agent', agentId: 'agent-forge', agentName: 'Forge' }),
      },
      { type: 'agentChunk', runId: 'run-1', roomId: 'room-general', messageId: 2, agentId: 'agent-atlas', delta: 'Splitting ' },
      { type: 'agentChunk', runId: 'run-1', roomId: 'room-general', messageId: 3, agentId: 'agent-forge', delta: 'Build ' },
      { type: 'agentChunk', runId: 'run-1', roomId: 'room-general', messageId: 2, agentId: 'agent-atlas', delta: 'work.' },
      { type: 'agentChunk', runId: 'run-1', roomId: 'room-general', messageId: 3, agentId: 'agent-forge', delta: 'green!' },
      {
        type: 'agentFinished',
        runId: 'run-1',
        roomId: 'room-general',
        elapsedMs: 120,
        message: makeMessage({ id: 2, senderKind: 'agent', agentId: 'agent-atlas', agentName: 'Atlas', content: 'Splitting work.', status: 'completed' }),
      },
      {
        type: 'agentFinished',
        runId: 'run-1',
        roomId: 'room-general',
        elapsedMs: 240,
        message: makeMessage({ id: 3, senderKind: 'agent', agentId: 'agent-forge', agentName: 'Forge', content: 'Build green!', status: 'completed' }),
      },
      { type: 'runFinished', runId: 'run-1', roomId: 'room-general', status: 'completed', completedAgents: 2, failedAgents: 0 },
    ]

    const controller = createCoopController(stubTransport(events))
    await controller.initialize()
    await controller.sendMessage('Ship Friday launch')

    const snap = controller.getSnapshot()
    const msgs = snap.messagesByRoom['room-general']
    expect(msgs.map((m) => [m.id, m.content, m.status])).toEqual([
      [1, 'Ship Friday launch', 'completed'],
      [2, 'Splitting work.', 'completed'],
      [3, 'Build green!', 'completed'],
    ])
    expect(snap.delegationsByRoom['room-general']).toHaveLength(1)
    expect(snap.runningByRoom['room-general']).toBe(false)
  })

  it('tracks and dismisses per-agent pending approvals cleanly', async () => {
    const controller = createCoopController(
      stubTransport([
        {
          type: 'approvalRequested',
          runId: 'run-2',
          roomId: 'room-general',
          agentId: 'agent-forge',
          agentName: 'Forge',
          token: 'tok-abc',
          approval: { action: 'run_shell', command: 'npm test' },
        },
      ]),
    )
    await controller.initialize()
    await controller.sendMessage('@forge run tests')

    expect(controller.getSnapshot().pendingApprovals).toHaveLength(1)
    expect(controller.getSnapshot().pendingApprovals[0].agentName).toBe('Forge')

    controller.dismissApproval('tok-abc')
    expect(controller.getSnapshot().pendingApprovals).toHaveLength(0)
  })

  it('preserves live streaming content when switching back to a running room', async () => {
    let releaseStream!: () => void
    const streamGate = new Promise<void>((resolve) => {
      releaseStream = resolve
    })
    const transport: CoopTransport = {
      ...stubTransport([]),
      coopListMessages: async () => [
        makeMessage({ id: 10, senderKind: 'agent', agentId: 'agent-forge', content: '', status: 'streaming' }),
      ],
      coopStreamMessage: async (_req, onEvent) => {
        onEvent({
          type: 'agentStarted',
          runId: 'run-live',
          roomId: 'room-general',
          message: makeMessage({ id: 10, senderKind: 'agent', agentId: 'agent-forge', content: '', status: 'streaming' }),
        })
        onEvent({
          type: 'agentChunk',
          runId: 'run-live',
          roomId: 'room-general',
          messageId: 10,
          agentId: 'agent-forge',
          delta: 'Halfway done...',
        })
        await streamGate
      },
    }

    const controller = createCoopController(transport)
    await controller.initialize()
    const runPromise = controller.sendMessage('Keep streaming')
    await Promise.resolve()
    await controller.selectRoom('room-general')

    expect(controller.getSnapshot().messagesByRoom['room-general'][0].content).toBe('Halfway done...')
    releaseStream()
    await runPromise
  })

  it('loads fallback room messages after deleting an agent whose DM was active', async () => {
    let dmExists = true
    const generalRoom: CoopRoom = {
      id: 'room-general',
      kind: 'channel',
      name: 'general',
      topic: 'Main room',
      routingMode: 'lead',
      memberAgentIds: ['agent-atlas'],
      createdAt: '2026-01-01T00:00:00Z',
      updatedAt: '2026-01-01T00:00:00Z',
    }
    const dmRoom: CoopRoom = {
      id: 'dm-agent-forge',
      kind: 'dm',
      name: 'Forge',
      topic: 'Builder',
      routingMode: 'broadcast',
      memberAgentIds: ['agent-forge'],
      createdAt: '2026-01-01T00:00:00Z',
      updatedAt: '2026-01-01T00:00:00Z',
    }
    const transport: CoopTransport = {
      ...stubTransport([]),
      coopListRooms: async () => (dmExists ? [dmRoom, generalRoom] : [generalRoom]),
      coopDeleteAgent: async () => {
        dmExists = false
        return true
      },
      coopListMessages: async (roomId) =>
        roomId === 'room-general'
          ? [makeMessage({ id: 42, roomId: 'room-general', content: 'General history', status: 'completed' })]
          : [],
    }

    const controller = createCoopController(transport)
    await controller.initialize()
    expect(controller.getSnapshot().activeRoomId).toBe('dm-agent-forge')

    await controller.deleteAgent('agent-forge')
    expect(controller.getSnapshot().activeRoomId).toBe('room-general')
    expect(controller.getSnapshot().messagesByRoom['room-general'].map((m) => m.content)).toEqual([
      'General history',
    ])
  })
})
