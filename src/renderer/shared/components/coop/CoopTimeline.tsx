import React, { useEffect, useMemo, useRef, useState } from 'react'
import { ArrowUp, Square, PanelRight, ChevronLeft, Users, Radio, Crown, Pencil, Trash2, AtSign, SlidersHorizontal, Gauge } from 'lucide-react'
import type {
  CoopAgent,
  CoopDelegationTask,
  CoopMessage,
  CoopPendingApproval,
  CoopRoom,
  CoopSession,
} from '../../coop/types'
import { FormattedMessage } from '../../utils/markdown'
import { resolveAgentModelDisplay } from '../../utils/providers'
import { formatSessionDividerLabel, shouldShowSessionDivider } from '../../utils/ui'
import { AgentActivityDrawer } from '../activity/AgentActivityDrawer'
import { ApprovalCard } from '../chat/ApprovalCard'
import SlashSuggestions, { type SlashSuggestionsHandle } from '../chat/SlashSuggestions'
import ProviderBrandIcon from '../ui/ProviderBrandIcon'
import GitBranchSelector from '../workspace/GitBranchSelector'
import WorkspaceSelector from '../workspace/WorkspaceSelector'
import CoopActionMenu from './CoopActionMenu'
import CoopSessionMenu from './CoopSessionMenu'
import { CoopAgentAvatar, CoopRoomAvatar } from './CoopRoomList'

interface CoopTimelineProps {
  room: CoopRoom | null
  sessions: CoopSession[]
  activeSessionId: string | null
  agents: CoopAgent[]
  messages: CoopMessage[]
  progressByMessage: Record<number, any[]>
  delegations: CoopDelegationTask[]
  isRunning: boolean
  pendingApprovals: CoopPendingApproval[]
  recentWorkspacePaths: string[]
  fallbackWorkspacePath?: string
  settingsConfig: any
  activeProvider?: string
  inspectorOpen: boolean
  error: string | null
  onToggleInspector: () => void
  onOpenUsageAnalytics?: () => void
  onBackToList?: () => void
  onSelectWorkspace: (path?: string) => void
  onSelectSession?: (sessionId: string) => void
  onCreateSession?: () => void
  onRenameSession?: (sessionId: string, title: string) => void
  onDeleteSession?: (sessionId: string) => void
  onSendMessage: (prompt: string) => void
  onCancelRun: () => void
  onApproval: (roomId: string, token: string, approved: boolean, autoApprove?: boolean, answer?: string) => void
  onOpenDm: (agentId: string) => void
  onEditAgent?: (agent: CoopAgent) => void
  onDeleteAgent?: (agentId: string) => void
  onOpenRoomSettings?: (roomId: string) => void
  onDeleteRoom?: (roomId: string) => void
  onToggleRoutingMode?: () => void
  draftInsert?: { text: string; seq: number } | null
}

function parseSavedActivity(json?: string | null): any[] {
  if (!json) return []
  try {
    const parsed = JSON.parse(json)
    return Array.isArray(parsed) ? parsed : []
  } catch {
    return []
  }
}

export default function CoopTimeline({
  room,
  sessions,
  activeSessionId,
  agents,
  messages,
  progressByMessage,
  delegations,
  isRunning,
  pendingApprovals,
  recentWorkspacePaths,
  fallbackWorkspacePath,
  settingsConfig,
  activeProvider,
  inspectorOpen,
  error,
  onToggleInspector,
  onOpenUsageAnalytics,
  onBackToList,
  onSelectWorkspace,
  onSelectSession,
  onCreateSession,
  onRenameSession,
  onDeleteSession,
  onSendMessage,
  onCancelRun,
  onApproval,
  onOpenDm,
  onEditAgent,
  onDeleteAgent,
  onOpenRoomSettings,
  onDeleteRoom,
  onToggleRoutingMode,
  draftInsert,
}: CoopTimelineProps) {
  const [draft, setDraft] = useState('')
  const [showScrollToBottom, setShowScrollToBottom] = useState(false)
  const [activityDrawerOverrides, setActivityDrawerOverrides] = useState<
    Record<number, { open: boolean; whileStreaming: boolean }>
  >({})
  const textareaRef = useRef<HTMLTextAreaElement | null>(null)
  const suggestionsRef = useRef<SlashSuggestionsHandle | null>(null)
  const scrollContainerRef = useRef<HTMLDivElement | null>(null)
  const bottomRef = useRef<HTMLDivElement | null>(null)

  const updateScrollButtonVisibility = () => {
    const el = scrollContainerRef.current
    if (!el) {
      setShowScrollToBottom(false)
      return
    }
    const distanceFromBottom = el.scrollHeight - el.scrollTop - el.clientHeight
    setShowScrollToBottom(distanceFromBottom > 120)
  }

  const scrollToBottom = () => {
    const el = scrollContainerRef.current
    if (el) {
      el.scrollTo({ top: el.scrollHeight, behavior: 'smooth' })
    } else {
      bottomRef.current?.scrollIntoView({ behavior: 'smooth', block: 'end' })
    }
    setShowScrollToBottom(false)
  }

  const streamingContentLen = useMemo(
    () =>
      messages.reduce(
        (sum, m) => (m.status === 'streaming' ? sum + m.content.length : sum),
        0,
      ),
    [messages],
  )

  useEffect(() => {
    if (!draftInsert) return
    setDraft((prev) => (prev.trim() ? `${prev.trimEnd()} ${draftInsert.text} ` : `${draftInsert.text} `))
    textareaRef.current?.focus()
  }, [draftInsert])

  useEffect(() => {
    bottomRef.current?.scrollIntoView({ behavior: 'smooth', block: 'end' })
  }, [messages.length, pendingApprovals.length, isRunning])

  useEffect(() => {
    const el = scrollContainerRef.current
    if (!el || streamingContentLen === 0) return
    const distanceFromBottom = el.scrollHeight - el.scrollTop - el.clientHeight
    if (distanceFromBottom < 180) {
      el.scrollTop = el.scrollHeight
    }
  }, [streamingContentLen])

  useEffect(() => {
    const frameId = window.requestAnimationFrame(updateScrollButtonVisibility)
    return () => window.cancelAnimationFrame(frameId)
  }, [room?.id, activeSessionId, messages.length, streamingContentLen])

  const roomMembers = useMemo(
    () =>
      room
        ? (room.memberAgentIds.map((id) => agents.find((a) => a.id === id)).filter(Boolean) as CoopAgent[])
        : [],
    [room, agents],
  )

  const extraMentions = useMemo(() => {
    if (!room || room.kind === 'dm') return []
    return [
      {
        label: '@all',
        desc: `Ask all ${roomMembers.length} teammates in #${room.name} to respond`,
        kind: 'agent' as const,
      },
      ...roomMembers.map((a) => ({
        label: `@${a.handle}`,
        desc: `${a.name} · ${a.role}`,
        kind: 'agent' as const,
        color: a.color,
      })),
    ]
  }, [room, roomMembers])

  const handleSubmit = (e?: React.FormEvent) => {
    e?.preventDefault()
    if (!room || !draft.trim() || isRunning) return
    const text = draft.trim()
    setDraft('')
    onSendMessage(text)
  }

  const handleKeyDown = (e: React.KeyboardEvent<HTMLTextAreaElement>) => {
    if (suggestionsRef.current?.handleKeyDown(e)) return
    if (e.key === 'Enter' && !e.shiftKey && !e.nativeEvent.isComposing) {
      e.preventDefault()
      handleSubmit()
    }
  }

  if (!room) {
    return (
      <section className="coop-timeline-pane coop-timeline-empty">
        <Users size={28} />
        <h3>Select or create a Co-op room</h3>
        <p>Assign AI teammates with distinct models and roles, then give one goal to split the work.</p>
      </section>
    )
  }

  const effectiveWorkspace = room.workspacePath || fallbackWorkspacePath || ''
  const roomApprovals = pendingApprovals.filter((a) => a.roomId === room.id)
  const dmTargetAgent = room.kind === 'dm' ? roomMembers[0] ?? null : null

  return (
    <section className="coop-timeline-pane" aria-label={`Co-op room ${room.name}`}>
      <header className="coop-timeline-header">
        <div className="coop-header-left">
          {onBackToList && (
            <button
              type="button"
              className="coop-icon-btn coop-mobile-back"
              onClick={onBackToList}
              aria-label="Back to rooms"
            >
              <ChevronLeft size={16} />
            </button>
          )}
          <CoopRoomAvatar
            room={room}
            agents={agents}
            settingsConfig={settingsConfig}
            activeProvider={activeProvider}
          />
          <div className="coop-header-titles">
            <div className="coop-header-name-row">
              <span className="coop-header-name">
                {room.kind === 'channel' ? `#${room.name}` : room.name}
              </span>
              {room.kind === 'channel' && (
                <span className="coop-mode-chip" title="Room orchestration mode">
                  {room.routingMode === 'lead' ? <Crown size={11} /> : <Radio size={11} />}
                  <span>{room.routingMode === 'lead' ? 'Lead-led' : 'Broadcast'}</span>
                </span>
              )}
            </div>
            {room.topic && <span className="coop-header-topic">{room.topic}</span>}
          </div>
        </div>

        <div className="coop-header-actions">
          {onSelectSession && onCreateSession && onRenameSession && onDeleteSession && (
            <CoopSessionMenu
              sessions={sessions}
              activeSessionId={activeSessionId}
              disabled={isRunning}
              onSelectSession={onSelectSession}
              onCreateSession={onCreateSession}
              onRenameSession={onRenameSession}
              onDeleteSession={onDeleteSession}
            />
          )}
          {room.kind === 'channel' && onOpenRoomSettings && onDeleteRoom && (
            <CoopActionMenu
              ariaLabel={`Actions for #${room.name}`}
              alwaysVisible
              className="coop-header-dots"
              items={[
                ...(onOpenUsageAnalytics
                  ? [
                      {
                        id: 'usage',
                        label: 'Usage & Quota Analytics',
                        icon: <Gauge size={13} />,
                        onSelect: onOpenUsageAnalytics,
                      },
                    ]
                  : []),
                {
                  id: 'settings',
                  label: 'Room Settings',
                  icon: <SlidersHorizontal size={13} />,
                  onSelect: () => onOpenRoomSettings(room.id),
                },
                {
                  id: 'delete',
                  label: 'Delete Channel',
                  confirmLabel: `Confirm delete #${room.name}`,
                  icon: <Trash2 size={13} />,
                  danger: true,
                  onSelect: () => onDeleteRoom(room.id),
                },
              ]}
            />
          )}
          {dmTargetAgent && onEditAgent && onDeleteAgent && (
            <CoopActionMenu
              ariaLabel={`Actions for ${dmTargetAgent.name}`}
              alwaysVisible
              className="coop-header-dots"
              items={[
                ...(onOpenUsageAnalytics
                  ? [
                      {
                        id: 'usage',
                        label: 'Usage & Quota Analytics',
                        icon: <Gauge size={13} />,
                        onSelect: onOpenUsageAnalytics,
                      },
                    ]
                  : []),
                {
                  id: 'edit',
                  label: 'Edit Agent',
                  icon: <Pencil size={13} />,
                  onSelect: () => onEditAgent(dmTargetAgent),
                },
                {
                  id: 'delete',
                  label: 'Delete Agent',
                  confirmLabel: `Confirm delete @${dmTargetAgent.handle}`,
                  icon: <Trash2 size={13} />,
                  danger: true,
                  onSelect: () => onDeleteAgent(dmTargetAgent.id),
                },
              ]}
            />
          )}
          <button
            type="button"
            className={`coop-icon-btn ${inspectorOpen ? 'is-active' : ''}`}
            onClick={onToggleInspector}
            title={inspectorOpen ? 'Hide room inspector' : 'Show room inspector'}
            aria-label="Toggle room inspector"
          >
            <PanelRight size={15} />
          </button>
        </div>
      </header>

      {delegations.length > 0 && (
        <div className="coop-delegation-strip" aria-label="Active team assignments">
          {delegations.map((task) => (
            <span key={task.id} className={`coop-delegation-pill status-${task.status}`}>
              <span className="coop-delegation-dot" />
              <strong>@{task.agentHandle}</strong>
              <span className="coop-delegation-text">{task.instruction}</span>
            </span>
          ))}
        </div>
      )}

      <div
        className="coop-messages-scroll"
        ref={scrollContainerRef}
        onScroll={updateScrollButtonVisibility}
      >
        {messages.length === 0 ? (
          <div className="coop-welcome-card">
            <CoopRoomAvatar
            room={room}
            agents={agents}
            settingsConfig={settingsConfig}
            activeProvider={activeProvider}
          />
            <h3>
              {room.kind === 'channel'
                ? `Welcome to #${room.name}`
                : `Direct message with ${room.name}`}
            </h3>
            <p>
              {room.kind === 'channel'
                ? room.routingMode === 'lead'
                  ? 'Send one brief — your Team Lead will split tasks across the team and everyone will report back here.'
                  : 'Send a message — relevant teammates will jump in automatically, or tag @handle / @all.'
                : 'Chat directly 1-on-1 with this agent using its dedicated model, persona, and tools.'}
            </p>
            {room.kind === 'channel' && roomMembers.length > 0 && (
              <div className="coop-welcome-roster">
                {roomMembers.map((a) => {
                  const resolved = resolveAgentModelDisplay(a, settingsConfig, activeProvider)
                  return (
                    <button
                      key={a.id}
                      type="button"
                      className="coop-welcome-member"
                      title={`${a.name} · ${resolved.providerWithAuth} · ${resolved.displayModel}${resolved.thinkingEnabled ? ` · ${resolved.effortLabel}` : ''}`}
                      onClick={() => setDraft((prev) => `${prev ? `${prev.trimEnd()} ` : ''}@${a.handle} `)}
                    >
                      <ProviderBrandIcon
                        provider={resolved.provider}
                        model={resolved.model}
                        customProviders={settingsConfig?.customProviders}
                        size={13}
                      />
                      <span>@{a.handle}</span>
                      <span className="coop-role-pill">{a.role}</span>
                      <span className="coop-welcome-model">{resolved.displayModel}</span>
                    </button>
                  )
                })}
              </div>
            )}
          </div>
        ) : (
          messages.map((msg, index) => {
            const divider =
              index > 0 &&
              shouldShowSessionDivider(messages[index - 1].createdAt, msg.createdAt) ? (
                <div className="system-event-divider">
                  <div className="system-event-line" />
                  <div className="system-event-pill">
                    <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2">
                      <circle cx="12" cy="12" r="9" />
                      <polyline points="12 7 12 12 15.5 14" />
                    </svg>
                    <span>{formatSessionDividerLabel(msg.createdAt)}</span>
                  </div>
                  <div className="system-event-line" />
                </div>
              ) : null

            if (msg.senderKind === 'user') {
              return (
                <React.Fragment key={msg.id}>
                  {divider}
                  <div className="coop-msg-row is-user">
                    <div className="coop-user-bubble">
                      <FormattedMessage text={msg.content} />
                    </div>
                  </div>
                </React.Fragment>
              )
            }

            const liveProgress = progressByMessage[msg.id]
            const activity =
              liveProgress && liveProgress.length > 0
                ? liveProgress
                : parseSavedActivity(msg.agentActivityJson)
            const msgAgent = msg.agentId ? agents.find((a) => a.id === msg.agentId) : undefined
            const msgResolved = resolveAgentModelDisplay(
              {
                provider: msg.provider || msgAgent?.provider,
                model: msg.model || msgAgent?.model,
              },
              settingsConfig,
              activeProvider,
            )

            const isStreaming = msg.status === 'streaming'
            const drawerOverride = activityDrawerOverrides[msg.id]
            const isDrawerOpen =
              drawerOverride && drawerOverride.whileStreaming === isStreaming
                ? drawerOverride.open
                : isStreaming

            return (
              <React.Fragment key={msg.id}>
                {divider}
                <div className="coop-msg-row is-agent">
                <button
                  type="button"
                  className="coop-msg-avatar-btn"
                  onClick={() => msg.agentId && onOpenDm(msg.agentId)}
                  title={msg.agentName ? `DM ${msg.agentName}` : undefined}
                >
                  <CoopAgentAvatar
                    provider={msgResolved.provider}
                    model={msgResolved.model}
                    settingsConfig={settingsConfig}
                    activeProvider={activeProvider}
                    size="md"
                  />
                </button>
                <div className="coop-agent-col">
                  <div className="coop-agent-meta">
                    <span
                      className="coop-agent-name"
                      style={{ color: msgResolved.identity.color || msg.agentColor || 'var(--text-primary)' }}
                    >
                      {msg.agentName || msgResolved.identity.name}
                    </span>
                    {msg.agentRole && <span className="coop-role-pill">{msg.agentRole}</span>}
                    {(msgResolved.model || msgResolved.provider) && (
                      <span
                        className="coop-model-meta"
                        title={`${msgResolved.providerWithAuth} · ${msgResolved.model || msgResolved.displayModel}${msgResolved.thinkingEnabled ? ` · ${msgResolved.effortLabel}` : ''}`}
                      >
                        <ProviderBrandIcon
                          provider={msgResolved.provider}
                          model={msgResolved.model}
                          customProviders={settingsConfig?.customProviders}
                          size={12}
                          className="coop-inline-brand-icon"
                        />
                        <span>{msgResolved.displayModel}</span>
                        {msgResolved.thinkingEnabled && (
                          <span className="coop-effort-chip">{msgResolved.effortLabel}</span>
                        )}
                      </span>
                    )}
                    {msg.status === 'streaming' && (
                      <span className="coop-status-live">Working…</span>
                    )}
                    {msg.status === 'failed' && (
                      <span className="coop-status-err">Failed</span>
                    )}
                  </div>

                  {activity.length > 0 && (
                    <div className="coop-activity-wrap">
                      <AgentActivityDrawer
                        id={`coop-msg-${msg.id}`}
                        progress={activity}
                        isOpen={isDrawerOpen}
                        onToggle={() =>
                          setActivityDrawerOverrides((prev) => ({
                            ...prev,
                            [msg.id]: { open: !isDrawerOpen, whileStreaming: isStreaming },
                          }))
                        }
                        historical={!isStreaming}
                        workspacePath={effectiveWorkspace || undefined}
                      />
                    </div>
                  )}

                  <div className="coop-agent-bubble">
                    {msg.content ? (
                      <FormattedMessage text={msg.content} />
                    ) : msg.status === 'streaming' ? (
                      <span className="coop-typing-placeholder">Thinking &amp; running tools…</span>
                    ) : null}
                  </div>
                </div>
              </div>
              </React.Fragment>
            )
          })
        )}

        {roomApprovals.map((item) => (
          <div key={item.token} className="coop-approval-wrap">
            <div className="coop-approval-agent-label">
              Approval requested by <strong>{item.agentName}</strong>
            </div>
            <ApprovalCard
              pendingApproval={item}
              onApproval={(approved, autoApprove, answer) =>
                onApproval(item.roomId, item.token, approved, autoApprove, answer)
              }
            />
          </div>
        ))}

        {error && <div className="coop-error-banner">{error}</div>}
        {showScrollToBottom && (
          <button
            type="button"
            className="scroll-to-bottom-btn"
            onClick={scrollToBottom}
            title="Scroll to latest message"
            aria-label="Scroll to latest message"
          >
            <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.4" strokeLinecap="round" strokeLinejoin="round">
              <path d="M12 5v14"></path>
              <path d="M6 13l6 6 6-6"></path>
            </svg>
          </button>
        )}
        <div ref={bottomRef} />
      </div>

      <form className="coop-composer-wrap" onSubmit={handleSubmit}>
        <div className="coop-composer-box">
          <div className="coop-composer-context">
            <WorkspaceSelector
              currentPath={effectiveWorkspace}
              recentPaths={recentWorkspacePaths}
              onSelectWorkspace={onSelectWorkspace}
              placement="above"
            />
            {effectiveWorkspace && (
              <GitBranchSelector
                workspacePath={effectiveWorkspace}
                disabled={isRunning}
              />
            )}
          </div>

          <div className="coop-composer-body">
            <SlashSuggestions
              ref={suggestionsRef}
              message={draft}
              onComplete={setDraft}
              extraMentions={extraMentions}
              modes={['at']}
              anchorRef={textareaRef}
            />
            <textarea
              ref={textareaRef}
              className="coop-composer-input"
              rows={1}
              placeholder={
                room.kind === 'channel'
                  ? `Message #${room.name}… (use @handle or @all)`
                  : `Message ${room.name}…`
              }
              value={draft}
              onChange={(e) => setDraft(e.target.value)}
              onKeyDown={handleKeyDown}
            />
          </div>

          <div className="coop-composer-footer">
            <div className="coop-composer-tools">
              {room.kind === 'channel' ? (
                <>
                  <button
                    type="button"
                    className="coop-composer-pill"
                    onClick={onToggleRoutingMode}
                    disabled={isRunning || !onToggleRoutingMode}
                    title={
                      room.routingMode === 'lead'
                        ? 'Lead-led mode — click to switch to Broadcast'
                        : 'Broadcast mode — click to switch to Lead-led'
                    }
                  >
                    {room.routingMode === 'lead' ? <Crown size={12} /> : <Radio size={12} />}
                    <span>{room.routingMode === 'lead' ? 'Lead-led' : 'Broadcast'}</span>
                  </button>
                  <button
                    type="button"
                    className="coop-composer-pill"
                    onClick={() => {
                      setDraft((prev) => `${prev ? `${prev.trimEnd()} ` : ''}@`)
                      textareaRef.current?.focus()
                    }}
                    title="Mention a teammate (@handle or @all)"
                  >
                    <AtSign size={12} />
                    <span>Mention</span>
                  </button>
                </>
              ) : dmTargetAgent ? (
                (() => {
                  const dmResolved = resolveAgentModelDisplay(
                    dmTargetAgent,
                    settingsConfig,
                    activeProvider,
                  )
                  return (
                    <span
                      className="coop-composer-dm-model"
                      title={`${dmResolved.providerWithAuth} · ${dmResolved.model || dmResolved.displayModel}`}
                    >
                      <ProviderBrandIcon
                        provider={dmResolved.provider}
                        model={dmResolved.model}
                        customProviders={settingsConfig?.customProviders}
                        size={13}
                      />
                      <span>{dmResolved.displayModel}</span>
                      {dmResolved.thinkingEnabled && (
                        <span className="coop-effort-chip">{dmResolved.effortLabel}</span>
                      )}
                    </span>
                  )
                })()
              ) : null}
            </div>

            {isRunning ? (
              <button
                type="button"
                className="coop-send-btn is-stop"
                onClick={onCancelRun}
                title="Stop all running agents"
                aria-label="Stop running agents"
              >
                <Square size={13} fill="currentColor" />
              </button>
            ) : (
              <button
                type="submit"
                className="coop-send-btn"
                disabled={!draft.trim()}
                title="Send to Co-op room"
                aria-label="Send message"
              >
                <ArrowUp size={15} />
              </button>
            )}
          </div>
        </div>
      </form>
    </section>
  )
}
