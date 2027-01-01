import { useId } from 'react'
import { APPROVAL_MODES, SANDBOX_AUTO_ALLOW_DESC, type ApprovalMode } from '../../constants/config'
import { useMenu } from './useMenu'
import './ChatModeSelector.css'

interface ApprovalModeSelectorProps {
  approvalMode?: ApprovalMode
  sandboxAutoAllow?: boolean
  /** Runs `/approvals <choice>`. */
  onSetApprovals: (choice: string) => void
}

const Check = () => (
  <svg className="chat-mode-option-check" width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.5" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
    <polyline points="20 6 9 17 4 12" />
  </svg>
)

/** What may run without asking. Choices apply from the next message. */
export default function ApprovalModeSelector({
  approvalMode = 'ask',
  sandboxAutoAllow = false,
  onSetApprovals,
}: ApprovalModeSelectorProps) {
  const { isOpen, setIsOpen, rootRef } = useMenu<HTMLDivElement>()
  const menuId = useId()
  const current = APPROVAL_MODES.find((mode) => mode.id === approvalMode) ?? APPROVAL_MODES[0]

  return (
    <div className="chat-mode-selector-wrap" ref={rootRef}>
      <button
        type="button"
        id="approval-mode-btn"
        className={`chat-mode-trigger is-${current.id} ${isOpen ? 'is-active' : ''}`}
        onClick={() => setIsOpen((open) => !open)}
        aria-haspopup="menu"
        aria-expanded={isOpen}
        aria-controls={menuId}
        aria-label={`Approvals: ${current.label}${sandboxAutoAllow ? ', sandbox on' : ''}`}
        title={`Approvals: ${current.desc}${sandboxAutoAllow ? '. Sandboxed commands run without asking' : ''}`}
      >
        <span className="chat-mode-icon" aria-hidden="true">
          <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.2" strokeLinecap="round" strokeLinejoin="round">
            <path d="M12 22s8-4 8-10V5l-8-3-8 3v7c0 6 8 10 8 10z" />
            {sandboxAutoAllow && <path d="M9 12l2 2 4-4" />}
          </svg>
        </span>
        <span className="chat-mode-label">{current.label}</span>
        <svg className={`chat-mode-chevron ${isOpen ? 'is-open' : ''}`} width="10" height="10" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.2" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
          <polyline points="6 9 12 15 18 9" />
        </svg>
      </button>

      {isOpen && (
        <div id={menuId} className="chat-mode-popover" role="menu">
          <div className="chat-mode-popover-header">Approvals</div>
          {APPROVAL_MODES.map((mode) => {
            const isSelected = mode.id === current.id
            return (
              <button
                key={mode.id}
                type="button"
                role="menuitemradio"
                aria-checked={isSelected}
                className={`chat-mode-option ${isSelected ? 'is-selected' : ''}`}
                onClick={() => {
                  onSetApprovals(mode.id)
                  setIsOpen(false)
                }}
              >
                <div className="chat-mode-option-text">
                  <span className="chat-mode-option-title">{mode.label}</span>
                  <span className="chat-mode-option-desc">{mode.desc}</span>
                </div>
                {isSelected && <Check />}
              </button>
            )
          })}
          <div className="chat-mode-divider" role="separator" />
          <button
            type="button"
            role="menuitemcheckbox"
            aria-checked={sandboxAutoAllow}
            className="chat-mode-option"
            onClick={() => onSetApprovals(sandboxAutoAllow ? 'sandbox off' : 'sandbox on')}
          >
            <div className="chat-mode-option-text">
              <span className="chat-mode-option-title">Don&apos;t ask in the sandbox</span>
              <span className="chat-mode-option-desc">{SANDBOX_AUTO_ALLOW_DESC}</span>
            </div>
            <span className={`chat-mode-switch ${sandboxAutoAllow ? 'is-on' : ''}`} aria-hidden="true" />
          </button>
        </div>
      )}
    </div>
  )
}
