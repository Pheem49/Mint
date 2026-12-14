import React, { useEffect, useMemo, useRef, useState } from 'react'
import { ArrowUp, Square, PanelRight, ChevronLeft, Users, Radio, Crown } from 'lucide-react'
import type {
  CoopAgent,
  CoopDelegationTask,
  CoopMessage,
  CoopPendingApproval,
  CoopRoom,
} from '../../coop/types'
import { FormattedMessage } from '../../utils/markdown'
import { AgentActivityDrawer } from '../activity/AgentActivityDrawer'
import { ApprovalCard } from '../chat/ApprovalCard'
import SlashSuggestions, { type SlashSuggestionsHandle } from '../chat/SlashSuggestions'
import WorkspaceSelector from '../workspace/WorkspaceSelector'
import { CoopRoomAvatar } from './CoopRoomList'

interface CoopTimelineProps {
  room: CoopRoom | null
  agents: CoopAgent[]
  messages: CoopMessage[]
  progressByMessage: Record<number, any[]>
  delegations: CoopDelegationTask[]
  isRunning: boolean
  pendingApprovals: CoopPendingApproval[]
  recentWorkspacePaths: string[]
  fallbackWorkspacePath?: string
  inspectorOpen: boolean
  error: string | null
  onToggleInspector: () => void
  onBackToList?: () => void
  onSelectWorkspace: (path?: string) => void
  onSendMessage: (prompt: string) => void
  onCancelRun: () => void
  onApproval: (roomId: string, token: string, approved: boolean, autoApprove?: boolean, answer?: string) => void
  onOpenDm: (agentId: string) => void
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
  agents,
  messages,
  progressByMessage,
  delegations,
  isRunning,
  pendingApprovals,
  recentWorkspacePaths,
  fallbackWorkspacePath,
  inspectorOpen,
  error,
  onToggleInspector,
  onBackToList,
  onSelectWorkspace,
  onSendMessage,
  onCancelRun,
  onApproval,
  onOpenDm,
  draftInsert,
}: CoopTimelineProps) {
  const [draft, setDraft] = useState('')
  const textareaRef = useRef<HTMLTextAreaElement | null>(null)
  const suggestionsRef = useRef<SlashSuggestionsHandle | null>(null)
  const scrollContainerRef = useRef<HTMLDivElement | null>(null)
  const bottomRef = useRef<HTMLDivElement | null>(null)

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
          <CoopRoomAvatar room={room} agents={agents} />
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
          <div className="coop-workspace-wrap">
            <WorkspaceSelector
              currentPath={effectiveWorkspace}
              recentPaths={recentWorkspacePaths}
              onSelectWorkspace={onSelectWorkspace}
              placement="below"
            />
          </div>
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

      <div className="coop-messages-scroll" ref={scrollContainerRef}>
        {messages.length === 0 ? (
          <div className="coop-welcome-card">
            <CoopRoomAvatar room={room} agents={agents} />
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
                {roomMembers.map((a) => (
                  <button
                    key={a.id}
                    type="button"
                    className="coop-welcome-member"
                    onClick={() => setDraft((prev) => `${prev ? `${prev.trimEnd()} ` : ''}@${a.handle} `)}
                  >
                    <span className="coop-dot" style={{ background: a.color }} />
                    <span>@{a.handle}</span>
                    <span className="coop-role-pill">{a.role}</span>
                  </button>
                ))}
              </div>
            )}
          </div>
        ) : (
          messages.map((msg) => {
            if (msg.senderKind === 'user') {
              return (
                <div key={msg.id} className="coop-msg-row is-user">
                  <div className="coop-user-bubble">
                    <FormattedMessage text={msg.content} />
                  </div>
                </div>
              )
            }

            const liveProgress = progressByMessage[msg.id]
            const activity =
              liveProgress && liveProgress.length > 0
                ? liveProgress
                : parseSavedActivity(msg.agentActivityJson)

            return (
              <div key={msg.id} className="coop-msg-row is-agent">
                <button
                  type="button"
                  className="coop-avatar coop-avatar-single coop-msg-avatar"
                  style={{ background: msg.agentColor || '#10b981' }}
                  onClick={() => msg.agentId && onOpenDm(msg.agentId)}
                  title={msg.agentName ? `DM ${msg.agentName}` : undefined}
                >
                  {msg.agentAvatar || msg.agentName?.slice(0, 1) || '✦'}
                </button>
                <div className="coop-agent-col">
                  <div className="coop-agent-meta">
                    <span
                      className="coop-agent-name"
                      style={{ color: msg.agentColor || 'var(--text-primary)' }}
                    >
                      {msg.agentName || 'Agent'}
                    </span>
                    {msg.agentRole && <span className="coop-role-pill">{msg.agentRole}</span>}
                    {msg.model && <span className="coop-model-meta">{msg.model}</span>}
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
                        historical={msg.status !== 'streaming'}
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
        <div ref={bottomRef} />
      </div>

      <form className="coop-composer-wrap" onSubmit={handleSubmit}>
        <div className="coop-composer-box">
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
      </form>
    </section>
  )
}
