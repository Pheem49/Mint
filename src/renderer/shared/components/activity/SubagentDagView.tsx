import React, { useMemo, useState } from 'react'
import type { AgentProgress } from '../../types'
import { deriveSubagentSummaries, subagentActivitiesFrom } from '../../utils/agentActivity'
import { AgentActivityTable } from './AgentActivityTable'

interface Props {
  progress: AgentProgress[]
  isLive?: boolean
}

export interface SubagentNode {
  name: string
  taskSnippet?: string
  status: 'running' | 'completed' | 'failed' | 'idle'
  currentTool?: string
  elapsedMs?: number
  summaryPreview?: string
  tools: Array<{
    action: string
    input?: any
    result?: string
    isError?: boolean
  }>
}

export function parseSubagentGraph(progress: AgentProgress[]): {
  orchestratorStatus: 'running' | 'completed' | 'idle'
  subagents: SubagentNode[]
} {
  const isWorking = (progress || []).some(
    (event) =>
      event.type === 'Thinking' ||
      event.type === 'SubagentStarted' ||
      event.type === 'ToolStart',
  )
  const subagents: SubagentNode[] = deriveSubagentSummaries(progress || []).map((s) => ({
    name: s.name,
    taskSnippet: s.taskSnippet,
    status: s.status === 'cancelled' ? 'failed' : s.status,
    currentTool: s.currentTool,
    elapsedMs: s.elapsedMs,
    summaryPreview: s.summaryPreview,
    tools: s.tools,
  }))

  return {
    orchestratorStatus: isWorking ? 'running' : 'completed',
    subagents,
  }
}

export function SubagentDagView({ progress, isLive = false }: Props) {
  const [selectedSubagent, setSelectedSubagent] = useState<string | null>(null)

  const graph = useMemo(() => parseSubagentGraph(progress), [progress])
  const activeSubagent = useMemo(() => {
    if (!selectedSubagent) return null
    return graph.subagents.find((s) => s.name === selectedSubagent) || null
  }, [graph.subagents, selectedSubagent])

  if (graph.subagents.length === 0) {
    return (
      <div style={{ padding: '24px', textAlign: 'center', color: 'var(--text-muted, #9ca3af)', fontSize: '0.85rem' }}>
        <p style={{ margin: 0, fontWeight: 500 }}>No subagents dispatched in this turn</p>
        <p style={{ margin: '6px 0 0 0', opacity: 0.7, fontSize: '0.78rem' }}>
          Subagents will appear here in an interactive DAG tree when the Main Agent invokes them via <code>dispatch_subagent</code>.
        </p>
      </div>
    )
  }

  return (
    <div className="subagent-dag-container" style={{ display: 'flex', flexDirection: 'column', gap: '16px', padding: '16px' }}>
      {/* SVG Canvas / Flow Layout */}
      <div
        style={{
          display: 'flex',
          flexDirection: 'column',
          alignItems: 'center',
          gap: '28px',
          position: 'relative',
          padding: '12px',
        }}
      >
        {/* Root Orchestrator Node */}
        <div
          style={{
            display: 'inline-flex',
            alignItems: 'center',
            gap: '10px',
            padding: '10px 18px',
            borderRadius: 'var(--radius-xl, 18px)',
            background: 'linear-gradient(135deg, var(--accent-subtle), color-mix(in srgb, var(--status-info, #3b82f6) 15%, transparent))',
            border: '1px solid var(--accent-border)',
            boxShadow: 'var(--shadow-md)',
            zIndex: 2,
          }}
        >
          <div
            style={{
              width: '32px',
              height: '32px',
              borderRadius: 'var(--radius-sm, 8px)',
              background: 'var(--accent)',
              color: 'var(--text-on-accent)',
              display: 'flex',
              alignItems: 'center',
              justifyContent: 'center',
              fontSize: '0.75rem',
              fontWeight: 700,
            }}
          >
            M
          </div>
          <div>
            <div style={{ fontWeight: 600, fontSize: '0.88rem', color: 'var(--text-primary)' }}>Main orchestrator</div>
            <div style={{ fontSize: '0.72rem', color: isLive ? 'var(--interactive-fg)' : 'var(--text-muted)', display: 'flex', alignItems: 'center', gap: '4px' }}>
              <span
                style={{
                  width: '6px',
                  height: '6px',
                  borderRadius: '50%',
                  background: isLive ? 'var(--interactive-fg)' : 'var(--text-muted)',
                  display: 'inline-block',
                }}
              />
              {isLive ? 'Active Session' : 'Completed'}
            </div>
          </div>
        </div>

        {/* Subagents Branching Grid */}
        <div
          style={{
            display: 'flex',
            flexWrap: 'wrap',
            justifyContent: 'center',
            gap: '16px',
            width: '100%',
            position: 'relative',
            zIndex: 2,
          }}
        >
          {graph.subagents.map((subagent) => {
            const isSelected = selectedSubagent === subagent.name
            const statusColor =
              subagent.status === 'running'
                ? 'var(--status-info, #3b82f6)'
                : subagent.status === 'failed'
                  ? 'var(--status-error, #ef4444)'
                  : 'var(--interactive-fg)'

            return (
              <div
                key={subagent.name}
                onClick={() => setSelectedSubagent(isSelected ? null : subagent.name)}
                style={{
                  display: 'flex',
                  flexDirection: 'column',
                  width: '260px',
                  padding: '12px',
                  borderRadius: 'var(--radius-lg, 14px)',
                  background: isSelected ? 'var(--bg-surface-raised)' : 'var(--bg-surface)',
                  border: `1px solid ${isSelected ? statusColor : 'var(--border-default)'}`,
                  cursor: 'pointer',
                  boxShadow: isSelected ? 'var(--shadow-md)' : 'var(--shadow-sm)',
                  transition: 'all 0.2s ease',
                }}
              >
                <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', marginBottom: '8px' }}>
                  <div style={{ display: 'flex', alignItems: 'center', gap: '8px' }}>
                    <span
                      style={{
                        width: '8px',
                        height: '8px',
                        borderRadius: '50%',
                        background: statusColor,
                        display: 'inline-block',
                      }}
                    />
                    <span style={{ fontWeight: 600, fontSize: '0.84rem', color: 'var(--text-primary)' }}>{subagent.name}</span>
                  </div>
                  <span
                    style={{
                      fontSize: '0.68rem',
                      fontWeight: 600,
                      padding: '2px 6px',
                      borderRadius: 'var(--radius-2xs, 4px)',
                      textTransform: 'none',
                      background: `color-mix(in srgb, ${statusColor} 15%, transparent)`,
                      color: statusColor,
                      border: `1px solid color-mix(in srgb, ${statusColor} 30%, transparent)`,
                    }}
                  >
                    {subagent.status === 'running' && subagent.currentTool
                      ? subagent.currentTool
                      : subagent.status}
                  </span>
                </div>

                {subagent.taskSnippet && (
                  <p style={{ margin: '0 0 8px 0', fontSize: '0.74rem', color: 'var(--text-secondary)', lineHeight: 1.4 }}>
                    {subagent.taskSnippet}
                  </p>
                )}

                <div
                  style={{
                    display: 'flex',
                    alignItems: 'center',
                    justifyContent: 'space-between',
                    fontSize: '0.72rem',
                    color: 'var(--text-muted)',
                    paddingTop: '6px',
                    borderTop: '1px solid var(--border-subtle)',
                  }}
                >
                  <span>{subagent.tools.length} tool {subagent.tools.length === 1 ? 'call' : 'calls'}</span>
                  <span style={{ color: isSelected ? statusColor : 'var(--text-muted)' }}>
                    {isSelected ? 'Hide Details ▲' : 'View Logs ▼'}
                  </span>
                </div>
              </div>
            )
          })}
        </div>
      </div>

      {/* Selected Subagent Tool Inspection Drawer */}
      {activeSubagent && (
        <div
          style={{
            background: 'var(--bg-surface-raised)',
            border: '1px solid var(--border-default)',
            borderRadius: 'var(--radius-lg, 14px)',
            padding: '14px',
            marginTop: '8px',
          }}
        >
          <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', marginBottom: '12px' }}>
            <div style={{ display: 'flex', alignItems: 'center', gap: '8px' }}>
              <span style={{ fontWeight: 600, fontSize: '0.86rem', color: 'var(--interactive-fg)' }}>
                Subagent Activity: {activeSubagent.name}
              </span>
              <span style={{ fontSize: '0.75rem', color: 'var(--text-muted)' }}>({activeSubagent.tools.length})</span>
            </div>
            <button
              type="button"
              onClick={() => setSelectedSubagent(null)}
              style={{
                background: 'transparent',
                border: 'none',
                color: 'var(--text-muted)',
                cursor: 'pointer',
                fontSize: '0.8rem',
              }}
            >
              Close
            </button>
          </div>

          <div style={{ maxHeight: '320px', overflowY: 'auto' }}>
            <AgentActivityTable
              activityView={subagentActivitiesFrom(progress, activeSubagent.name)}
              progress={progress}
            />
          </div>
        </div>
      )}
    </div>
  )
}
