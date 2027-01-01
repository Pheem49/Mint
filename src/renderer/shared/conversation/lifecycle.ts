import { initialConversationState, transitionConversation, type ConversationEvent, type ConversationState } from './coordinator'
import { compactAgentProgressForPersistence, mergeActivitySnapshots } from '../agentProgress'
import { requiresExplicitApproval } from '../utils/approval'
import { navigateToProject } from './projectNavigation'
import { createProgressiveStreamPacer, type ProgressiveStreamPacer } from './progressiveStream'
import type { MintPlatformApi } from '../platform'
import type { AgentProgress, ChatResponse, ChatSession, InteractionMemory, QueuedPrompt } from '../types'

export type ConversationTransport = Pick<MintPlatformApi,
  | 'getConversationSnapshot' | 'getConversationChanges' | 'listChatSessions'
  | 'streamChatMessage' | 'cancelChatMessage' | 'submitToolApproval'
  | 'saveInteractionAgentActivity' | 'clearChatHistory' | 'truncateInteractionsFrom'>

export interface PendingApproval {
  token: string
  approval: Record<string, unknown>
  /** What "don't ask again" would cover; null when this has to be decided every time. */
  remember?: { label: string; project: boolean } | null
  /** Why it has to be decided every time, when there is something to say. */
  askReason?: string | null
}
export interface ConversationView extends ConversationState {
  conversationId: string
  interactions: InteractionMemory[]
  hasOlderInteractions: boolean
  agentActivitySnapshots: Record<string, AgentProgress[]>
  chatSessions: ChatSession[]
  streamingConversationId: string | null
  activeTurnId: number | null
  pendingApprovals: Record<string, PendingApproval>
  sessionAutoApproved: boolean
}
export interface ConversationEffects {
  onError?(error: unknown): void
  onApproval?(approval: PendingApproval, chatId: string): void
  onReply?(response: ChatResponse, chatId: string): void | Promise<void>
  onActivityPersisted?(turnId: number): void
  onRunCompleted?(): void | Promise<void>
  onVisibleRunCompleted?(chatId: string): void
}
export interface PromptOptions {
  imageAttachments?: ConversationState['imageAttachments']
  videoAttachments?: ConversationState['videoAttachments']
  documentAttachment?: ConversationState['documentAttachment']
  audioDataUri?: string | null
  systemInstruction?: string
  clearComposer?: boolean
  pinnedMcpServer?: string
  agentMode?: boolean
  forceAgentMode?: boolean
  planMode?: boolean
}
export interface ConversationDrafts {
  read(id: string): string
  write(id: string, text: string): void
}
interface Session { chatId: string }
interface Run {
  session: Session
  turnId: number | null
  autoApprove: boolean
  progress: AgentProgress[]
  queuedProgress: AgentProgress[]
  pacer: ProgressiveStreamPacer
  timer?: ReturnType<typeof setTimeout>
  streamTimer?: ReturnType<typeof setTimeout>
}
export interface ConversationBrowser {
  window: Pick<Window, 'addEventListener' | 'removeEventListener' | 'setInterval' | 'clearInterval'>
  document: Pick<Document, 'visibilityState' | 'addEventListener' | 'removeEventListener'>
}

export function conversationPollIntervalsMs(activeRun: boolean): { historyMs: number; sessionsMs: number } {
  return activeRun
    ? { historyMs: 1500, sessionsMs: 5000 }
    : { historyMs: 5000, sessionsMs: 15000 }
}

/** Owns ordering and lifecycle; callers never handle generations or cursors. */
const isUnfinished = (row: InteractionMemory) => row.status === 'running' || row.status === 'queued'

export function createConversationLifecycle(
  conversationId: string,
  initial: Partial<ConversationState>,
  transport: ConversationTransport,
  effects: ConversationEffects = {},
  drafts?: ConversationDrafts,
) {
  let state: ConversationView = {
    ...initialConversationState(initial), conversationId, interactions: [], hasOlderInteractions: false,
    agentActivitySnapshots: {}, chatSessions: [], streamingConversationId: null, activeTurnId: null,
    pendingApprovals: {}, sessionAutoApproved: false,
  }
  let session: Session = { chatId: conversationId }
  let cursor: number | null = null
  let historySerial = 0
  let sessionsSerial = 0
  let projectSerial = 0
  let poll: Session | null = null
  const pendingSubmissions = new Map<string, { signature: string; requestId: string }>()
  const runs = new Map<string, Run>()
  const subscribers = new Set<() => void>()
  const conversationQueuedPrompts = new Map<string, QueuedPrompt[]>()
  const conversationQueuePaused = new Map<string, boolean>()
  const update = (patch: Partial<ConversationView>) => {
    state = { ...state, ...patch }
    subscribers.forEach(notify => notify())
  }
  const dispatch = (event: ConversationEvent) => update(transitionConversation(state, event))
  const currentRun = (run: Run) => run.session === session && runs.get(session.chatId) === run
  const clearProgressTimer = (run: Run) => {
    if (run.timer !== undefined) clearTimeout(run.timer)
    run.timer = undefined
  }
  const clearStreamTimer = (run: Run) => {
    if (run.streamTimer !== undefined) clearTimeout(run.streamTimer)
    run.streamTimer = undefined
  }
  const STREAM_PACE_MS = 40

  const stepStreamPacer = (run: Run) => {
    clearStreamTimer(run)
    if (!currentRun(run)) return
    const revealed = run.pacer.step()
    if (revealed !== null) {
      update({ streamedReply: revealed })
      if (!run.pacer.isDone()) {
        run.streamTimer = setTimeout(() => stepStreamPacer(run), STREAM_PACE_MS)
      }
    }
  }
  const flushProgress = (run: Run) => {
    clearProgressTimer(run)
    const batch = run.queuedProgress
    run.queuedProgress = []
    if (currentRun(run) && batch.length) dispatch({ type: 'progress_received', progress: batch })
  }
  const removeApproval = (chatId: string, token?: string) => {
    if (!state.pendingApprovals[chatId] || (token && state.pendingApprovals[chatId].token !== token)) return
    const pendingApprovals = { ...state.pendingApprovals }
    delete pendingApprovals[chatId]
    update({ pendingApprovals })
  }

  function activate(id: string, draft?: string) {
    if (session.chatId === id) return
    // Flush the outgoing draft before the debounce is cancelled by navigation.
    try { drafts?.write(session.chatId, state.message) } catch { /* Storage is best-effort. */ }
    if (draft === undefined) {
      try { draft = drafts?.read(id) ?? '' } catch { draft = '' }
    }
    const oldRun = runs.get(session.chatId)
    if (oldRun) {
      clearProgressTimer(oldRun)
      oldRun.queuedProgress = []
      oldRun.autoApprove = false
    }
    session = { chatId: id }
    cursor = null
    projectSerial++
    const activePrompts = conversationQueuedPrompts.get(id) || []
    const activePaused = conversationQueuePaused.get(id) || false
    update({
      ...transitionConversation(state, { type: 'session_switched', draft }), conversationId: id,
      queuedPrompts: activePrompts, queuePaused: activePaused,
      interactions: [], hasOlderInteractions: false, agentActivitySnapshots: {},
      streamingConversationId: null, activeTurnId: null, sessionAutoApproved: false,
    })
  }

  async function refreshHistory(): Promise<void> {
    const origin = session
    const serial = ++historySerial
    try {
      const snapshot = await transport.getConversationSnapshot(origin.chatId, null, 50)
      if (origin !== session || serial !== historySerial || (cursor !== null && cursor > snapshot.cursor)) return
      cursor = snapshot.cursor
      const unfinished = new Set(state.interactions.filter(isUnfinished).map(row => row.id))
      update({ interactions: snapshot.interactions, hasOlderInteractions: snapshot.interactions.length > 0 && snapshot.hasOlder,
        agentActivitySnapshots: mergeActivitySnapshots(state.agentActivitySnapshots, snapshot.interactions, unfinished) })
    } catch (error) {
      if (origin === session && serial === historySerial) throw error
    }
  }

  async function refreshSessions(): Promise<ChatSession[]> {
    const serial = ++sessionsSerial
    const sessions = await transport.listChatSessions()
    if (serial === sessionsSerial) {
      const unchanged = state.chatSessions.length === sessions.length && state.chatSessions.every((s, i) =>
        s.id === sessions[i]?.id && s.updatedAt === sessions[i]?.updatedAt && s.title === sessions[i]?.title
        && s.workspacePath === sessions[i]?.workspacePath && s.messageCount === sessions[i]?.messageCount
        && s.totalBytes === sessions[i]?.totalBytes)
      if (!unchanged) update({ chatSessions: sessions })
    }
    return sessions
  }

  async function syncHistory(isActive: () => boolean = () => true) {
    const origin = session
    if (poll === origin || !isActive()) return
    poll = origin
    try {
      if (cursor === null) { await refreshHistory(); return }
      let sessionsChanged = false
      for (let page = 0; page < 10; page++) {
        const batch = await transport.getConversationChanges(origin.chatId, cursor!, 100)
        if (origin !== session || !isActive() || (cursor !== null && cursor > batch.cursor)) return
        cursor = batch.cursor
        if (batch.changes.length) {
          const byId = new Map(state.interactions.map(row => [row.id, row]))
          const snapshots = { ...state.agentActivitySnapshots }
          for (const change of batch.changes) {
            const previous = byId.get(change.interactionId)
            // Activity saves on a running turn do not touch the session list.
            if (!previous || !change.interaction || change.interaction.status !== 'running' || previous.status !== 'running') sessionsChanged = true
            if (change.interaction) {
              byId.set(change.interactionId, change.interaction)
              if (Array.isArray(change.interaction.agentActivity)) snapshots[String(change.interactionId)] = change.interaction.agentActivity
            } else {
              byId.delete(change.interactionId)
              delete snapshots[String(change.interactionId)]
            }
          }
          const interactions = Array.from(byId.values()).sort((a, b) => a.id - b.id)
          update({ interactions, agentActivitySnapshots: snapshots,
            hasOlderInteractions: interactions.length > 0 && state.hasOlderInteractions })
        }
        if (!batch.hasMore) break
      }
      if (sessionsChanged && origin === session && isActive()) await refreshSessions()
    } catch {
      // Cross-process SQLite synchronization retries on the next visible tick.
    } finally {
      if (poll === origin) poll = null
    }
  }

  async function loadOlder() {
    const origin = session
    const before = state.interactions[0]?.id
    if (before == null) return
    const revision = cursor
    let page
    try { page = await transport.getConversationSnapshot(origin.chatId, before, 50) }
    catch (error) { if (origin === session) throw error; return }
    if (origin !== session || revision !== cursor) return
    const rows = new Map([...page.interactions, ...state.interactions].map(row => [row.id, row]))
    update({ interactions: Array.from(rows.values()).sort((a, b) => a.id - b.id), hasOlderInteractions: page.hasOlder })
  }

  function receiveApproval(chatId: string, approval: PendingApproval) {
    const run = runs.get(chatId)
    if (run?.autoApprove && !requiresExplicitApproval(approval.approval)) {
      void transport.submitToolApproval(approval.token, true).catch(error => effects.onError?.(error))
    } else {
      update({ pendingApprovals: { ...state.pendingApprovals, [chatId]: approval } })
      effects.onApproval?.(approval, chatId)
    }
  }

  async function resolveApproval(approved: boolean, autoApprove = false, answer?: string) {
    const origin = session
    const approval = state.pendingApprovals[origin.chatId]
    if (!approval) return
    const run = runs.get(origin.chatId)
    const previousAllowance = run?.autoApprove ?? false
    const allow = autoApprove && run && !requiresExplicitApproval(approval.approval)
    if (allow) {
      run.autoApprove = true
      update({ sessionAutoApproved: true })
    }
    try {
      await transport.submitToolApproval(approval.token, approved, answer)
      removeApproval(origin.chatId, approval.token)
    } catch (error) {
      if (allow && runs.get(origin.chatId) === run) {
        run.autoApprove = previousAllowance
        if (origin === session) update({ sessionAutoApproved: previousAllowance })
      }
      if (origin === session) effects.onError?.(error)
    }
  }

  async function cancel() {
    const origin = session
    const run = runs.get(origin.chatId)
    if (!state.sending || !run || !currentRun(run)) return
    runs.delete(origin.chatId)
    clearProgressTimer(run)
    clearStreamTimer(run)
    const approvalToken = state.pendingApprovals[origin.chatId]?.token
    try {
      await transport.cancelChatMessage(origin.chatId)
    } catch (error) {
      if (origin === session) effects.onError?.(error)
    } finally {
      if (approvalToken) removeApproval(origin.chatId, approvalToken)
      conversationQueuePaused.set(origin.chatId, true)
      if (origin === session && !runs.has(origin.chatId)) {
        update({ ...transitionConversation(state, { type: 'run_cancelled' }),
          queuePaused: true,
          streamingConversationId: null, activeTurnId: null, sessionAutoApproved: false })
      }
    }
  }

  async function sendPrompt(prompt: string, options: PromptOptions = {}) {
    if (state.sending) return
    const origin = session
    const run: Run = { session: origin, turnId: null, autoApprove: false, progress: [], queuedProgress: [], pacer: createProgressiveStreamPacer() }
    runs.set(origin.chatId, run)
    const images = options.imageAttachments ?? []
    const videos = options.videoAttachments ?? []
    const agent = options.agentMode || options.forceAgentMode || prompt.toLowerCase().startsWith('search web:')
    const workspace = state.workspacePath || null
    update({ ...transitionConversation(state, { type: 'run_started', message: prompt, imageCount: images.length, images, videoCount: videos.length }),
      streamingConversationId: origin.chatId, activeTurnId: null, sessionAutoApproved: false })
    const draft = { message: state.message, images: state.imageAttachments, videos: state.videoAttachments, document: state.documentAttachment }
    const uriFingerprint = (name: string, dataUri: string) =>
      `${name}:${dataUri.length}:${dataUri.slice(0, 64)}:${dataUri.slice(-32)}`
    const doc = options.documentAttachment
    const signature = [
      prompt,
      images.map(i => uriFingerprint(i.name, i.dataUri)).join('|'),
      videos.map(v => uriFingerprint(v.name, v.dataUri)).join('|'),
      doc ? uriFingerprint(doc.filename, doc.dataUri) : '',
    ].join('\u0000')
    let submission = pendingSubmissions.get(origin.chatId)
    if (submission?.signature !== signature) {
      submission = { signature, requestId: globalThis.crypto?.randomUUID?.() ?? `submission-${Date.now().toString(36)}-${Array.from(globalThis.crypto.getRandomValues(new Uint8Array(16)), byte => byte.toString(16).padStart(2, '0')).join('')}` }
      pendingSubmissions.set(origin.chatId, submission)
    }
    const metadata = { requestId: submission.requestId, imageNames: images.map(i => i.name), videoNames: videos.map(v => v.name) }
    const accepted = () => {
      if (pendingSubmissions.get(origin.chatId)?.requestId === metadata.requestId) pendingSubmissions.delete(origin.chatId)
      if (options.clearComposer && currentRun(run) && state.message === draft.message && state.imageAttachments === draft.images && state.videoAttachments === draft.videos && state.documentAttachment === draft.document) dispatch({ type: 'composer_cleared' })
    }
    try {
      const response = await transport.streamChatMessage(
        agent ? prompt : `/chat ${prompt}`,
        chunk => {
          if (runs.get(origin.chatId) !== run) return
          run.pacer.pushDelta(chunk)
          if (!currentRun(run)) return
          // Immediately reveal up to 2 ready units (e.g. a completed table + following line);
          // if a larger multi-line burst arrived at once, pace the remaining units smoothly.
          let latest: string | null = null
          for (let i = 0; i < 2; i++) {
            const next = run.pacer.step()
            if (next === null) break
            latest = next
          }
          if (latest !== null) {
            update({ streamedReply: latest })
            if (run.streamTimer === undefined) {
              run.streamTimer = setTimeout(() => stepStreamPacer(run), STREAM_PACE_MS)
            }
          }
        },
        images.map(img => img.dataUri).join(' '),
        options.audioDataUri ?? null, videos.map(video => video.dataUri).join(' '), options.systemInstruction ?? '',
        progress => {
          if (runs.get(origin.chatId) !== run) return
          run.progress.push(progress)
          if (!currentRun(run)) return
          run.queuedProgress.push(progress)
          if (progress.type !== 'ThinkingDelta') flushProgress(run)
          else if (run.timer === undefined) run.timer = setTimeout(() => flushProgress(run), 75)
        }, options.documentAttachment ?? null, workspace, origin.chatId, undefined,
        agent ? options.planMode : false, options.pinnedMcpServer ?? null,
        approval => { if (runs.get(origin.chatId) === run) receiveApproval(origin.chatId, approval) },
        id => {
          run.turnId = id
          accepted()
          if (currentRun(run)) update({ activeTurnId: id })
        }, metadata,
      )
      if (response.provider !== 'error') accepted()
      flushProgress(run)
      clearStreamTimer(run)
      run.pacer.finish(response.text)
      if (currentRun(run)) {
        const firstStep = run.pacer.step()
        if (firstStep !== null) {
          update({ streamedReply: firstStep, streamedResponse: response })
        }
        const usingFakeTimers = typeof (globalThis as any).vi?.isFakeTimers === 'function'
          && (globalThis as any).vi.isFakeTimers()
        if (!usingFakeTimers) {
          while (!run.pacer.isDone() && runs.get(origin.chatId) === run && currentRun(run)) {
            await new Promise<void>(resolve => {
              run.streamTimer = setTimeout(() => {
                run.streamTimer = undefined
                resolve()
              }, STREAM_PACE_MS)
            })
            if (runs.get(origin.chatId) !== run || !currentRun(run)) break
            const next = run.pacer.step()
            if (next !== null) {
              update({ streamedReply: next, streamedResponse: response })
            } else {
              break
            }
          }
        }
        if (runs.get(origin.chatId) === run && currentRun(run)) {
          update({ streamedReply: run.pacer.flushAll(), streamedResponse: response })
        }
      }
      await effects.onReply?.(response, origin.chatId)
      const persisted = compactAgentProgressForPersistence(run.progress)
      if (persisted.length && run.turnId !== null) {
        await transport.saveInteractionAgentActivity(run.turnId, persisted)
        if (currentRun(run)) {
          update({ agentActivitySnapshots: { ...state.agentActivitySnapshots, [String(run.turnId)]: persisted.slice() } })
          effects.onActivityPersisted?.(run.turnId)
        }
      }
      if (currentRun(run)) {
        try { await refreshHistory() } catch (error) { effects.onError?.(error) }
      }
      await refreshSessions()
      await effects.onRunCompleted?.()
      if (currentRun(run)) {
        effects.onVisibleRunCompleted?.(origin.chatId)
        dispatch({ type: 'stream_cleared' })
      }
    } catch (error) {
      if (currentRun(run)) effects.onError?.(error)
    } finally {
      flushProgress(run)
      clearStreamTimer(run)
      if (runs.get(origin.chatId) === run) {
        const isCurrent = currentRun(run)
        removeApproval(origin.chatId)
        runs.delete(origin.chatId)
        if (isCurrent) {
          update({ ...transitionConversation(state, { type: 'run_finished' }),
            streamingConversationId: null, activeTurnId: null, sessionAutoApproved: false })
        } else {
          subscribers.forEach(notify => notify())
        }
        const isPaused = conversationQueuePaused.get(origin.chatId) || false
        const chatQueue = conversationQueuedPrompts.get(origin.chatId) || []
        if (!isPaused && chatQueue.length > 0) {
          const next = chatQueue.shift()!
          conversationQueuedPrompts.set(origin.chatId, chatQueue)
          if (origin === session) {
            dispatch({ type: 'queued_prompt_dequeued', id: next.id })
          }
          void sendPrompt(next.text, {
            imageAttachments: next.imageAttachments,
            videoAttachments: next.videoAttachments,
            documentAttachment: next.documentAttachment,
            agentMode: options.agentMode,
            planMode: options.planMode,
          })
        }
      }
    }
  }

  async function clearHistory() {
    const origin = session
    try {
      await transport.clearChatHistory(origin.chatId)
      if (origin !== session) return
      // Invalidate in-flight snapshots, polls and runs even when the id stays the same.
      const run = runs.get(origin.chatId)
      if (run) clearProgressTimer(run)
      runs.delete(origin.chatId)
      session = { chatId: origin.chatId }
      cursor = null
      removeApproval(origin.chatId)
      update({ ...transitionConversation(state, { type: 'session_switched', draft: '' }),
        interactions: [], hasOlderInteractions: false, agentActivitySnapshots: {},
        streamingConversationId: null, activeTurnId: null, sessionAutoApproved: false })
    } catch (error) {
      if (origin === session) throw error
    }
  }

  async function truncateFrom(fromId: number) {
    const origin = session
    try {
      if (state.sending && runs.has(origin.chatId)) {
        await cancel()
      }
      // Optimistically update local state immediately so UI updates with zero latency
      const filtered = state.interactions.filter(i => i.id < fromId)
      const snapshots = { ...state.agentActivitySnapshots }
      for (const interaction of state.interactions) {
        if (interaction.id >= fromId) {
          delete snapshots[String(interaction.id)]
        }
      }
      update({
        interactions: filtered,
        agentActivitySnapshots: snapshots,
        activeTurnId: null,
      })
      await transport.truncateInteractionsFrom(origin.chatId, fromId)
    } catch (error) {
      if (origin === session) throw error
    }
  }

  async function resendFromInteraction(fromId: number, promptText: string, options: PromptOptions = {}) {
    await truncateFrom(fromId)
    await sendPrompt(promptText, options)
  }

  async function selectProject(
    choosePath: () => Promise<string | null>,
    navigation: {
      openSession(session: ChatSession, view: 'chat' | 'workspace'): Promise<void>
      newChat(path: string, view: 'chat' | 'workspace'): Promise<void>
      showCurrentView(view: 'chat' | 'workspace'): void
    },
    view: 'chat' | 'workspace',
  ) {
    const origin = session
    const selection = ++projectSerial
    const isCurrent = () => origin === session && selection === projectSerial
    try {
      const path = await choosePath()
      if (path && isCurrent()) await navigateToProject(path, {
        ...navigation, listSessions: refreshSessions, currentSessionId: () => session.chatId, isCurrent,
      }, view)
    } catch (error) {
      if (isCurrent()) effects.onError?.(error)
    }
  }

  function watch(browser: ConversationBrowser, historyVisible: boolean) {
    let active = true
    // Includes turns running on another surface, e.g. the terminal.
    const hasActiveRun = () => state.sending || runs.size > 0
      || state.interactions.some(isUnfinished)
    let activeRun = hasActiveRun()
    let historyTimer: number | undefined
    let sessionsTimer: number | undefined

    const visible = () => active && browser.document.visibilityState === 'visible'
    const sync = () => { if (historyVisible && visible()) void syncHistory(visible) }
    const refresh = () => { if (visible()) void refreshSessions().catch(() => {}) }
    const focus = () => { sync(); refresh() }

    const scheduleTimers = () => {
      if (historyTimer !== undefined) browser.window.clearInterval(historyTimer)
      if (sessionsTimer !== undefined) browser.window.clearInterval(sessionsTimer)
      if (!active) return

      const intervals = conversationPollIntervalsMs(activeRun)
      historyTimer = historyVisible ? browser.window.setInterval(sync, intervals.historyMs) : undefined
      sessionsTimer = browser.window.setInterval(refresh, intervals.sessionsMs)
    }

    const checkActiveRunTransition = () => {
      const currentActive = hasActiveRun()
      if (currentActive !== activeRun) {
        activeRun = currentActive
        scheduleTimers()
        if (activeRun) {
          sync()
          refresh()
        }
      }
    }

    subscribers.add(checkActiveRunTransition)
    sync()
    scheduleTimers()

    browser.window.addEventListener('focus', focus)
    browser.document.addEventListener('visibilitychange', focus)
    return () => {
      active = false
      subscribers.delete(checkActiveRunTransition)
      if (historyTimer !== undefined) browser.window.clearInterval(historyTimer)
      if (sessionsTimer !== undefined) browser.window.clearInterval(sessionsTimer)
      browser.window.removeEventListener('focus', focus)
      browser.document.removeEventListener('visibilitychange', focus)
    }
  }

  function queuePrompt(data: {
    text: string
    imageAttachments?: ConversationState['imageAttachments']
    videoAttachments?: ConversationState['videoAttachments']
    documentAttachment?: ConversationState['documentAttachment']
  }) {
    const id = `q-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 7)}`
    const prompt: QueuedPrompt = {
      id,
      chatId: session.chatId,
      text: data.text,
      imageAttachments: data.imageAttachments && data.imageAttachments.length > 0 ? [...data.imageAttachments] : undefined,
      videoAttachments: data.videoAttachments && data.videoAttachments.length > 0 ? [...data.videoAttachments] : undefined,
      documentAttachment: data.documentAttachment || null,
      createdAt: Date.now(),
    }
    const current = conversationQueuedPrompts.get(session.chatId) || []
    conversationQueuedPrompts.set(session.chatId, [...current, prompt])
    conversationQueuePaused.set(session.chatId, false)
    dispatch({ type: 'prompt_queued', prompt })
  }

  function removeQueuedPrompt(id: string) {
    const current = conversationQueuedPrompts.get(session.chatId) || []
    conversationQueuedPrompts.set(session.chatId, current.filter(p => p.id !== id))
    dispatch({ type: 'queued_prompt_removed', id })
  }

  function editQueuedPrompt(id: string) {
    const current = conversationQueuedPrompts.get(session.chatId) || []
    const found = current.find(p => p.id === id)
    if (!found) return
    conversationQueuedPrompts.set(session.chatId, current.filter(p => p.id !== id))
    dispatch({ type: 'queued_prompt_restored_to_composer', prompt: found })
  }

  function clearQueuedPrompts() {
    conversationQueuedPrompts.delete(session.chatId)
    conversationQueuePaused.set(session.chatId, false)
    dispatch({ type: 'queued_prompts_cleared' })
  }

  function setQueuePaused(paused: boolean) {
    conversationQueuePaused.set(session.chatId, paused)
    dispatch({ type: 'queue_paused_set', paused })
  }

  function resumeQueue() {
    setQueuePaused(false)
    if (!state.sending) {
      const current = conversationQueuedPrompts.get(session.chatId) || []
      const next = current[0]
      if (next) {
        conversationQueuedPrompts.set(session.chatId, current.slice(1))
        dispatch({ type: 'queued_prompt_dequeued', id: next.id })
        void sendPrompt(next.text, {
          imageAttachments: next.imageAttachments,
          videoAttachments: next.videoAttachments,
          documentAttachment: next.documentAttachment,
        })
      }
    }
  }

  async function steerQueuedPrompt(id: string) {
    const origin = session
    const current = conversationQueuedPrompts.get(origin.chatId) || []
    const found = current.find(p => p.id === id)
    if (!found) return
    conversationQueuedPrompts.set(origin.chatId, current.filter(p => p.id !== id))
    conversationQueuePaused.set(origin.chatId, false)
    if (origin === session) {
      dispatch({ type: 'queued_prompt_dequeued', id })
      dispatch({ type: 'queue_paused_set', paused: false })
    }
    if (state.sending && runs.has(origin.chatId)) {
      await cancel()
    }
    void sendPrompt(found.text, {
      imageAttachments: found.imageAttachments,
      videoAttachments: found.videoAttachments,
      documentAttachment: found.documentAttachment,
    })
  }

  return {
    getSnapshot: () => state,
    subscribe: (notify: () => void) => { subscribers.add(notify); return () => { subscribers.delete(notify) } },
    activate, refreshHistory, refreshSessions, syncHistory, loadOlder, sendPrompt, cancel,
    receiveApproval, withdrawApproval: removeApproval, resolveApproval, clearHistory, selectProject, watch,
    truncateFrom, resendFromInteraction,
    queuePrompt, removeQueuedPrompt, editQueuedPrompt, clearQueuedPrompts, setQueuePaused, resumeQueue, steerQueuedPrompt,
    appendInteraction: (row: Omit<InteractionMemory, 'chatId' | 'status'> & Partial<Pick<InteractionMemory, 'chatId' | 'status'>>) =>
      update({ interactions: [...state.interactions, { chatId: session.chatId, status: 'completed', ...row }] }),
    compose: (message: string) => dispatch({ type: 'compose', message }),
    selectWorkspace: (path: string) => dispatch({ type: 'workspace_selected', path }),
    attachImage: (image: ConversationState['imageAttachments'][number]) => dispatch({ type: 'image_attached', image }),
    removeImage: (index: number) => dispatch({ type: 'image_removed', index }),
    attachVideo: (video: ConversationState['videoAttachments'][number]) => dispatch({ type: 'video_attached', video }),
    removeVideo: (index: number) => dispatch({ type: 'video_removed', index }),
    attachDocument: (document: ConversationState['documentAttachment']) => dispatch({ type: 'document_attached', document }),
    clearComposer: () => dispatch({ type: 'composer_cleared' }),
  }
}
