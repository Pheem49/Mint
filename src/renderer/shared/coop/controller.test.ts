import { describe, expect, it } from 'vitest'
import {
  createCoopController,
  getSharedCoopController,
  resetSharedCoopController,
} from './controller'
import type { CoopTransport } from './transport'
import type { CoopAgent, CoopMessage, CoopRoom, CoopSession, CoopStreamEvent } from './types'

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

const defaultSession: CoopSession = {
  id: 'sess-1',
  roomId: 'room-general',
  title: 'New session',
  messageCount: 0,
  createdAt: '2026-12-14T00:00:00Z',
  updatedAt: '2026-12-14T00:00:00Z',
}

function makeMessage(partial: Partial<CoopMessage> & { id: number; senderKind: CoopMessage['senderKind'] }): CoopMessage {
  return {
    roomId: 'room-general',
    sessionId: 'sess-1',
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
    coopListSessions: async (roomId) => [{ ...defaultSession, id: `sess-${roomId}`, roomId }],
    coopCreateSession: async (roomId, title) => ({
      ...defaultSession,
      id: `sess-new-${roomId}`,
      roomId,
      title: title || 'New session',
    }),
    coopRenameSession: async (sessionId, title) => ({
      ...defaultSession,
      id: sessionId,
      title,
    }),
    coopDeleteSession: async () => true,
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
        sessionId: 'sess-room-general',
        sessionTitle: 'Ship Friday launch',
        mode: 'lead',
        userMessage: makeMessage({ id: 1, sessionId: 'sess-room-general', senderKind: 'user', content: 'Ship Friday launch', status: 'completed' }),
      },
      {
        type: 'agentStarted',
        runId: 'run-1',
        roomId: 'room-general',
        message: makeMessage({ id: 2, sessionId: 'sess-room-general', senderKind: 'agent', agentId: 'agent-atlas', agentName: 'Atlas' }),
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
        message: makeMessage({ id: 3, sessionId: 'sess-room-general', senderKind: 'agent', agentId: 'agent-forge', agentName: 'Forge' }),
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
        message: makeMessage({ id: 2, sessionId: 'sess-room-general', senderKind: 'agent', agentId: 'agent-atlas', agentName: 'Atlas', content: 'Splitting work.', status: 'completed' }),
      },
      {
        type: 'agentFinished',
        runId: 'run-1',
        roomId: 'room-general',
        elapsedMs: 240,
        message: makeMessage({ id: 3, sessionId: 'sess-room-general', senderKind: 'agent', agentId: 'agent-forge', agentName: 'Forge', content: 'Build green!', status: 'completed' }),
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
        makeMessage({ id: 10, sessionId: 'sess-room-general', senderKind: 'agent', agentId: 'agent-forge', content: '', status: 'streaming' }),
      ],
      coopStreamMessage: async (_req, onEvent) => {
        onEvent({
          type: 'agentStarted',
          runId: 'run-live',
          roomId: 'room-general',
          message: makeMessage({ id: 10, sessionId: 'sess-room-general', senderKind: 'agent', agentId: 'agent-forge', content: '', status: 'streaming' }),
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

  it('creates, switches, and isolates per-room sessions with auto-titling', async () => {
    const sessions: CoopSession[] = [
      { ...defaultSession, id: 'sess-a', roomId: 'room-general', title: 'Fix auth', messageCount: 1 },
    ]
    const msgsBySession: Record<string, CoopMessage[]> = {
      'sess-a': [
        makeMessage({ id: 1, sessionId: 'sess-a', senderKind: 'user', content: 'Fix auth', status: 'completed' }),
      ],
    }
    const transport: CoopTransport = {
      ...stubTransport([]),
      coopListSessions: async () => [...sessions],
      coopCreateSession: async (roomId, title) => {
        const created: CoopSession = {
          ...defaultSession,
          id: 'sess-b',
          roomId,
          title: title || 'New session',
          messageCount: 0,
        }
        sessions.unshift(created)
        msgsBySession['sess-b'] = []
        return created
      },
      coopListMessages: async (_roomId, _limit, sessionId) =>
        sessionId ? msgsBySession[sessionId] ?? [] : [],
      coopStreamMessage: async (req, onEvent) => {
        const sid = req.sessionId || 'sess-b'
        const userMsg = makeMessage({
          id: 2,
          sessionId: sid,
          senderKind: 'user',
          content: req.prompt,
          status: 'completed',
        })
        msgsBySession[sid] = [...(msgsBySession[sid] ?? []), userMsg]
        onEvent({
          type: 'runStarted',
          runId: 'run-s2',
          roomId: req.roomId,
          sessionId: sid,
          sessionTitle: 'Design settings panel',
          mode: 'lead',
          userMessage: userMsg,
        })
        onEvent({
          type: 'runFinished',
          runId: 'run-s2',
          roomId: req.roomId,
          status: 'completed',
          completedAgents: 1,
          failedAgents: 0,
        })
      },
    }

    const controller = createCoopController(transport)
    await controller.initialize()
    expect(controller.getSnapshot().activeSessionIdByRoom['room-general']).toBe('sess-a')
    expect(controller.getSnapshot().messagesByRoom['room-general'].map((m) => m.content)).toEqual(['Fix auth'])

    // Create fresh session -> clean empty timeline
    await controller.createSession('room-general')
    expect(controller.getSnapshot().activeSessionIdByRoom['room-general']).toBe('sess-b')
    expect(controller.getSnapshot().messagesByRoom['room-general']).toEqual([])

    // Sending message auto-titles sess-b and keeps sess-a untouched
    await controller.sendMessage('Design settings panel')
    expect(
      controller.getSnapshot().sessionsByRoom['room-general'].find((s) => s.id === 'sess-b')?.title,
    ).toBe('Design settings panel')
    expect(controller.getSnapshot().messagesByRoom['room-general'].map((m) => m.content)).toEqual([
      'Design settings panel',
    ])

    // Switch back to sess-a -> resumes previous session cleanly
    await controller.selectSession('room-general', 'sess-a')
    expect(controller.getSnapshot().activeSessionIdByRoom['room-general']).toBe('sess-a')
    expect(controller.getSnapshot().messagesByRoom['room-general'].map((m) => m.content)).toEqual(['Fix auth'])
  })

  it('clears cached room delegations when deleting the active session', async () => {
    let sessions: CoopSession[] = [
      { ...defaultSession, id: 'sess-1', roomId: 'room-general', title: 'Session 1', messageCount: 1 },
      { ...defaultSession, id: 'sess-2', roomId: 'room-general', title: 'Session 2', messageCount: 1 },
    ]
    const task1 = {
      id: 'del-1',
      runId: 'run-1',
      agentId: 'agent-forge',
      agentHandle: 'forge',
      agentName: 'Forge',
      instruction: 'Stale task from sess-1',
      status: 'completed' as const,
    }
    const transport: CoopTransport = {
      ...stubTransport([]),
      coopListSessions: async () => [...sessions],
      coopDeleteSession: async (sessionId) => {
        sessions = sessions.filter((s) => s.id !== sessionId)
        return true
      },
      coopListMessages: async (_roomId, _limit, sessionId) =>
        sessionId === 'sess-1'
          ? [makeMessage({ id: 10, sessionId: 'sess-1', status: 'completed', delegations: [task1] })]
          : [makeMessage({ id: 20, sessionId: 'sess-2', status: 'completed', delegations: [] })],
    }

    const controller = createCoopController(transport)
    await controller.initialize()
    expect(controller.getSnapshot().delegationsByRoom['room-general']).toHaveLength(1)

    await controller.deleteSession('room-general', 'sess-1')
    expect(controller.getSnapshot().activeSessionIdByRoom['room-general']).toBe('sess-2')
    expect(controller.getSnapshot().delegationsByRoom['room-general'] ?? []).toEqual([])
  })

  it('preserves live streaming state across re-mount / view switches via shared controller', async () => {
    resetSharedCoopController()
    let emitEvent: ((event: CoopStreamEvent) => void) | null = null
    let resolveStream: (() => void) | null = null

    const transport: CoopTransport = {
      ...stubTransport([]),
      coopStreamMessage: (_req, onEvent) =>
        new Promise<void>((resolve) => {
          emitEvent = onEvent
          resolveStream = resolve
        }),
    }

    const firstMount = getSharedCoopController(transport)
    await firstMount.initialize()

    const sendPromise = firstMount.sendMessage('Run background task')
    emitEvent!({
      type: 'runStarted',
      runId: 'run-live',
      roomId: 'room-general',
      sessionId: 'sess-room-general',
      sessionTitle: 'Run background task',
      userMessage: makeMessage({
        id: 1,
        sessionId: 'sess-room-general',
        senderKind: 'user',
        content: 'Run background task',
        status: 'completed',
      }),
    })
    emitEvent!({
      type: 'agentStarted',
      runId: 'run-live',
      roomId: 'room-general',
      sessionId: 'sess-room-general',
      agent: atlas,
      message: makeMessage({
        id: 2,
        sessionId: 'sess-room-general',
        senderKind: 'agent',
        senderId: atlas.id,
        content: '',
        status: 'streaming',
      }),
    })
    emitEvent!({
      type: 'agentChunk',
      runId: 'run-live',
      roomId: 'room-general',
      agentId: atlas.id,
      messageId: 2,
      delta: 'Working in background...',
    })

    // Simulate switching away from Co-op and coming back later
    const secondMount = getSharedCoopController(transport)
    expect(secondMount).toBe(firstMount)
    await secondMount.initialize()

    const snap = secondMount.getSnapshot()
    expect(snap.runningByRoom['room-general']).toBe(true)
    expect(snap.messagesByRoom['room-general']?.find((m) => m.id === 2)?.content).toBe(
      'Working in background...',
    )

    emitEvent!({
      type: 'runFinished',
      runId: 'run-live',
      roomId: 'room-general',
    })
    resolveStream!()
    await sendPromise

    expect(secondMount.getSnapshot().runningByRoom['room-general']).toBe(false)
    resetSharedCoopController()
  })
})
