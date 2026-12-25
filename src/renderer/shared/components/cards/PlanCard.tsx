import React, { memo, useMemo, useState } from 'react'
import { CheckCircle2, ChevronDown, ChevronUp, Clock, ExternalLink, FileText } from 'lucide-react'
import { FormattedMessage } from '../../utils/markdown'
import { extractPlanDocument } from '../../utils/planDocument'
import type { ToolSurface } from '../workspace/ToolSurfacePage'
import type { PlanSurfaceStatus } from '../workspace/PlanViewerPanel'

export interface PlanCardProps {
  plan: string
  status?: PlanSurfaceStatus
  onOpenPlan?: (surface: Extract<ToolSurface, { kind: 'plan' }>) => void
}

export const PlanCard = memo(function PlanCard({ plan, status = 'approved', onOpenPlan }: PlanCardProps) {
  const [expandedInline, setExpandedInline] = useState(false)
  const doc = useMemo(() => extractPlanDocument(plan), [plan])

  if (!doc.body) return null

  const openSidePanel = () => {
    if (onOpenPlan) {
      onOpenPlan({
        id: 'plan:active',
        kind: 'plan',
        title: doc.title,
        plan: doc.body,
        status,
      })
    } else {
      setExpandedInline((prev) => !prev)
    }
  }

  return (
    <div className="plan-card-stack">
      <div className="action-card approval-card plan-inline-card plan-compact-card">
        <div
          className="plan-compact-clickable"
          role="button"
          tabIndex={0}
          onClick={openSidePanel}
          onKeyDown={(e) => {
            if (e.key === 'Enter' || e.key === ' ') {
              e.preventDefault()
              openSidePanel()
            }
          }}
        >
          <div className="plan-compact-header">
            <div className="plan-compact-title-row">
              <FileText size={14} className="plan-compact-icon" aria-hidden="true" />
              <span className="plan-compact-title">{doc.title}</span>
            </div>
            <div className="plan-compact-header-actions">
              <span className="approval-badge-chip plan">Plan</span>
              {onOpenPlan ? (
                <span className="plan-open-panel-hint">
                  <ExternalLink size={12} aria-hidden="true" />
                  <span>Open</span>
                </span>
              ) : (
                <span className="plan-open-panel-hint">
                  {expandedInline ? <ChevronUp size={13} aria-hidden="true" /> : <ChevronDown size={13} aria-hidden="true" />}
                </span>
              )}
            </div>
          </div>
          {doc.summary && (
            <p className="plan-compact-summary">{doc.summary}</p>
          )}
        </div>

        {expandedInline && (
          <div className="approval-content-box plan-review-content plan-compact-expanded">
            <FormattedMessage text={doc.body} />
          </div>
        )}
      </div>

      <div className={`plan-proceeded-pill is-${status}`} role="status">
        {status === 'approved' ? (
          <CheckCircle2 size={14} className="plan-proceeded-icon" aria-hidden="true" />
        ) : (
          <Clock size={14} className="plan-proceeded-doc-icon" aria-hidden="true" />
        )}
        <span>{status === 'approved' ? 'Proceeded with' : 'Plan kept for review:'}</span>
        <FileText size={13} className="plan-proceeded-doc-icon" aria-hidden="true" />
        <button
          type="button"
          className="plan-proceeded-link"
          onClick={openSidePanel}
        >
          {doc.title}
        </button>
      </div>
    </div>
  )
})

export default PlanCard
