import React, { useState, useCallback } from 'react'
import type { RunTelemetrySummary, StandardTrajectoryRun } from '../../types'
import {
  CheckCircle2,
  XCircle,
  RotateCcw,
  Download,
  Check,
} from 'lucide-react'

interface Props {
  summary: RunTelemetrySummary
  className?: string
}

function formatTokens(n: number): string {
  return n >= 1000 ? `${(n / 1000).toFixed(1)}k` : n.toString()
}

export function RunSummaryDashboard({ summary, className = '' }: Props) {
  const [exported, setExported] = useState(false)

  const handleExportTrajectory = useCallback(() => {
    try {
      const trajectoryData: StandardTrajectoryRun = summary.trajectory || {
        schemaVersion: '1.0',
        runId: summary.runId,
        chatId: 'default',
        task: summary.task || 'Agent Run',
        model: 'unknown',
        provider: 'unknown',
        startedAt: new Date(Date.now() - summary.durationSecs * 1000).toISOString(),
        completedAt: new Date().toISOString(),
        outcome: summary.outcome,
        totalSteps: summary.toolCallsCount,
        totalTokens: summary.totalTokens,
        durationSecs: summary.durationSecs,
        filesCreated: summary.filesCreated || [],
        filesModified: (summary.filesChanged || []).filter(
          (f) => !(summary.filesCreated || []).includes(f)
        ),
        trajectory: (summary.toolTimeline || []).map((item, idx) => ({
          step: item.step || idx + 1,
          timestamp: new Date().toISOString(),
          thought: '',
          action: item.action,
          input: { target: item.target },
          observation: item.success ? 'Success' : 'Failed',
          status: item.success ? 'success' : 'failed',
          durationMs: 0,
          tokens: { inputTokens: 0, generatedTokens: 0 },
        })),
      }

      const json = JSON.stringify(trajectoryData, null, 2)
      if (typeof window !== 'undefined' && typeof document !== 'undefined') {
        const blob = new Blob([json], { type: 'application/json' })
        const url = URL.createObjectURL(blob)
        const a = document.createElement('a')
        a.href = url
        a.download = `${summary.runId}-trajectory.json`
        document.body.appendChild(a)
        a.click()
        document.body.removeChild(a)
        URL.revokeObjectURL(url)
      }
      if (typeof navigator !== 'undefined' && navigator.clipboard) {
        navigator.clipboard.writeText(json).catch(() => {})
      }
      setExported(true)
      setTimeout(() => setExported(false), 2000)
    } catch (e) {
      console.error('Failed to export trajectory:', e)
    }
  }, [summary])

  const isSuccess = summary.outcome === 'SUCCESS' || summary.outcome === 'VERIFIED'
  const isCompleted = summary.outcome === 'PARTIAL' || summary.outcome === 'COMPLETED'
  const isRolledBack = summary.outcome === 'ROLLED_BACK'
  const isUnverified = summary.outcome === 'UNVERIFIED'
  const isFailed = summary.outcome === 'FAILED'

  const formattedTokens = formatTokens(summary.totalTokens)
  const cachedTokens = summary.cachedTokens ?? 0

  const createdCount = summary.filesCreated?.length ?? 0
  const changedCount = summary.filesChanged.length
  const filesText = createdCount === 0
    ? changedCount > 0 ? `${changedCount} modified` : '0 files'
    : changedCount > createdCount
      ? `${createdCount} created, ${changedCount - createdCount} modified`
      : `${createdCount} created`
  const toolsText = `${summary.toolCallsCount} ${summary.toolCallsCount === 1 ? 'tool' : 'tools'}`
    + (summary.retriesCount > 0 ? ` (${summary.retriesCount} retried)` : '')

  const badgeClass = isSuccess || isCompleted
    ? 'run-summary-badge success'
    : isRolledBack || isUnverified
      ? 'run-summary-badge rollback'
      : 'run-summary-badge failure'

  const badgeText = isSuccess
    ? (summary.outcome === 'VERIFIED' ? 'Verified' : 'Success')
    : isCompleted
      ? 'Completed'
      : isRolledBack
        ? 'Rolled Back'
        : isUnverified
          ? 'Unverified'
          : 'Failure'

  return (
    <div className={`run-summary-card ${className}`} aria-label="Run summary" title={`Run ${summary.runId}`}>
      <span className={badgeClass}>
        {(isSuccess || isCompleted) && <CheckCircle2 style={{ width: '12px', height: '12px' }} />}
        {(isRolledBack || isUnverified) && <RotateCcw style={{ width: '12px', height: '12px' }} />}
        {(!isSuccess && !isCompleted && !isRolledBack && !isUnverified) && <XCircle style={{ width: '12px', height: '12px' }} />}
        <span>{badgeText}</span>
      </span>
      <span>{toolsText}</span>
      <span>· {filesText}</span>
      <span>· Total tokens {formattedTokens}</span>
      {cachedTokens > 0 && <span>· cache {formatTokens(cachedTokens)}</span>}
      <button
        type="button"
        className="run-summary-export-btn"
        onClick={handleExportTrajectory}
        title="Export SWE-bench / Agent Protocol compliant trajectory JSON"
        aria-label="Export trajectory"
      >
        {exported ? (
          <Check style={{ width: '12px', height: '12px' }} />
        ) : (
          <Download style={{ width: '12px', height: '12px' }} />
        )}
        <span>{exported ? 'Exported!' : 'Export Trajectory'}</span>
      </button>
    </div>
  )
}
