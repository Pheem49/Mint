import React, { useEffect, useMemo, useState } from 'react'
import {
  ArrowUp,
  Check,
  ChevronDown,
  ChevronRight,
  CircleDot,
  Loader2,
  Network,
  Square,
  X,
  XCircle,
} from 'lucide-react'
import type { AgentProgress } from '../../types'
import type { ArtifactFile } from '../../utils/artifacts'
import type {
  SubagentSessionDetail,
  SubagentSessionSnapshot,
} from '../../subagents/types'
import {
  deriveSubagentSummaries,
  subagentActivitiesFrom,
} from '../../utils/agentActivity'
import { renderFormattedMessage } from '../../utils/markdown'
import { AgentActivityTable } from './AgentActivityTable'
import { SubagentDagView } from './SubagentDagView'

export interface SubagentInspectorPanelProps {
  progress: AgentProgress[]
  subagentName: string
  initialMode?: 'timeline' | 'dag'
  onSelectSubagent?: (subagentName: string) => void
  onClose: () => void
  chatId?: string
  workspacePath?: string
  onReferenceFile?: (filePath: string) => void
  onOpenArtifact?: (artifact: ArtifactFile) => void
  liveSessions?: SubagentSessionSnapshot[]
  liveDetailsById?: Record<string, SubagentSessionDetail>
  onStopSubagent?: (subagentId: string) => Promise<void> | void
  onSendSubagentMessage?: (subagentId: string, message: string) => Promise<void> | void
}

export function SubagentInspectorPanel({
  progress,
  subagentName,
  initialMode = 'timeline',
  onSelectSubagent,
  onClose,
  chatId,
  workspacePath,
  onReferenceFile,
  onOpenArtifact,
  liveSessions = [],
  liveDetailsById = {},
  onStopSubagent,
  onSendSubagentMessage,
}: SubagentInspectorPanelProps) {
  const summaries = useMemo(() => {
    const derived = deriveSubagentSummaries(progress)
    const byName = new Map(derived.map((s) => [s.name, { ...s }]))
    for (const live of liveSessions) {
      const existing = byName.get(live.label)
      if (existing) {
        existing.subagentId = live.subagentId
        existing.background = live.background
        existing.status = live.status
        existing.elapsedMs = live.elapsedMs
        existing.steps = Math.max(existing.steps ?? 0, live.steps)
        if (live.summaryPreview) existing.summaryPreview = live.summaryPreview
        if (!existing.profile && live.profile) existing.profile = live.profile
        if (!existing.task && live.task) existing.task = live.task
      } else {
        byName.set(live.label, {
          name: live.label,
          subagentId: live.subagentId,
          background: live.background,
          profile: live.profile,
          task: live.task,
          taskSnippet: live.task.length > 80 ? `${live.task.slice(0, 77)}...` : live.task,
          status: live.status,
          elapsedMs: live.elapsedMs,
          steps: live.steps,
          summaryPreview: live.summaryPreview || undefined,
          toolCount: 0,
          tools: [],
        })
      }
    }
    return Array.from(byName.values())
  }, [progress, liveSessions])

  const activeSummary = useMemo(
    () =>
      summaries.find((s) => s.name === subagentName || s.subagentId === subagentName) ||
      summaries[0],
    [summaries, subagentName],
  )
  const effectiveName = activeSummary?.name || subagentName
  const activeSubagentId = activeSummary?.subagentId
  const liveDetail = activeSubagentId ? liveDetailsById[activeSubagentId] : undefined

  const effectiveProgress = useMemo(() => {
    if (liveDetail && liveDetail.progress.length > 0) {
      return liveDetail.progress
    }
    return progress
  }, [liveDetail, progress])

  const activityView = useMemo(
    () => subagentActivitiesFrom(effectiveProgress, effectiveName),
    [effectiveProgress, effectiveName],
  )

  const [parentMsgOpen, setParentMsgOpen] = useState(false)
  const [activityOpen, setActivityOpen] = useState(true)
  const [showDag, setShowDag] = useState(initialMode === 'dag')
  const [draft, setDraft] = useState('')
  const [sendingMsg, setSendingMsg] = useState(false)
  const [stopping, setStopping] = useState(false)

  useEffect(() => {
    setShowDag(initialMode === 'dag')
  }, [initialMode, subagentName])

  const isRunning = (liveDetail?.status ?? activeSummary?.status) === 'running'
  const isFailed = (liveDetail?.status ?? activeSummary?.status) === 'failed'
  const isCancelled = (liveDetail?.status ?? activeSummary?.status) === 'cancelled'
  const rawElapsed = liveDetail?.elapsedMs ?? activeSummary?.elapsedMs
  const elapsedSecs =
    typeof rawElapsed === 'number' && rawElapsed > 0
      ? `${Math.max(1, Math.round(rawElapsed / 1000))}s`
      : null

  const stepHeadline = useMemo(() => {
    const task = liveDetail?.task || activeSummary?.task
    if (task) {
      const firstLine = task
        .split('\n')
        .map((l) => l.replace(/^[#*\-\s]+/, '').trim())
        .find((l) => l.length > 0 && !l.toLowerCase().startsWith('you are '))
      if (firstLine) {
        return firstLine.length > 95 ? `${firstLine.slice(0, 95)}…` : firstLine
      }
    }
    return activityView.naturalSummary || `Inspecting ${effectiveName}`
  }, [liveDetail?.task, activeSummary?.task, activityView.naturalSummary, effectiveName])

  const followUpMessages = useMemo(() => {
    const all = liveDetail?.messages ?? []
    // First parent message is already shown in the collapsible "Message from Parent Agent >" header.
    if (all.length > 0 && all[0].role === 'parent') {
      return all.slice(1)
    }
    return all
  }, [liveDetail?.messages])

  const handleSubmitMessage = async (e?: React.FormEvent) => {
    e?.preventDefault()
    if (!activeSubagentId || !onSendSubagentMessage || !draft.trim() || sendingMsg) return
    const text = draft.trim()
    setDraft('')
    setSendingMsg(true)
    try {
      await onSendSubagentMessage(activeSubagentId, text)
    } finally {
      setSendingMsg(false)
    }
  }

  const handleStop = async () => {
    if (!activeSubagentId || !onStopSubagent || stopping) return
    setStopping(true)
    try {
      await onStopSubagent(activeSubagentId)
    } finally {
      setStopping(false)
    }
  }

  const canMessage = Boolean(activeSubagentId && onSendSubagentMessage)
  const canStop = Boolean(isRunning && activeSubagentId && onStopSubagent)

  return (
    <div className="subagent-inspector-panel" data-testid="subagent-inspector-panel">
      {/* Top Header Bar */}
      <div className="subagent-inspector-header">
        <div className="subagent-inspector-header-title-wrap">
          <CircleDot size={15} className="subagent-inspector-header-icon" aria-hidden="true" />
          <span className="subagent-inspector-header-title" title={effectiveName}>
            {effectiveName}
          </span>
          <span
            className={`subagent-inspector-status-pill is-${liveDetail?.status || activeSummary?.status || 'running'}`}
          >
            {isRunning ? (
              <>
                <Loader2 size={11} className="subagent-inspector-spin" />
                <span>Working</span>
              </>
            ) : isFailed ? (
              <>
                <XCircle size={11} />
                <span>Failed{elapsedSecs ? ` · ${elapsedSecs}` : ''}</span>
              </>
            ) : isCancelled ? (
              <>
                <XCircle size={11} />
                <span>Stopped{elapsedSecs ? ` · ${elapsedSecs}` : ''}</span>
              </>
            ) : (
              <>
                <Check size={11} />
                <span>Completed{elapsedSecs ? ` · ${elapsedSecs}` : ''}</span>
              </>
            )}
          </span>
        </div>

        <div className="subagent-inspector-header-actions">
          {canStop && (
            <button
              type="button"
              className="subagent-inspector-stop-pill"
              onClick={() => void handleStop()}
              disabled={stopping}
              title="Stop only this subagent"
              aria-label={`Stop ${effectiveName}`}
            >
              <Square size={10} fill="currentColor" />
              <span>{stopping ? 'Stopping…' : 'Stop'}</span>
            </button>
          )}
          {summaries.length > 0 && (
            <button
              type="button"
              className={`subagent-inspector-action-btn ${showDag ? 'is-active' : ''}`}
              onClick={() => setShowDag((prev) => !prev)}
              title={showDag ? 'Show Activity Timeline' : 'Show Subagent Graph (DAG)'}
            >
              <Network size={13} />
              <span>{showDag ? 'Timeline' : 'Graph'}</span>
            </button>
          )}
          <button
            type="button"
            className="subagent-inspector-close-btn"
            onClick={onClose}
            title="Close Subagent Inspector"
            aria-label="Close Subagent Inspector"
          >
            <X size={16} />
          </button>
        </div>
      </div>

      {/* Sibling Subagent Switcher Tabs */}
      {summaries.length > 1 && (
        <div className="subagent-inspector-tabs" role="tablist">
          {summaries.map((s) => {
            const selected = s.name === effectiveName
            return (
              <button
                key={s.subagentId || s.name}
                type="button"
                role="tab"
                aria-selected={selected}
                className={`subagent-inspector-tab ${selected ? 'is-active' : ''}`}
                onClick={() => {
                  setShowDag(false)
                  onSelectSubagent?.(s.name)
                }}
              >
                {s.status === 'running' ? (
                  <Loader2 size={12} className="subagent-inspector-spin" />
                ) : s.status === 'failed' || s.status === 'cancelled' ? (
                  <XCircle size={12} className="subagent-inspector-tab-error" />
                ) : (
                  <Check size={12} className="subagent-inspector-tab-check" />
                )}
                <span className="subagent-inspector-tab-label">{s.name}</span>
              </button>
            )
          })}
        </div>
      )}

      {/* Main Scrollable Body */}
      <div className="subagent-inspector-body">
        {showDag ? (
          <div className="subagent-inspector-dag-wrap">
            <SubagentDagView progress={progress} isLive={isRunning} />
          </div>
        ) : (
          <>
            {/* 1. Collapsible "Message from Parent Agent >" */}
            {(liveDetail?.task || activeSummary?.task) && (
              <div className="subagent-parent-msg-section">
                <button
                  type="button"
                  className={`subagent-parent-msg-toggle ${parentMsgOpen ? 'is-open' : ''}`}
                  onClick={() => setParentMsgOpen((prev) => !prev)}
                  aria-expanded={parentMsgOpen}
                >
                  <span className="subagent-parent-msg-label">Message from Parent Agent</span>
                  <ChevronRight
                    size={13}
                    className={`subagent-parent-msg-chevron ${parentMsgOpen ? 'is-open' : ''}`}
                    aria-hidden="true"
                  />
                </button>
                {parentMsgOpen && (
                  <div className="subagent-parent-msg-content">
                    {renderFormattedMessage(liveDetail?.task || activeSummary?.task || '') ??
                      (liveDetail?.task || activeSummary?.task)}
                  </div>
                )}
              </div>
            )}

            {/* 2. Semantic Activity Timeline (includes live Thinking for Ns + tool calls!) */}
            <div className="subagent-activity-section">
              <button
                type="button"
                className="subagent-activity-step-header"
                onClick={() => setActivityOpen((prev) => !prev)}
                aria-expanded={activityOpen}
              >
                <span className="subagent-activity-step-title">{stepHeadline}</span>
                <ChevronDown
                  size={14}
                  className={`subagent-activity-step-chevron ${activityOpen ? 'is-open' : ''}`}
                  aria-hidden="true"
                />
              </button>

              {activityOpen && (
                <div className="subagent-activity-timeline-wrap">
                  {activityView.items.length > 0 ||
                  (activityView.timeline && activityView.timeline.length > 0) ? (
                    <AgentActivityTable
                      activityView={activityView}
                      progress={effectiveProgress}
                      chatId={chatId}
                      workspacePath={workspacePath}
                      onReferenceFile={onReferenceFile}
                      onOpenArtifact={onOpenArtifact}
                    />
                  ) : (
                    <div className="subagent-activity-empty">
                      {isRunning
                        ? 'Initializing subagent context and tools…'
                        : 'No tool calls recorded for this subagent.'}
                    </div>
                  )}
                </div>
              )}
            </div>

            {/* 3. Follow-up & steering message thread (when live subagent session exists) */}
            {followUpMessages.length > 0 && (
              <div className="subagent-inspector-messages">
                {followUpMessages.map((msg) => (
                  <div
                    key={msg.id}
                    className={`subagent-inspector-msg is-${msg.role}`}
                  >
                    <div className="subagent-inspector-msg-head">
                      <span>
                        {msg.role === 'user'
                          ? 'You'
                          : msg.role === 'parent'
                          ? 'Parent Agent'
                          : effectiveName}
                      </span>
                      {msg.queued && (
                        <span className="subagent-inspector-queued-badge">Queued</span>
                      )}
                    </div>
                    <div className="subagent-inspector-msg-body">
                      {renderFormattedMessage(msg.content) ?? msg.content}
                    </div>
                  </div>
                ))}
              </div>
            )}

            {/* 4. Live "Working" Row OR Final Subagent Report */}
            {isRunning ? (
              <div className="subagent-working-footer" data-testid="subagent-working-footer">
                <Loader2 size={14} className="subagent-working-spinner" aria-hidden="true" />
                <span className="subagent-working-text">
                  {liveDetail?.queuedCount
                    ? `Working · ${liveDetail.queuedCount} queued follow-up`
                    : 'Working'}
                </span>
              </div>
            ) : (
              followUpMessages.length === 0 &&
              activeSummary?.summaryPreview && (
                <div className="subagent-final-output-card">
                  <div className="subagent-final-output-header">
                    <span>Subagent Response</span>
                    {typeof activeSummary.steps === 'number' && activeSummary.steps > 0 && (
                      <span className="subagent-final-output-meta">
                        {activeSummary.steps} {activeSummary.steps === 1 ? 'step' : 'steps'}
                        {elapsedSecs ? ` · ${elapsedSecs}` : ''}
                      </span>
                    )}
                  </div>
                  <div className="subagent-final-output-body">
                    {renderFormattedMessage(activeSummary.summaryPreview) ??
                      activeSummary.summaryPreview}
                  </div>
                </div>
              )
            )}
          </>
        )}
      </div>

      {/* Bottom Interactive Composer: Message subagent / Stop individual subagent */}
      {(canMessage || canStop) && (
        <form className="subagent-inspector-composer" onSubmit={handleSubmitMessage}>
          <textarea
            className="subagent-inspector-input"
            rows={1}
            value={draft}
            disabled={!canMessage || sendingMsg}
            placeholder={
              isRunning
                ? 'Steer or queue a follow-up for this subagent…'
                : 'Message subagent to continue…'
            }
            onChange={(e) => setDraft(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === 'Enter' && !e.shiftKey && !e.nativeEvent.isComposing) {
                e.preventDefault()
                void handleSubmitMessage()
              }
            }}
          />
          <div className="subagent-inspector-composer-bar">
            <span className="subagent-inspector-profile-chip">
              {liveDetail?.profile || activeSummary?.profile || 'subagent'}
            </span>
            <div className="subagent-inspector-composer-actions">
              {canStop && (
                <button
                  type="button"
                  className="subagent-inspector-stop-btn"
                  onClick={() => void handleStop()}
                  disabled={stopping}
                  title="Stop only this subagent"
                  aria-label="Stop subagent"
                >
                  <Square size={11} fill="currentColor" />
                </button>
              )}
              {canMessage && (
                <button
                  type="submit"
                  className="subagent-inspector-send-btn"
                  disabled={!draft.trim() || sendingMsg}
                  title={isRunning ? 'Queue steering message' : 'Send message to subagent'}
                  aria-label="Send message to subagent"
                >
                  <ArrowUp size={13} />
                </button>
              )}
            </div>
          </div>
        </form>
      )}
    </div>
  )
}
