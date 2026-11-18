import { Check, X } from 'lucide-react'
import { computeLineDiff, type CanvasEditProposal } from '../../utils/canvasState'

interface CanvasDiffViewProps {
  proposal: CanvasEditProposal
  onAccept: () => void
  onReject: () => void
}

export function CanvasDiffView({ proposal, onAccept, onReject }: CanvasDiffViewProps) {
  const diffLines = computeLineDiff(proposal.originalText, proposal.proposedText)

  return (
    <div className="canvas-diff-view" role="region" aria-label="Proposed canvas edit">
      <div className="canvas-diff-header">
        <div className="canvas-diff-meta">
          <strong>Proposed Edit</strong>
          <span>
            Lines {proposal.startLine}–{proposal.endLine} · {proposal.instruction}
          </span>
        </div>
        <div className="canvas-diff-actions">
          <button type="button" className="canvas-diff-accept" onClick={onAccept}>
            <Check size={13} aria-hidden="true" />
            Accept
          </button>
          <button type="button" className="canvas-diff-reject" onClick={onReject}>
            <X size={13} aria-hidden="true" />
            Reject
          </button>
        </div>
      </div>
      <div className="canvas-diff-body">
        {diffLines.map((line, idx) => (
          <div key={idx} className={`canvas-diff-line ${line.type}`}>
            <span className="canvas-diff-gutter">
              {line.type === 'add' ? '+' : line.type === 'remove' ? '-' : ' '}
            </span>
            <pre>{line.text || ' '}</pre>
          </div>
        ))}
      </div>
    </div>
  )
}
