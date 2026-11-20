import React, { useMemo } from 'react'
import { Check, ChevronRight, Loader2, Network, XCircle } from 'lucide-react'
import type { AgentProgress } from '../../types'
import { deriveSubagentSummaries } from '../../utils/agentActivity'

export interface SubagentStatusStripProps {
  progress: AgentProgress[]
  activeSubagentName?: string | null
  onSelectSubagent?: (subagentName: string) => void
  onOpenDetails?: () => void
}

export function SubagentStatusStrip({
  progress,
  activeSubagentName,
  onSelectSubagent,
  onOpenDetails,
}: SubagentStatusStripProps) {
  const subagents = useMemo(() => deriveSubagentSummaries(progress), [progress])

  if (!subagents || subagents.length === 0) {
    return null
  }

  const runningCount = subagents.filter((s) => s.status === 'running').length
  const completedCount = subagents.filter((s) => s.status === 'completed').length
  const failedCount = subagents.filter((s) => s.status === 'failed').length
  const anyRunning = runningCount > 0

  const topStatusText = anyRunning
    ? `${runningCount} ${runningCount === 1 ? 'subagent' : 'subagents'} running`
    : failedCount > 0
      ? `${completedCount} completed, ${failedCount} failed`
      : `${subagents.length} ${subagents.length === 1 ? 'subagent' : 'subagents'} completed`

  return (
    <div className="subagent-inline-container" data-testid="subagent-status-strip">
      <div className="subagent-inline-top-bar">
        <div className="subagent-inline-top-status">
          {anyRunning ? (
            <Loader2 size={14} className="subagent-inline-top-spinner" aria-hidden="true" />
          ) : failedCount > 0 ? (
            <XCircle size={14} className="subagent-inline-top-error" aria-hidden="true" />
          ) : (
            <Check size={14} className="subagent-inline-top-check" aria-hidden="true" />
          )}
          <span className="subagent-inline-top-text">{topStatusText}</span>
        </div>

        {onOpenDetails && (
          <button
            type="button"
            className="subagent-inline-dag-btn"
            onClick={(e) => {
              e.stopPropagation()
              onOpenDetails()
            }}
            title="Open Subagent Graph (DAG)"
          >
            <Network size={12} aria-hidden="true" />
            <span>Graph</span>
          </button>
        )}
      </div>

      <div className="subagent-inline-card">
        <div className="subagent-inline-card-header">Subagents</div>
        <div className="subagent-inline-list" role="list">
          {subagents.map((agent) => {
            const isRunning = agent.status === 'running'
            const isFailed = agent.status === 'failed'
            const isSelected = activeSubagentName === agent.name
            const isClickable = Boolean(onSelectSubagent || onOpenDetails)

            return (
              <div
                key={agent.name}
                role={isClickable ? 'button' : 'listitem'}
                tabIndex={isClickable ? 0 : undefined}
                className={`subagent-inline-row ${agent.status} ${isSelected ? 'is-selected' : ''} ${isClickable ? 'is-clickable' : ''}`}
                data-testid={`subagent-status-row-${agent.name}`}
                onClick={(e) => {
                  e.stopPropagation()
                  if (onSelectSubagent) {
                    onSelectSubagent(agent.name)
                  } else if (onOpenDetails) {
                    onOpenDetails()
                  }
                }}
                onKeyDown={(e) => {
                  if ((e.key === 'Enter' || e.key === ' ') && (onSelectSubagent || onOpenDetails)) {
                    e.preventDefault()
                    e.stopPropagation()
                    if (onSelectSubagent) {
                      onSelectSubagent(agent.name)
                    } else if (onOpenDetails) {
                      onOpenDetails()
                    }
                  }
                }}
                title={`Inspect ${agent.name}`}
              >
                <div className="subagent-inline-row-left">
                  {isRunning ? (
                    <Loader2 size={14} className="subagent-inline-row-spinner" aria-hidden="true" />
                  ) : isFailed ? (
                    <XCircle size={14} className="subagent-inline-row-error" aria-hidden="true" />
                  ) : (
                    <Check size={14} className="subagent-inline-row-check" aria-hidden="true" />
                  )}
                  <span className="subagent-inline-row-name">{agent.name}</span>
                </div>

                <div className="subagent-inline-row-right">
                  {agent.currentActivityLabel && isRunning && (
                    <span className="subagent-inline-row-activity">
                      {agent.currentActivityLabel}
                    </span>
                  )}
                  {!isRunning && typeof agent.elapsedMs === 'number' && (
                    <span className="subagent-inline-row-elapsed">
                      {Math.max(1, Math.round(agent.elapsedMs / 1000))}s
                    </span>
                  )}
                  {isClickable && (
                    <ChevronRight size={13} className="subagent-inline-row-chevron" aria-hidden="true" />
                  )}
                </div>
              </div>
            )
          })}
        </div>
      </div>
    </div>
  )
}
