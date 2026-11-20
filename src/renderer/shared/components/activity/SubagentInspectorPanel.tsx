import React, { useEffect, useMemo, useState } from 'react'
import {
  Check,
  ChevronDown,
  ChevronRight,
  CircleDot,
  Loader2,
  Network,
  X,
  XCircle,
} from 'lucide-react'
import type { AgentProgress } from '../../types'
import type { ArtifactFile } from '../../utils/artifacts'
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
}: SubagentInspectorPanelProps) {
  const summaries = useMemo(() => deriveSubagentSummaries(progress), [progress])
  const activeSummary = useMemo(
    () => summaries.find((s) => s.name === subagentName) || summaries[0],
    [summaries, subagentName],
  )
  const effectiveName = activeSummary?.name || subagentName

  const activityView = useMemo(
    () => subagentActivitiesFrom(progress, effectiveName),
    [progress, effectiveName],
  )

  const [parentMsgOpen, setParentMsgOpen] = useState(false)
  const [activityOpen, setActivityOpen] = useState(true)
  const [showDag, setShowDag] = useState(initialMode === 'dag')

  useEffect(() => {
    setShowDag(initialMode === 'dag')
  }, [initialMode, subagentName])

  const isRunning = activeSummary?.status === 'running'
  const isFailed = activeSummary?.status === 'failed'
  const elapsedSecs =
    typeof activeSummary?.elapsedMs === 'number'
      ? `${Math.max(1, Math.round(activeSummary.elapsedMs / 1000))}s`
      : null

  const stepHeadline = useMemo(() => {
    if (activeSummary?.task) {
      const firstLine = activeSummary.task
        .split('\n')
        .map((l) => l.replace(/^[#*\-\s]+/, '').trim())
        .find((l) => l.length > 0 && !l.toLowerCase().startsWith('you are '))
      if (firstLine) {
        return firstLine.length > 95 ? `${firstLine.slice(0, 95)}…` : firstLine
      }
    }
    return activityView.naturalSummary || `Inspecting ${effectiveName}`
  }, [activeSummary?.task, activityView.naturalSummary, effectiveName])

  return (
    <div className="subagent-inspector-panel" data-testid="subagent-inspector-panel">
      {/* Top Header Bar */}
      <div className="subagent-inspector-header">
        <div className="subagent-inspector-header-title-wrap">
          <CircleDot size={15} className="subagent-inspector-header-icon" aria-hidden="true" />
          <span className="subagent-inspector-header-title" title={effectiveName}>
            {effectiveName}
          </span>
          <span className={`subagent-inspector-status-pill is-${activeSummary?.status || 'running'}`}>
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
            ) : (
              <>
                <Check size={11} />
                <span>Completed{elapsedSecs ? ` · ${elapsedSecs}` : ''}</span>
              </>
            )}
          </span>
        </div>

        <div className="subagent-inspector-header-actions">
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

      {/* Sibling Subagent Switcher Tabs (when turn has > 1 subagent) */}
      {summaries.length > 1 && (
        <div className="subagent-inspector-tabs" role="tablist">
          {summaries.map((s) => {
            const selected = s.name === effectiveName
            return (
              <button
                key={s.name}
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
                ) : s.status === 'failed' ? (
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
            {activeSummary?.task && (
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
                    {renderFormattedMessage(activeSummary.task) ?? activeSummary.task}
                  </div>
                )}
              </div>
            )}

            {/* 2. Semantic Activity Timeline */}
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
                      progress={progress}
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

            {/* 3. Live "Working" Row OR Final Subagent Report */}
            {isRunning ? (
              <div className="subagent-working-footer" data-testid="subagent-working-footer">
                <Loader2 size={14} className="subagent-working-spinner" aria-hidden="true" />
                <span className="subagent-working-text">Working</span>
              </div>
            ) : (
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
    </div>
  )
}
