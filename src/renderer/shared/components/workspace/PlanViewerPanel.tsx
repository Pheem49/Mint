import React, { memo, useState } from 'react'
import { Check, Copy, FileText } from 'lucide-react'
import { FormattedMessage } from '../../utils/markdown'

export type PlanSurfaceStatus = 'pending' | 'approved' | 'rejected'

export interface PlanViewerPanelProps {
  title: string
  plan: string
  status?: PlanSurfaceStatus
}

const STATUS_LABELS: Record<PlanSurfaceStatus, string> = {
  pending: 'Pending review',
  approved: 'Proceeded',
  rejected: 'Revision requested',
}

export const PlanViewerPanel = memo(function PlanViewerPanel({
  title,
  plan,
  status = 'approved',
}: PlanViewerPanelProps) {
  const [copied, setCopied] = useState(false)

  const handleCopy = () => {
    if (!plan) return
    navigator.clipboard?.writeText(plan).then(() => {
      setCopied(true)
      window.setTimeout(() => setCopied(false), 1600)
    }).catch(() => {})
  }

  return (
    <div className="plan-viewer-panel">
      <div className="plan-viewer-header">
        <div className="plan-viewer-title-group">
          <FileText size={15} className="plan-viewer-icon" aria-hidden="true" />
          <span className="plan-viewer-title" title={title}>{title}</span>
          <span className={`plan-viewer-status is-${status}`}>
            {STATUS_LABELS[status]}
          </span>
        </div>
        <button
          type="button"
          className="plan-viewer-copy-btn"
          onClick={handleCopy}
          title="Copy plan Markdown"
        >
          {copied ? <Check size={13} aria-hidden="true" /> : <Copy size={13} aria-hidden="true" />}
          <span>{copied ? 'Copied' : 'Copy'}</span>
        </button>
      </div>
      <div className="plan-viewer-body">
        <FormattedMessage text={plan.trim()} />
      </div>
    </div>
  )
})

export default PlanViewerPanel
