import { useState } from 'react'
import { Sparkles, Wand2, X } from 'lucide-react'

interface CanvasSelectionBarProps {
  startLine: number
  endLine: number
  selectedText: string
  disabled?: boolean
  onRunInstruction: (instruction: string) => void
  onDismiss: () => void
}

const QUICK_ACTIONS = [
  { label: 'Fix bugs', instruction: 'Fix any bugs or edge cases in this selection.' },
  { label: 'Error handling', instruction: 'Add proper error handling to this selection.' },
  { label: 'Shorter', instruction: 'Make this selection more concise without losing clarity.' },
  { label: 'Add comments', instruction: 'Add concise comments explaining why this code works.' },
]

export function CanvasSelectionBar({
  startLine,
  endLine,
  selectedText,
  disabled,
  onRunInstruction,
  onDismiss,
}: CanvasSelectionBarProps) {
  const [customPrompt, setCustomPrompt] = useState('')
  if (!selectedText.trim()) return null

  const rangeLabel = startLine === endLine ? `Line ${startLine}` : `Lines ${startLine}–${endLine}`

  return (
    <div className="canvas-selection-bar" role="region" aria-label="Canvas selection actions">
      <div className="canvas-selection-header">
        <span className="canvas-selection-badge">
          <Sparkles size={12} aria-hidden="true" />
          {rangeLabel}
        </span>
        <div className="canvas-quick-actions">
          {QUICK_ACTIONS.map((action) => (
            <button
              key={action.label}
              type="button"
              className="canvas-quick-btn"
              disabled={disabled}
              onClick={() => onRunInstruction(action.instruction)}
            >
              {action.label}
            </button>
          ))}
        </div>
        <button
          type="button"
          className="canvas-selection-close"
          aria-label="Clear selection bar"
          onClick={onDismiss}
        >
          <X size={13} aria-hidden="true" />
        </button>
      </div>
      <form
        className="canvas-selection-form"
        onSubmit={(e) => {
          e.preventDefault()
          const trimmed = customPrompt.trim()
          if (!trimmed || disabled) return
          onRunInstruction(trimmed)
          setCustomPrompt('')
        }}
      >
        <input
          type="text"
          value={customPrompt}
          onChange={(e) => setCustomPrompt(e.target.value)}
          placeholder={`Ask Mint to edit ${rangeLabel.toLowerCase()}…`}
          aria-label="Custom edit instruction"
          disabled={disabled}
        />
        <button type="submit" disabled={disabled || !customPrompt.trim()}>
          <Wand2 size={13} aria-hidden="true" />
          Apply
        </button>
      </form>
    </div>
  )
}
