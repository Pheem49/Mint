import { describe, it, expect } from 'vitest'
import { applyTurn, activeTurn, modelExpression, type Turn } from './state'
const turn = (chatId: string, turnId: number, seq: number, status: Turn['status']): Turn => ({ chatId, turnId, seq, status, text: '', prompt: '', tool: null })
describe('Companion state', () => {
  it('ignores another host and stale turn updates after reconnect', () => {
    let turns = applyTurn([], turn('a', 1, 3, 'completed'), 'host-a', 'host-a')
    turns = applyTurn(turns, turn('a', 1, 2, 'thinking'), 'host-a', 'host-a')
    turns = applyTurn(turns, turn('b', 2, 4, 'working'), 'host-b', 'host-a')
    expect(turns).toHaveLength(1)
    expect(turns[0].status).toBe('completed')
  })
  it('queued chat does not replace the running agent display', () => {
    const turns = [turn('a', 1, 1, 'working'), turn('a', 2, 2, 'queued'), turn('b', 3, 3, 'responding')]
    expect(activeTurn(turns, 'a')?.turnId).toBe(1)
    expect(activeTurn(turns, 'b')?.turnId).toBe(3)
  })
  it('manual expressions win over failures while Auto returns to normal', () => {
    expect(modelExpression(4, 'failed')).toBe(4)
    expect(modelExpression(-1, 'failed')).toBe(1)
    expect(modelExpression(-1, 'completed')).toBe(0)
  })
})
it('a disconnected or deleted conversation leaves the character idle', async () => {
  const { characterStatus } = await import('./state')
  expect(characterStatus('working', false, true)).toBe('idle')
  expect(characterStatus('responding', true, false)).toBe('idle')
  expect(characterStatus('working', true, true)).toBe('working')
})

// Reconnecting must never pick an unrelated or ambiguous process.
describe('host recovery', () => {
  it('recovers a restarted host while preserving an existing live selection', async () => {
    const { recoverHost } = await import('./state')
    const hosts = [{ hostId: 'new', name: 'Mint', identity: 'desktop:home' }]
    expect(recoverHost(hosts, 'old', 'desktop:home')?.hostId).toBe('new')
    expect(recoverHost([...hosts, { hostId: 'old', name: 'Mint', identity: 'desktop:home' }], 'old', 'desktop:home')?.hostId).toBe('old')
  })
  it('waits when a replacement is unrelated, ambiguous, or from an older host', async () => {
    const { recoverHost } = await import('./state')
    const host = { hostId: 'new', name: 'Mint', identity: 'desktop:home' }
    expect(recoverHost([host], 'old', 'cli:project')).toBeUndefined()
    expect(recoverHost([host, { ...host, hostId: 'other' }], 'old', host.identity)).toBeUndefined()
    expect(recoverHost([{ hostId: 'new', name: 'Mint' }], 'old', '')).toBeUndefined()
    expect(recoverHost([], 'old', host.identity)).toBeUndefined()
    expect(recoverHost([host], '', '')?.hostId).toBe('new')
  })
})

it('does not mistake a previously running sibling for the restarted selection', async () => {
  const { recoverHost } = await import('./state')
  const sibling = { hostId: 'sibling', name: 'Mint', identity: 'desktop:home' }
  expect(recoverHost([sibling], 'old', 'desktop:home', ['sibling'])).toBeUndefined()
  expect(recoverHost([{ ...sibling, hostId: 'restarted' }], 'old', 'desktop:home', ['sibling'])?.hostId).toBe('restarted')
})

it('only enables conversation handoff for an online, existing session and supported host', async () => {
  const { handoffState } = await import('./state')
  expect(handoffState(false, true, 'desktop')).toBe('offline')
  expect(handoffState(true, false, 'web')).toBe('missing')
  expect(handoffState(true, true, undefined)).toBe('unsupported')
  expect(handoffState(true, true, 'tui')).toBe('ready')
})

it('groups general chats separately from workspace projects', async () => {
  const { groupSessions } = await import('./state')
  const groups = groupSessions([
    { chatId: '1', title: 'Code chat', workspace: '/home/user/Mint-CLI' },
    { chatId: '2', title: 'Casual chat', workspace: null },
    { chatId: '3', title: 'Another code chat', workspace: '/home/user/Mint-CLI' },
    { chatId: '4', title: 'Empty ws', workspace: '   ' },
  ])
  expect(groups.map(g => g.label)).toEqual(['General Chat', 'Project · Mint-CLI'])
  expect(groups[0].sessions.map(s => s.chatId)).toEqual(['2', '4'])
  expect(groups[1].sessions.map(s => s.chatId)).toEqual(['1', '3'])
})

it('infers facial expression from reply text when set to Auto', async () => {
  const { inferReplyExpression, modelExpression } = await import('./state')
  expect(inferReplyExpression('งื้อ ขอบคุณนะคะพี่ภีม! เขินแย่เลย')).toBe(6)
  expect(inferReplyExpression('โกรธแล้วนะ!')).toBe(7)
  expect(inferReplyExpression('เหมียว~')).toBe(5)
  expect(inferReplyExpression('Thank you! I am so glad to help.')).toBe(4)
  expect(inferReplyExpression('I am a bit confused about that.')).toBe(1)
  expect(inferReplyExpression('That makes me blush!')).toBe(6)
  expect(modelExpression(-1, 'completed', 6)).toBe(6)
  expect(modelExpression(2, 'completed', 6)).toBe(2)
})
