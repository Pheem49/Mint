import { useCompanionSpeech } from './useCompanionSpeech'
import { useEffect, useRef, useState } from 'react'
import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import { getCurrentWindow } from '@tauri-apps/api/window'
import Live2DStage, { type InteractionPulse } from './Live2DStage'
import CompanionMarkdown from './CompanionMarkdown'
import { activeTurn, applyTurn, characterStatus, groupSessions, inferReplyExpression, modelExpression, handoffState, recoverHost, terminal, type Event, type Host, type Session, type Turn } from './state'

type Settings = { speechAuto: boolean; speechMuted: boolean; speechVolume: number; hostId: string; hostIdentity: string; hostPeers: string[]; chatId: string; scale: number; offsetY: number; expression: number; accessory: number; locked: boolean; guide: boolean; alwaysOnTop: boolean; normalWindow: boolean; panelOpen: boolean }
const defaults: Settings = { speechAuto: false, speechMuted: false, speechVolume: 1, hostId: '', hostIdentity: '', hostPeers: [], chatId: '', scale: 1, offsetY: 0, expression: -1, accessory: 0, locked: false, guide: false, alwaysOnTop: true, normalWindow: false, panelOpen: false }
const expressions = ['Auto', 'Default', 'Dazed', 'Dazed eyes', 'Photo', 'Poke', 'Cat filter', 'Blush', 'Angry']
const outfits = [
  { bit: 1, label: 'Apron' },
  { bit: 2, label: 'Glasses' },
  { bit: 4, label: 'Pen' },
  { bit: 16, label: 'Cat Ears' },
] as const
const areas = ['head', 'cheek', 'left hand', 'right hand', 'body', 'lower body']

export default function App() {
  const [settings, setSettings] = useState(defaults)
  const [ready, setReady] = useState(false)
  const [hosts, setHosts] = useState<Host[]>([])
  const [sessions, setSessions] = useState<Session[]>([])
  const [turns, setTurns] = useState<Turn[]>([])
  const [online, setOnline] = useState(false)
  const [disconnectNotice, setDisconnectNotice] = useState(false)
  const wasOnline = useRef(false)
  const [speechSnapshotReady, setSpeechSnapshotReady] = useState(false)
  const chatRef = useRef(''); chatRef.current = settings.chatId
  const [connectionError, setConnectionError] = useState('')
  const [error, setError] = useState('')
  const [sending, setSending] = useState(false)
  const [opening, setOpening] = useState(false)
  const [terminalFallback, setTerminalFallback] = useState(false)
  const [navigationNotice, setNavigationNotice] = useState('')
  const [settingsOpen, setSettingsOpen] = useState(false)
  const [windowSize, setWindowSize] = useState<[number, number]>([480, 800])
  const [windowSizeError, setWindowSizeError] = useState('')
  const resizeTimer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined)
  const [speechOpen, setSpeechOpen] = useState(false)
  const [actionsOpen, setActionsOpen] = useState(false)
  const [selectorOpen, setSelectorOpen] = useState(false)
  const [chatQuery, setChatQuery] = useState('')
  const [chatFilter, setChatFilter] = useState<'all' | 'general' | 'projects'>('all')
  const [visible, setVisible] = useState(true)
  const [compact, setCompact] = useState(false)
  const [resizing, setResizing] = useState(false)
  const [modelError, setModelError] = useState('')
  const [modelKey, setModelKey] = useState(0)
  const [interactionPulse, setInteractionPulse] = useState<InteractionPulse>(null)
  const [replyExpression, setReplyExpression] = useState<number | null>(null)
  const lastReactedTurnRef = useRef('')
  const [feedback, setFeedback] = useState(false)
  const hostRef = useRef(''); hostRef.current = settings.hostId
  const scrollRef = useRef<HTMLDivElement>(null)
  const current = activeTurn(turns, settings.chatId)
  const sessionExists = sessions.some(s => s.chatId === settings.chatId)
  const status = online ? sessionExists ? current?.status ?? 'idle' : 'choose conversation' : 'offline'
  const selectedHost = hosts.find(host => host.hostId === settings.hostId)
  const handoff = handoffState(online, sessionExists, selectedHost?.surface)
  const destination = selectedHost?.surface === 'desktop' ? 'Desktop' : selectedHost?.surface === 'web' ? 'Web' : selectedHost?.surface === 'tui' ? 'TUI' : ''
  const connectionLabel = online ? sessionExists ? 'Connected to Mint' : 'Connected · choose conversation' : settings.hostId ? 'Waiting for Mint' : 'Choose Mint'
  const conversationTitle = sessions.find(session => session.chatId === settings.chatId)?.title || settings.chatId
  const canSend = online && sessionExists && !sending

  const speech = useCompanionSpeech({ hostId: settings.hostId, chatId: settings.chatId, online, ready: speechSnapshotReady, turns, auto: settings.speechAuto, muted: settings.speechMuted, volume: settings.speechVolume })
  useEffect(() => { setSpeechSnapshotReady(false) }, [settings.hostId, settings.chatId])
  const canRead = online && sessionExists && selectedHost?.speech && !settings.speechMuted && turns.some(turn => turn.chatId === settings.chatId && turn.status === 'completed' && turn.text.trim())

  useEffect(() => {
    if (!online || !sessionExists || !current || !current.text) return
    const key = `${current.chatId}:${current.turnId}:${current.status}`
    if (key === lastReactedTurnRef.current) return
    if (current.status !== 'responding' && current.status !== 'completed') return
    lastReactedTurnRef.current = key
    const inferred = inferReplyExpression(current.text)
    if (inferred === null) return
    setReplyExpression(inferred)
    const timer = setTimeout(() => setReplyExpression(null), 5000)
    return () => clearTimeout(timer)
  }, [online, sessionExists, current])

  useEffect(() => {
    const disconnected = wasOnline.current && !online
    wasOnline.current = online
    setDisconnectNotice(disconnected)
    if (!disconnected) return
    const timer = setTimeout(() => setDisconnectNotice(false), 4000)
    return () => clearTimeout(timer)
  }, [online])

  useEffect(() => {
    if (!actionsOpen && !speechOpen) return
    const closeOnEscape = (event: KeyboardEvent) => {
      if (event.key === 'Escape') { setActionsOpen(false); setSpeechOpen(false) }
    }
    document.addEventListener('keydown', closeOnEscape)
    return () => document.removeEventListener('keydown', closeOnEscape)
  }, [actionsOpen, speechOpen])

  useEffect(() => {
    const handleDragStart = (e: DragEvent) => e.preventDefault()
    window.addEventListener('dragstart', handleDragStart)
    return () => window.removeEventListener('dragstart', handleDragStart)
  }, [])

  useEffect(() => {
    if (!settingsOpen) return
    let disposed = false
    invoke<[number, number]>('window_dimensions').then(size => { if (!disposed) setWindowSize(size) }).catch(reason => { if (!disposed) setWindowSizeError(String(reason)) })
    return () => { disposed = true }
  }, [settingsOpen])
  useEffect(() => () => clearTimeout(resizeTimer.current), [])
  function resizeWindow(index: number, value: number) {
    const size: [number, number] = [...windowSize]
    size[index] = value
    setWindowSize(size); setWindowSizeError('')
    clearTimeout(resizeTimer.current)
    resizeTimer.current = setTimeout(() => {
      void invoke('resize_companion', { width: size[0], height: size[1] }).catch(reason => setWindowSizeError(String(reason)))
    }, 150)
  }

  function toggleActionMenu() {
    setActionsOpen(value => !value)
  }

  function closeActionMenu() {
    setActionsOpen(false)
  }

  useEffect(() => {
    let disposed = false
    const subscriptions: Array<() => void> = []
    const initialize = async () => {
      subscriptions.push(await listen<{ hostId: string; online: boolean; message: string }>('companion-connection', ({ payload }) => {
        if (payload.hostId !== hostRef.current) return
        setSpeechSnapshotReady(false)
        setOnline(payload.online); setConnectionError(payload.message)
      }))
      subscriptions.push(await listen<Event>('companion-event', ({ payload }) => {
        if ('hostId' in payload && payload.hostId !== hostRef.current) return
        if (payload.type === 'snapshot') {
          if (payload.version !== 1) { setOnline(false); setConnectionError('Update Mint and Companion to compatible versions.'); return }
          if (payload.chatId === chatRef.current) setSpeechSnapshotReady(true)
          setSessions(payload.sessions)
          setTurns(previous => payload.turns.reduce((next, turn) => applyTurn(next, turn, payload.hostId, hostRef.current), previous))
        } else if (payload.type === 'update') {
          setTurns(previous => applyTurn(previous, payload.turn, payload.hostId, hostRef.current))
        } else if (payload.type === 'error') setError(payload.message)
      }))
      subscriptions.push(await listen<boolean>('companion-visible', ({ payload }) => setVisible(payload)))
      subscriptions.push(await listen<boolean>('companion-compact', ({ payload }) => setCompact(payload)))
      const saved = await invoke<Settings>('load_settings')
      if (!disposed) { setSettings({ ...defaults, ...saved }); setReady(true) }
      else subscriptions.splice(0).forEach(unlisten => unlisten())
    }
    initialize().catch(reason => { if (!disposed) { setError(String(reason)); setReady(true) } })
    return () => { disposed = true; subscriptions.splice(0).forEach(unlisten => unlisten()) }
  }, [])
  useEffect(() => {
    if (!ready) return
    let disposed = false
    const discover = async () => {
      try {
        const found = await invoke<Host[]>('discover_hosts')
        if (disposed) return
        setHosts(found)
        setSettings(previous => {
          const recovered = recoverHost(found, previous.hostId, previous.hostIdentity, previous.hostPeers)
          if (!recovered) return previous
          const identity = recovered.identity ?? ''
          const hostPeers = [...new Set([...previous.hostPeers, ...found.filter(h => h.hostId !== recovered.hostId).map(h => h.hostId)])].slice(-256)
          if (previous.hostId === recovered.hostId && previous.hostIdentity === identity && hostPeers.join() === previous.hostPeers.join()) return previous
          return { ...previous, hostId: recovered.hostId, hostIdentity: identity, hostPeers }
        })
      } catch (reason) { if (!disposed) setConnectionError(String(reason)) }
    }
    discover(); const timer = setInterval(discover, 5000)
    return () => { disposed = true; clearInterval(timer) }
  }, [ready])
  useEffect(() => {
    if (!ready) return
    setOnline(false); setSessions([]); setTurns([]); setError(''); setConnectionError('')
    invoke('connect_host', { hostId: settings.hostId, chatId: settings.chatId }).catch(reason => setConnectionError(String(reason)))
  }, [ready, settings.hostId])
  useEffect(() => {
    if (!online || !settings.chatId || !sessionExists) return
    invoke('send_command', { command: { type: 'subscribe', chatId: settings.chatId } }).catch(reason => setError(String(reason)))
  }, [online, settings.chatId, sessionExists])
  useEffect(() => {
    if (!settings.chatId && sessions.length === 1) setSettings(s => ({ ...s, chatId: sessions[0].chatId }))
  }, [sessions, settings.chatId])
  useEffect(() => {
    if (!ready) return
    const timer = setTimeout(() => { invoke('save_settings', { settings }).catch(reason => setError(String(reason))) }, 250)
    return () => clearTimeout(timer)
  }, [settings, ready])
  useEffect(() => {
    setFeedback(true)
    const timer = setTimeout(() => setFeedback(false), 2200)
    return () => clearTimeout(timer)
  }, [current?.turnId, current?.status])
  useEffect(() => { scrollRef.current?.scrollTo({ top: scrollRef.current.scrollHeight }) }, [turns])
  async function interact(area: string) {
    if (!canSend) return
    setInteractionPulse(prev => ({ area, seq: (prev?.seq ?? 0) + 1 }))
    speech.stop(); setSending(true); setError('')
    try {
      await invoke('send_command', { command: { type: 'interact', chatId: settings.chatId, requestId: crypto.randomUUID(), area } })
    } catch (reason) { setError(`Message could not be submitted: ${String(reason)}. It will not be retried automatically.`) }
    finally { setSending(false) }
  }
  useEffect(() => { setTerminalFallback(false); setNavigationNotice('') }, [settings.hostId, settings.chatId, online])
  const navigationTarget = useRef('')
  navigationTarget.current = `${settings.hostId}:${settings.chatId}`
  async function openConversation(newTerminal = false) {
    if (handoff === 'missing') { setSettings(s => ({ ...s, panelOpen: true })); setNavigationNotice('This conversation is unavailable. Choose another conversation.'); return }
    if (handoff !== 'ready' || opening) return
    const target = navigationTarget.current
    setOpening(true); setNavigationNotice(''); setTerminalFallback(false)
    try {
      const outcome = await invoke<'opened' | 'needs_terminal' | 'missing_session'>('open_conversation', { hostId: settings.hostId, chatId: settings.chatId, newTerminal })
      if (navigationTarget.current !== target) return
      if (outcome === 'needs_terminal') { setTerminalFallback(true); setNavigationNotice('Could not focus the original terminal. You can continue in a new terminal.'); }
      else if (outcome === 'missing_session') { setSessions(previous => previous.filter(session => session.chatId !== settings.chatId)); setSettings(s => ({ ...s, panelOpen: true })); setNavigationNotice('This conversation no longer exists. Choose another conversation.'); }
      else setNavigationNotice(newTerminal ? 'Opened the same conversation in a new terminal.' : `Opened the conversation in Mint ${destination}.`)
    } catch (reason) { if (navigationTarget.current === target) setNavigationNotice(String(reason)) }
    finally { setOpening(false) }
  }
  async function changeCompact(compact: boolean) {
    if (resizing) return
    setResizing(true)
    clearTimeout(resizeTimer.current)
    closeActionMenu()
    try {
      await invoke('set_compact', { compact })
      setCompact(compact)
      setSettingsOpen(false); setSpeechOpen(false)
    } catch (reason) {
      setError(`Could not resize Companion: ${String(reason)}`)
      setSettings(s => ({ ...s, panelOpen: true }))
    } finally { setResizing(false) }
  }
  const automaticStatus = characterStatus(feedback || !current || !terminal(current.status) ? current?.status ?? 'idle' : 'idle', online, sessionExists)
  return <>
    {compact && <main className="grid h-dvh place-items-center bg-transparent text-white">
    <button type="button" aria-label="Expand Companion" title="Expand Companion" disabled={resizing} onClick={() => { void changeCompact(false) }} className="glass-panel grid size-11 place-items-center rounded-full text-white/85 transition hover:border-white/30 hover:text-white focus-visible:outline focus-visible:outline-2 focus-visible:outline-emerald-400 disabled:opacity-50">
      <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" aria-hidden="true">
        <path d="M4 7h16M4 12h16M4 17h16" />
      </svg>
    </button>
  </main>}
  <main style={compact ? { display: 'none' } : undefined} aria-hidden={compact || undefined} className={`relative isolate flex h-dvh min-h-0 flex-col gap-3 overflow-hidden p-3 text-white sm:gap-4 sm:p-4 ${settings.normalWindow ? 'normal-window' : ''}`}>
    <header className="relative z-20 flex h-9 w-full shrink-0 items-center justify-end gap-2 opacity-80 transition-opacity duration-200 hover:opacity-100" onPointerDown={event => { if (event.button === 0 && event.target === event.currentTarget) { event.preventDefault(); try { getCurrentWindow().startDragging().catch(() => {}) } catch {} } }}>
      <div
        data-tauri-drag-region
        draggable={false}
        onDragStart={e => e.preventDefault()}
        onPointerDown={event => {
          if (event.button === 0) {
            event.preventDefault()
            try { getCurrentWindow().startDragging().catch(() => {}) } catch {}
          }
        }}
        title="Drag to move companion"
        className="glass-panel group flex h-9 items-center gap-1.5 rounded-full px-3 text-xs text-white/75 transition hover:border-white/25 hover:text-white cursor-grab active:cursor-grabbing select-none"
      >
        <svg width="10" height="12" viewBox="0 0 10 14" fill="currentColor" aria-hidden="true" className="opacity-55 transition group-hover:opacity-100 pointer-events-none">
          <circle cx="2.5" cy="2.5" r="1.2" /><circle cx="7.5" cy="2.5" r="1.2" />
          <circle cx="2.5" cy="7" r="1.2" /><circle cx="7.5" cy="7" r="1.2" />
          <circle cx="2.5" cy="11.5" r="1.2" /><circle cx="7.5" cy="11.5" r="1.2" />
        </svg>
        <span className="text-[11px] font-medium tracking-wide select-none pointer-events-none" draggable={false}>Move</span>
      </div>
      <button
        type="button"
        aria-label={settings.panelOpen ? `Close chat panel (${connectionLabel})` : `Open chat panel (${connectionLabel})`}
        aria-expanded={settings.panelOpen}
        title={`${connectionLabel} · ${settings.panelOpen ? 'Close chat' : 'Open chat'}`}
        onClick={() => setSettings(s => ({ ...s, panelOpen: !s.panelOpen }))}
        className={`glass-panel group flex h-9 items-center gap-2 rounded-full px-3 text-xs transition select-none ${
          settings.panelOpen
            ? 'border-white/30 text-white'
            : 'text-white/75 hover:border-white/25 hover:text-white'
        }`}
      >
        <span aria-hidden="true" className={`size-1.5 rounded-full ${online ? sessionExists ? 'bg-emerald-400' : 'bg-amber-300' : 'bg-slate-400'}`} />
        <span className="text-[11px] font-medium tracking-wide">Chat</span>
      </button>
      <div className="relative shrink-0">
        <button aria-label="Companion menu" aria-expanded={actionsOpen} aria-controls="companion-action-tree" title="Companion menu" onClick={toggleActionMenu} className={`glass-panel group grid size-9 place-items-center rounded-full transition duration-200 hover:border-white/25 hover:text-white ${actionsOpen ? 'z-30 border-white/30 text-white' : 'text-white/75'}`}>
          {actionsOpen ? (
            <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" aria-hidden="true">
              <path d="M18 6L6 18M6 6l12 12" />
            </svg>
          ) : (
            <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" aria-hidden="true">
              <path d="M4 7h16M4 12h16M4 17h16" />
            </svg>
          )}
        </button>
        {actionsOpen && <nav id="companion-action-tree" aria-label="Companion actions" className="glass-panel animate-enter absolute right-0 top-[calc(100%+8px)] z-30 flex w-56 flex-col gap-1 rounded-2xl p-1.5 shadow-2xl">
          <button type="button" onClick={() => { setSpeechOpen(value => !value); setSettingsOpen(false); closeActionMenu() }} className="flex w-full items-center justify-between rounded-xl px-3 py-2 text-left text-xs text-white/85 transition hover:bg-white/10 hover:text-white">
            <span>Voice controls</span>
            {speechOpen && <span className="size-1.5 rounded-full bg-emerald-400" />}
          </button>
          <button type="button" onClick={() => { setSettings(s => ({ ...s, panelOpen: !s.panelOpen })); closeActionMenu() }} className="flex w-full items-center justify-between rounded-xl px-3 py-2 text-left text-xs text-white/85 transition hover:bg-white/10 hover:text-white">
            <span>{settings.panelOpen ? 'Hide chat panel' : 'Show chat panel'}</span>
            {settings.panelOpen && <span className="size-1.5 rounded-full bg-emerald-400" />}
          </button>
          {handoff === 'ready' && (
            <button type="button" disabled={opening} onClick={() => { closeActionMenu(); setSettings(s => ({ ...s, panelOpen: true })); void openConversation() }} className="flex w-full items-center justify-between rounded-xl px-3 py-2 text-left text-xs text-emerald-300 transition hover:bg-white/10 disabled:opacity-45">
              <span>{opening ? 'Opening Mint…' : `Continue in ${destination || 'Mint'}`}</span>
              <span aria-hidden="true">↗</span>
            </button>
          )}
          <div className="my-0.5 border-t border-white/10 px-2 pt-1.5 pb-1">
            <p className="mb-1.5 text-[10px] font-medium uppercase tracking-wider text-white/45">Outfit & Props</p>
            <div className="flex flex-wrap gap-1">
              {outfits.map(({ bit, label }) => {
                const active = (settings.accessory & bit) !== 0
                return (
                  <button
                    key={bit}
                    type="button"
                    aria-pressed={active}
                    onClick={() => setSettings(s => ({ ...s, accessory: s.accessory ^ bit }))}
                    className={`rounded-lg px-2 py-1 text-[11px] transition ${
                      active
                        ? 'bg-emerald-400/20 text-emerald-200 ring-1 ring-inset ring-emerald-400/35 font-medium'
                        : 'bg-white/8 text-white/80 hover:bg-white/15 hover:text-white'
                    }`}
                  >
                    {label}
                  </button>
                )
              })}
            </div>
          </div>
          <div className="my-0.5 border-t border-white/10 px-2 pt-1.5 pb-1">
            <p className="mb-1.5 text-[10px] font-medium uppercase tracking-wider text-white/45">Interact</p>
            <div className="flex flex-wrap gap-1">
              {areas.map(area => (
                <button key={area} type="button" disabled={!canSend || settings.locked} onClick={() => { interact(area); closeActionMenu() }} className="rounded-lg bg-white/8 px-2 py-1 text-[11px] capitalize text-white/80 transition hover:bg-white/15 hover:text-white disabled:opacity-40">
                  {area}
                </button>
              ))}
            </div>
          </div>
          <div className="border-t border-white/10 pt-1">
            <button type="button" onClick={() => { setSettingsOpen(value => !value); setSpeechOpen(false); closeActionMenu() }} className="flex w-full items-center justify-between rounded-xl px-3 py-2 text-left text-xs text-white/85 transition hover:bg-white/10 hover:text-white">
              <span>Settings</span>
              {settingsOpen && <span className="size-1.5 rounded-full bg-emerald-400" />}
            </button>
            <button type="button" disabled={resizing} onClick={() => { void changeCompact(true) }} className="flex w-full items-center justify-between rounded-xl px-3 py-2 text-left text-xs text-white/85 transition hover:bg-white/10 hover:text-white disabled:opacity-40">
              <span>Collapse</span>
              <span aria-hidden="true" className="text-white/50">−</span>
            </button>
            <button type="button" onClick={() => invoke('quit_app')} className="flex w-full items-center justify-between rounded-xl px-3 py-2 text-left text-xs text-rose-300/90 transition hover:bg-rose-500/15 hover:text-rose-200">
              <span>Quit Companion</span>
              <span aria-hidden="true">×</span>
            </button>
          </div>
        </nav>}
      </div>
    </header>
    {disconnectNotice && <p role="status" className="glass-panel pointer-events-none absolute inset-x-3 top-14 z-10 rounded-xl px-3 py-2 text-center text-xs text-white/75 sm:inset-x-4">Mint disconnected · reconnecting…</p>}

    {speechOpen && <section id="companion-speech" className="glass-panel animate-enter absolute right-3 top-14 z-30 max-h-[48dvh] w-[min(320px,calc(100vw-24px))] overflow-auto rounded-2xl p-4 sm:right-4" aria-label="Companion speech">
      <div className="mb-3 flex items-center justify-between gap-3">
        <h2 className="text-sm font-semibold text-white">Voice controls</h2>
        <button type="button" aria-label="Close voice controls" title="Close voice controls" onClick={() => setSpeechOpen(false)} className="grid size-8 shrink-0 place-items-center rounded-full border border-white/15 bg-white/5 text-base text-white/75 transition hover:border-white/30 hover:bg-white/10 hover:text-white">×</button>
      </div>
      <div className="flex items-center gap-2">
        <button type="button" disabled={!canRead || speech.state !== 'idle'} onClick={speech.read} className="min-h-9 flex-1 rounded-lg bg-white/10 px-2 text-xs text-white hover:bg-white/15 disabled:opacity-40">{speech.state === 'preparing' ? 'Preparing voice…' : speech.state === 'speaking' ? 'Speaking…' : 'Read latest reply'}</button>
        <button type="button" disabled={speech.state === 'idle'} onClick={speech.stop} className="min-h-9 rounded-lg px-2 text-xs text-white/80 hover:bg-white/10 disabled:opacity-40">Stop</button>
        <button type="button" aria-pressed={settings.speechMuted} onClick={() => { speech.stop(); setSettings(s => ({ ...s, speechMuted: !s.speechMuted })) }} className="min-h-9 rounded-lg px-2 text-xs text-white/80 hover:bg-white/10">{settings.speechMuted ? 'Unmute' : 'Mute'}</button>
      </div>
      <div className="mt-3 flex flex-col gap-3 text-xs text-white/75">
        <label className="flex items-center gap-1.5"><input type="checkbox" className="accent-emerald-400" checked={settings.speechAuto} onChange={event => { if (event.target.checked) speech.unlock(); setSettings(s => ({ ...s, speechAuto: event.target.checked })) }} />Read new replies automatically</label>
        <label className="flex min-w-0 flex-1 items-center gap-1.5">Volume<input aria-label="Companion voice volume" className="min-w-0 w-full accent-emerald-400" type="range" min="0" max="1" step="0.05" value={settings.speechVolume} onChange={event => setSettings(s => ({ ...s, speechVolume: Number(event.target.value) }))} /></label>
      </div>
      {speech.notice && <p role="status" className="mt-1.5 text-[10px] leading-relaxed text-white/70">{speech.notice}</p>}
      {online && selectedHost && !selectedHost.speech && <p className="mt-1 text-[10px] text-white/55">Update Mint to enable Companion speech.</p>}
    </section>}
    <div
      data-tauri-drag-region
      className={`relative min-h-0 flex-1 ${settings.locked ? '' : 'cursor-grab active:cursor-grabbing'}`}
      onPointerDown={event => {
        if (event.button === 0 && !settings.locked) {
          const target = event.target as HTMLElement
          if (!target.closest('button, select, input, a, [role="button"]')) {
            event.preventDefault()
            try { getCurrentWindow().startDragging().catch(() => {}) } catch {}
          }
        }
      }}
    >
      <Live2DStage mouthLevel={speech.mouth} mouthActive={speech.active} key={modelKey} scale={settings.scale} offsetY={settings.offsetY} expressionIndex={modelExpression(settings.expression, automaticStatus, replyExpression)} accessoryIndex={settings.accessory} isLocked={settings.locked} isActive={visible && !compact} status={automaticStatus} interactionPulse={interactionPulse} onLoadError={setModelError} />
      {modelError && <div className="glass-panel absolute inset-x-4 top-[16%] rounded-2xl p-4 text-sm leading-relaxed text-rose-100" role="alert">The character could not load. Chat and settings are available.<button className="mt-3 block min-h-10 rounded-lg bg-white/10 px-4 py-2.5 text-sm" onClick={() => { setModelError(''); setModelKey(k => k + 1) }}>Retry character</button></div>}
    </div>

    {settingsOpen && <section className="glass-panel animate-enter absolute right-3 top-14 z-30 grid max-h-[48dvh] w-[min(320px,calc(100vw-24px))] grid-cols-2 gap-x-3 gap-y-4 overflow-auto rounded-2xl p-4 sm:right-4" aria-label="Companion settings">
      <div className="col-span-2 flex items-center justify-between gap-3">
        <h2 className="text-sm font-semibold text-white">Companion settings</h2>
        <div className="flex items-center gap-2">
          {(windowSize[0] !== 480 || windowSize[1] !== 800) && (
            <button
              type="button"
              onClick={() => {
                setWindowSize([480, 800])
                setWindowSizeError('')
                clearTimeout(resizeTimer.current)
                void invoke('resize_companion', { width: 480, height: 800 }).catch(reason => setWindowSizeError(String(reason)))
              }}
              className="rounded-lg bg-white/8 px-2 py-1 text-[10px] text-white/70 transition hover:bg-white/15 hover:text-white"
              title="Reset window to 480×800"
            >
              Reset size
            </button>
          )}
          <button type="button" aria-label="Close settings" title="Close settings" onClick={() => setSettingsOpen(false)} className="grid size-8 shrink-0 place-items-center rounded-full border border-white/15 bg-white/5 text-base text-white/75 transition hover:border-white/30 hover:bg-white/10 hover:text-white">×</button>
        </div>
      </div>

      {(['Window width', 'Window height'] as const).map((label, index) => <label key={label} className="col-span-2 flex flex-col gap-1.5 text-[11px] text-white/70">
        <span className="flex items-center justify-between"><span>{label}</span><span>{windowSize[index]} px</span></span>
        <input aria-label={label} className="accent-emerald-400" type="range" min={index === 0 ? 260 : 360} max="2000" step="10" value={windowSize[index]} onChange={event => resizeWindow(index, Number(event.target.value))} />
      </label>)}
      {windowSizeError && <p role="alert" className="col-span-2 text-xs text-rose-300">{windowSizeError}</p>}

      <div className="col-span-2 flex flex-col gap-1.5">
        <div className="flex items-center justify-between text-[11px] text-white/70">
          <span>Character size</span>
          {settings.scale !== 1 && (
            <button
              type="button"
              onClick={() => setSettings(s => ({ ...s, scale: 1 }))}
              className="text-[10px] text-white/55 hover:text-white transition"
              title="Reset size to 100%"
            >
              Reset ({Math.round(settings.scale * 100)}%)
            </button>
          )}
        </div>
        <input
          aria-label="Character size"
          className="accent-emerald-400"
          type="range"
          min="0.5"
          max="1.5"
          step="0.05"
          value={settings.scale}
          onChange={e => setSettings(s => ({ ...s, scale: +e.target.value }))}
        />
      </div>

      <div className="col-span-2 flex flex-col gap-1.5">
        <div className="flex items-center justify-between text-[11px] text-white/70">
          <span>Vertical position</span>
          {settings.offsetY !== 0 && (
            <button
              type="button"
              onClick={() => setSettings(s => ({ ...s, offsetY: 0 }))}
              className="text-[10px] text-white/55 hover:text-white transition"
              title="Reset position to center"
            >
              Reset ({settings.offsetY > 0 ? `+${Math.round(settings.offsetY * 100)}%` : `${Math.round(settings.offsetY * 100)}%`})
            </button>
          )}
        </div>
        <input
          aria-label="Vertical position"
          className="accent-emerald-400"
          type="range"
          min="-0.35"
          max="0.35"
          step="0.01"
          value={settings.offsetY}
          onChange={e => setSettings(s => ({ ...s, offsetY: +e.target.value }))}
        />
      </div>
      <label className="col-span-2 flex min-w-0 flex-col gap-1.5 text-[11px] text-white/70">Expression<select className="min-w-0 rounded-xl border border-white/15 bg-black/45 px-2.5 py-2 text-xs text-white" value={settings.expression} onChange={e => setSettings(s => ({ ...s, expression: +e.target.value }))}>{expressions.map((name, i) => <option key={name} value={i-1}>{name}</option>)}</select></label>
      <div className="col-span-2 flex flex-col gap-1.5 text-[11px] text-white/70">
        <div className="flex items-center justify-between">
          <span>Outfit & Props</span>
          {settings.accessory !== 0 && (
            <button type="button" onClick={() => setSettings(s => ({ ...s, accessory: 0 }))} className="text-[10px] text-white/55 hover:text-white transition">
              Reset
            </button>
          )}
        </div>
        <div className="flex flex-wrap gap-1.5">
          {outfits.map(({ bit, label }) => {
            const active = (settings.accessory & bit) !== 0
            return (
              <button
                key={bit}
                type="button"
                aria-pressed={active}
                onClick={() => setSettings(s => ({ ...s, accessory: s.accessory ^ bit }))}
                className={`rounded-xl px-2.5 py-1.5 text-xs transition ${
                  active
                    ? 'bg-emerald-400/20 text-emerald-200 ring-1 ring-inset ring-emerald-400/35 font-medium'
                    : 'border border-white/15 bg-black/35 text-white/75 hover:border-white/30 hover:text-white'
                }`}
              >
                {label}
              </button>
            )
          })}
        </div>
      </div>
      {([['locked', 'Lock interactions'], ['alwaysOnTop', 'Always on top'], ['normalWindow', 'Normal window']] as const).map(([key, label]) => <label key={key} className="flex items-center gap-2 text-[11px] text-white/75"><input className="accent-emerald-400" type="checkbox" checked={settings[key]} onChange={e => setSettings(s => ({ ...s, [key]: e.target.checked }))} />{label}</label>)}
    </section>}

    {settings.panelOpen && (() => {
      const showingPicker = selectorOpen || !online || !sessionExists
      const q = chatQuery.trim().toLowerCase()
      const filteredSessions = sessions.filter(s => {
        const isGeneral = !s.workspace?.trim()
        if (chatFilter === 'general' && !isGeneral) return false
        if (chatFilter === 'projects' && isGeneral) return false
        if (!q) return true
        const title = (s.title || s.chatId).toLowerCase()
        const ws = (s.workspace || '').toLowerCase()
        return title.includes(q) || ws.includes(q)
      })
      const groupedSessions = groupSessions(filteredSessions)

      return (
        <section className="glass-panel animate-enter absolute right-3 bottom-3 z-30 flex max-h-[54dvh] w-[min(360px,calc(100vw-24px))] flex-col overflow-hidden rounded-2xl p-3.5 shadow-2xl sm:right-4 sm:bottom-4" aria-label="Chat with Mint">
          <div
            data-tauri-drag-region
            onPointerDown={event => {
              if (event.button === 0 && !settings.locked) {
                const target = event.target as HTMLElement
                if (!target.closest('button, select, input, a, [role="button"]')) {
                  event.preventDefault()
                  try { getCurrentWindow().startDragging().catch(() => {}) } catch {}
                }
              }
            }}
            className={`mb-2.5 flex items-center justify-between gap-2 select-none ${settings.locked ? '' : 'cursor-grab active:cursor-grabbing'}`}
          >
            <div className="min-w-0 pointer-events-none">
              <h1 className="truncate text-[13px] font-semibold tracking-wide text-white">
                {showingPicker ? 'Conversations' : (conversationTitle || 'Mint Companion')}
              </h1>
            </div>
            <div className="flex shrink-0 items-center gap-1.5">
              <span className={`flex items-center gap-1.5 rounded-full border px-2 py-0.5 text-[10px] ${online ? 'border-emerald-400/25 bg-emerald-400/10 text-emerald-200' : 'border-white/10 bg-white/5 text-white/60'}`}>
                <span className={`size-1.5 rounded-full ${online ? 'bg-emerald-400' : 'bg-slate-400'}`} />
                {online ? (selectedHost?.name || 'Connected') : 'Offline'}
              </span>
              {online && sessionExists && (
                <button
                  type="button"
                  aria-label={showingPicker ? 'Back to messages' : 'Switch conversation'}
                  title={showingPicker ? 'Back to messages' : 'Switch conversation'}
                  onClick={() => setSelectorOpen(v => !v)}
                  className={`grid size-7 shrink-0 place-items-center rounded-full border text-xs transition ${showingPicker ? 'border-white/30 bg-white/15 text-white' : 'border-white/15 bg-white/5 text-white/70 hover:border-white/30 hover:bg-white/10 hover:text-white'}`}
                >
                  {showingPicker ? '←' : '⇅'}
                </button>
              )}
              <button type="button" aria-label="Close chat panel" title="Close chat panel" onClick={() => setSettings(s => ({ ...s, panelOpen: false }))} className="grid size-7 shrink-0 place-items-center rounded-full border border-white/15 bg-white/5 text-sm text-white/75 transition hover:border-white/30 hover:bg-white/10 hover:text-white">×</button>
            </div>
          </div>

          {showingPicker ? (
            <div className="flex min-h-0 flex-1 flex-col gap-2">
              {hosts.length > 1 && (
                <div className="flex flex-wrap gap-1">
                  {hosts.map(h => (
                    <button
                      key={h.hostId}
                      type="button"
                      onClick={() => setSettings(s => ({ ...s, hostId: h.hostId, hostIdentity: h.identity ?? '', hostPeers: hosts.filter(x => x.hostId !== h.hostId).map(x => x.hostId), chatId: '' }))}
                      className={`rounded-full px-2.5 py-1 text-[11px] transition ${settings.hostId === h.hostId ? 'bg-white/20 text-white font-medium' : 'bg-white/5 text-white/60 hover:bg-white/10 hover:text-white'}`}
                    >
                      {h.name}
                    </button>
                  ))}
                </div>
              )}

              {!online ? (
                <p className="py-5 text-center text-xs leading-relaxed text-white/60">{connectionError || 'Open Mint Desktop, CLI, or Web to connect.'}</p>
              ) : (
                <>
                  <div className="relative flex items-center">
                    <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true" className="pointer-events-none absolute left-2.5 text-white/40">
                      <circle cx="11" cy="11" r="8" />
                      <path d="m21 21-4.3-4.3" />
                    </svg>
                    <input
                      type="text"
                      value={chatQuery}
                      onChange={e => setChatQuery(e.target.value)}
                      placeholder="Search conversations…"
                      className="w-full rounded-xl border border-white/12 bg-white/[0.06] py-1.5 pr-7 pl-8 text-xs text-white placeholder:text-white/40 transition focus:border-white/25 focus:bg-white/[0.08]"
                    />
                    {chatQuery && (
                      <button
                        type="button"
                        aria-label="Clear search"
                        onClick={() => setChatQuery('')}
                        className="absolute right-2 grid size-4 place-items-center rounded-full text-xs text-white/50 hover:bg-white/10 hover:text-white"
                      >
                        ×
                      </button>
                    )}
                  </div>

                  <div className="grid grid-cols-3 gap-1 rounded-xl border border-white/10 bg-black/30 p-0.5 text-[11px]">
                    {([['all', 'All'], ['general', 'General'], ['projects', 'Projects']] as const).map(([tab, label]) => (
                      <button
                        key={tab}
                        type="button"
                        onClick={() => setChatFilter(tab)}
                        className={`rounded-lg py-1 text-center transition ${chatFilter === tab ? 'bg-white/15 text-white font-medium shadow-sm' : 'text-white/55 hover:text-white/85'}`}
                      >
                        {label}
                      </button>
                    ))}
                  </div>

                  <div className="chat-scrollbar -mx-1 min-h-0 flex-1 overflow-y-auto px-1">
                    {groupedSessions.length === 0 ? (
                      <p className="py-5 text-center text-xs text-white/50">No matching conversations</p>
                    ) : (
                      <div className="flex flex-col gap-2 pb-1">
                        {groupedSessions.map(group => {
                          const isProjectGroup = group.label.startsWith('Project')
                          return (
                            <div key={group.label}>
                              <div className="sticky top-0 z-10 flex items-center justify-between bg-[#0f1116]/95 px-2 py-1 text-[10px] font-semibold uppercase tracking-wider text-white/45 backdrop-blur-sm">
                                <span className="truncate">{group.label}</span>
                                <span className="ml-2 shrink-0 text-[9px] font-normal text-white/30">{group.sessions.length}</span>
                              </div>
                              <div className="mt-0.5 flex flex-col gap-0.5">
                                {group.sessions.map(s => {
                                  const active = s.chatId === settings.chatId
                                  return (
                                    <button
                                      key={s.chatId}
                                      type="button"
                                      onClick={() => {
                                        setSettings(prev => ({ ...prev, chatId: s.chatId }))
                                        setSelectorOpen(false)
                                        setChatQuery('')
                                      }}
                                      className={`group flex w-full items-center gap-2 rounded-xl px-2.5 py-1.5 text-left text-xs transition ${
                                        active
                                          ? 'bg-emerald-400/12 text-emerald-200 ring-1 ring-inset ring-emerald-400/25 font-medium'
                                          : 'text-white/80 hover:bg-white/[0.08] hover:text-white'
                                      }`}
                                    >
                                      {isProjectGroup ? (
                                        <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true" className={`shrink-0 ${active ? 'text-emerald-300' : 'text-white/35 group-hover:text-white/60'}`}>
                                          <path d="M22 19a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h5l2 3h9a2 2 0 0 1 2 2z" />
                                        </svg>
                                      ) : (
                                        <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true" className={`shrink-0 ${active ? 'text-emerald-300' : 'text-white/35 group-hover:text-white/60'}`}>
                                          <path d="M21 15a2 2 0 0 1-2 2H7l-4 4V5a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2z" />
                                        </svg>
                                      )}
                                      <span className="min-w-0 flex-1 truncate">{s.title || s.chatId}</span>
                                      {active && <span aria-hidden="true" className="size-1.5 shrink-0 rounded-full bg-emerald-400" />}
                                    </button>
                                  )
                                })}
                              </div>
                            </div>
                          )
                        })}
                      </div>
                    )}
                  </div>
                </>
              )}
            </div>
          ) : (
            <>
              {handoff === 'unsupported' && <p className="my-1.5 text-[11px] text-white/60">Update Mint to open conversations from Companion.</p>}
              {terminalFallback && handoff === 'ready' && <button type="button" disabled={opening} onClick={() => { void openConversation(true) }} className="mt-1.5 min-h-9 shrink-0 rounded-xl bg-white/10 px-3 py-2 text-xs text-white/85 hover:bg-white/15 disabled:opacity-50">{opening ? 'Opening Mint…' : 'Open in a new terminal'}</button>}
              {navigationNotice && <p role="status" className="my-1.5 text-[11px] text-white/75">{navigationNotice}</p>}
              <div className="chat-scrollbar my-1 min-h-0 flex-1 overflow-y-auto pr-1 text-xs leading-relaxed" ref={scrollRef} aria-live="polite">
                {turns.filter(t => t.chatId === settings.chatId && (t.text || t.prompt)).sort((a,b) => a.turnId-b.turnId).slice(-12).map(t => (
                  <article key={t.turnId} className="animate-enter py-1.5">
                    {t.prompt && (
                      <div className="mb-2 flex justify-end">
                        <p className="max-w-[88%] rounded-2xl rounded-br-sm bg-white/[0.09] px-3 py-2 text-white/90">{t.prompt}</p>
                      </div>
                    )}
                    {t.text && (
                      <div className="px-0.5">
                        <strong className="mb-0.5 block text-[9px] font-semibold uppercase tracking-[.16em] text-emerald-400">Mint</strong>
                        <CompanionMarkdown text={t.text} />
                      </div>
                    )}
                  </article>
                ))}
                {online && !turns.some(t => t.chatId === settings.chatId && t.text) && <p className="py-4 text-center text-[11px] text-white/55">Waiting for messages…</p>}
              </div>
              {current?.status === 'queued' || turns.some(t => t.chatId === settings.chatId && t.status === 'queued') ? <p role="status" className="mt-1 text-[10px] text-white/60">Your message is queued behind the current work.</p> : null}
              {error && <p className="mt-1 text-[11px] text-rose-300" role="alert">{error}</p>}
            </>
          )}
        </section>
      )
    })()}
    {!settings.locked && (
      <div
        aria-hidden="true"
        title="Drag to resize window"
        onPointerDown={event => {
          if (event.button === 0) {
            event.preventDefault()
            try { getCurrentWindow().startResizeDragging('SouthEast').catch(() => {}) } catch {}
          }
        }}
        className="absolute right-1 bottom-1 z-40 size-4 cursor-nwse-resize rounded-br-xl opacity-35 transition hover:opacity-90"
      >
        <svg viewBox="0 0 12 12" className="size-full text-white/70" fill="none" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round">
          <path d="M10 4L4 10M10 8L8 10" />
        </svg>
      </div>
    )}
  </main>
  </>
}
