/**
 * shared/components/ApprovalCard.tsx
 * Claude Desktop styled interactive Choice Cards for tool & action approvals.
 * Shared by both Desktop and Web ChatPanel — do NOT duplicate this.
 */
import React, { lazy, Suspense, useState, useEffect, useMemo } from 'react'
import { ChevronDown, ChevronUp, ExternalLink, FileText } from 'lucide-react'
import { renderApprovalDetails, renderDiff } from '../../utils/approval'
import { FormattedMessage } from '../../utils/markdown'
import { extractPlanDocument } from '../../utils/planDocument'
import type { ToolSurface } from '../workspace/ToolSurfacePage'

const DiffReviewModal = lazy(() =>
  import('./DiffReviewModal').then((m) => ({ default: m.DiffReviewModal })),
)

// Sent back as the answer; `mint_core::approval_policy` works out the rule itself.
const REMEMBER_SESSION = '__remember_session__'
const REMEMBER_PROJECT = '__remember_project__'

interface RememberOption {
  label: string
  project: boolean
}

interface Props {
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  pendingApproval: any
  onApproval: (approved: boolean, autoApproveSession?: boolean, answer?: string) => void
  onOpenPlan?: (surface: Extract<ToolSurface, { kind: 'plan' }>) => void
  key?: any
}

interface AskUserOption {
  label: string
  description?: string
  recommended?: boolean
}

interface AskUserQuestion {
  question: string
  options?: AskUserOption[]
  header?: string
  multiSelect?: boolean
}

interface WizardDraft {
  selected: string[]
  customText: string
}

function formatWizardAnswer(q: AskUserQuestion, draft?: WizardDraft): string | null {
  if (!draft) return null
  const custom = draft.customText.trim()
  const opts = Array.isArray(q.options) ? q.options : []
  if (opts.length === 0) return custom || null
  if (q.multiSelect) {
    const joined = draft.selected.join(', ')
    if (!custom) return joined || null
    return joined ? `${joined} — ${custom}` : custom
  }
  if (custom) return custom
  return draft.selected[0] || null
}

export function ApprovalCard({ pendingApproval, onApproval, onOpenPlan }: Props) {
  const [askAnswer, setAskAnswer] = useState('')
  const [selectedOptions, setSelectedOptions] = useState<Set<string>>(new Set())
  const [showInlinePlan, setShowInlinePlan] = useState(() => !onOpenPlan)
  const [wizardTab, setWizardTab] = useState(0)
  const [wizardDrafts, setWizardDrafts] = useState<Record<number, WizardDraft>>({})
  const [showDiffModal, setShowDiffModal] = useState(false)
  const [revisingPlan, setRevisingPlan] = useState(false)
  const [planFeedback, setPlanFeedback] = useState('')

  useEffect(() => {
    setRevisingPlan(false)
    setPlanFeedback('')
    setAskAnswer('')
    setSelectedOptions(new Set())
    setWizardTab(0)
    setWizardDrafts({})
  }, [pendingApproval?.token])

  const details = renderApprovalDetails(pendingApproval.approval)
  const writeFile = pendingApproval.approval?.WriteFile
  const applyPatch = pendingApproval.approval?.ApplyPatch
  const skillWrite = pendingApproval.approval?.SkillWrite
  const runShell = pendingApproval.approval?.RunShell
  const targetFilePath = skillWrite?.path || writeFile?.path || applyPatch?.path || 'Code Change'
  const diffText = skillWrite?.diff || writeFile?.diff || applyPatch?.diff
  const isAskUser = !!pendingApproval.approval?.AskUser
  const isExitPlan = !!pendingApproval.approval?.ExitPlanMode
  const isEnterPlan = !!pendingApproval.approval?.EnterPlanMode
  const mcpTool = pendingApproval.approval?.McpTool
  const MCP_ALLOW_ALL_SENTINEL = '__mcp_allow_all__'
  const wizardQuestions: AskUserQuestion[] = Array.isArray(pendingApproval.approval?.AskUser?.questions)
    ? pendingApproval.approval.AskUser.questions
    : []
  const isWizard = isAskUser && wizardQuestions.length > 1
  const reviewTabIndex = wizardQuestions.length
  const isReviewTab = isWizard && wizardTab === reviewTabIndex
  const activeWizardQuestion = isWizard && !isReviewTab ? wizardQuestions[wizardTab] : undefined
  const activeWizardDraft: WizardDraft = wizardDrafts[wizardTab] ?? { selected: [], customText: '' }

  const askOptions: AskUserOption[] = isWizard
    ? (Array.isArray(activeWizardQuestion?.options) ? activeWizardQuestion.options : [])
    : Array.isArray(pendingApproval.approval?.AskUser?.options)
      ? pendingApproval.approval.AskUser.options
      : []
  const isMultiSelect = isWizard
    ? !!activeWizardQuestion?.multiSelect
    : !!pendingApproval.approval?.AskUser?.multiSelect
  const askHeader: string | undefined = isWizard
    ? (isReviewTab ? 'Review & Submit' : (activeWizardQuestion?.header || `Question ${wizardTab + 1}/${wizardQuestions.length}`))
    : (pendingApproval.approval?.AskUser?.header || undefined)

  const updateWizardDraft = (tab: number, updater: (prev: WizardDraft) => WizardDraft) => {
    setWizardDrafts((prev) => ({
      ...prev,
      [tab]: updater(prev[tab] ?? { selected: [], customText: '' }),
    }))
  }

  const submitWizardAnswers = () => {
    const pairs = wizardQuestions.map((q, idx) => ({
      question: q.question,
      answer: formatWizardAnswer(q, wizardDrafts[idx]) || 'Declined',
    }))
    const anyAnswered = wizardQuestions.some((q, idx) => !!formatWizardAnswer(q, wizardDrafts[idx]))
    if (!anyAnswered) {
      onApproval(false)
      return
    }
    onApproval(true, false, JSON.stringify(pairs))
  }

  const buildMultiSelectAnswer = () => {
    const joined = Array.from(selectedOptions).join(', ')
    const freeText = askAnswer.trim()
    if (!freeText) return joined
    return joined ? `${joined} — ${freeText}` : freeText
  }

  const toggleOption = (label: string) => {
    setSelectedOptions((prev) => {
      const next = new Set(prev)
      if (next.has(label)) next.delete(label)
      else next.add(label)
      return next
    })
  }

  // Get badge label based on action type
  const getToolMeta = () => {
    if (isExitPlan) return { badge: 'Plan Review', badgeClass: 'plan' }
    if (isEnterPlan) return { badge: 'Plan Mode', badgeClass: 'plan' }
    if (skillWrite) return { badge: 'Skill Change', badgeClass: 'edit' }
    if (runShell) return { badge: 'Run Command', badgeClass: details.isDangerous ? 'dangerous' : 'command' }
    if (writeFile || applyPatch) return { badge: 'File Edit', badgeClass: 'edit' }
    if (mcpTool) return { badge: `MCP: ${mcpTool.server}`, badgeClass: 'mcp' }
    if (isAskUser) return { badge: askHeader || 'Question', badgeClass: 'question' }
    return { badge: 'Action Approval', badgeClass: details.isDangerous ? 'dangerous' : 'default' }
  }

  const toolMeta = getToolMeta()

  // The policy says what "don't ask again" would cover, or null when this action
  // has to be decided every time. Live sends nothing and keeps its own allowance.
  const remember = pendingApproval?.remember as RememberOption | null | undefined
  const askReason = pendingApproval?.askReason as string | null | undefined
  const rememberChoices = remember === undefined
    ? [{ key: '2', title: 'Always allow for this session', variant: 'session', action: () => onApproval(true, true) }]
    : remember === null
    ? []
    : [
        { key: '2', title: `Don't ask again in this chat: ${remember.label}`, variant: 'session', action: () => onApproval(true, false, REMEMBER_SESSION) },
        ...(remember.project
          ? [{ key: '3', title: `Always allow in this project: ${remember.label}`, variant: 'session', action: () => onApproval(true, false, REMEMBER_PROJECT) }]
          : []),
      ]

  // Standard non-AskUser choices
  const actionChoices = skillWrite
    ? [
        { key: '1', title: 'Allow once', variant: 'approve', action: () => onApproval(true, false) },
        { key: '2', title: 'Reject', variant: 'cancel', action: () => onApproval(false) },
      ]
    : mcpTool
    ? [
        {
          key: '1',
          title: 'Allow once',
          variant: 'approve',
          action: () => onApproval(true, false),
        },
        {
          key: '2',
          title: `Always allow for "${mcpTool.server}"`,
          variant: 'session',
          action: () => onApproval(true, false, MCP_ALLOW_ALL_SENTINEL),
        },
        {
          key: '3',
          title: 'Reject',
          variant: 'cancel',
          action: () => onApproval(false),
        },
      ]
    : isExitPlan
    ? [
        { key: '1', title: 'Approve and proceed', variant: 'approve', action: () => onApproval(true, false) },
        { key: '2', title: 'Revise with feedback...', variant: 'session', action: () => setRevisingPlan(true) },
        { key: '3', title: 'Keep plan (stay in plan mode)', variant: 'cancel', action: () => onApproval(false) },
      ]
    : isEnterPlan
    ? [
        { key: '1', title: 'Enter plan mode', variant: 'approve', action: () => onApproval(true, false) },
        { key: '2', title: 'Cancel', variant: 'cancel', action: () => onApproval(false) },
      ]
    : [
        {
          key: '1',
          title: 'Allow once',
          variant: 'approve',
          action: () => onApproval(true, false),
          note: askReason ? `Can't be remembered: ${askReason}` : undefined,
        },
        ...rememberChoices,
        {
          key: String(rememberChoices.length + 2),
          title: 'Reject',
          variant: 'cancel',
          action: () => onApproval(false),
        },
      ]

  const planDoc = useMemo(
    () => (isExitPlan ? extractPlanDocument(details.body) : null),
    [isExitPlan, details.body],
  )

  const openPlanInSidePanel = () => {
    if (!planDoc) return
    if (onOpenPlan) {
      onOpenPlan({
        id: 'plan:active',
        kind: 'plan',
        title: planDoc.title,
        plan: planDoc.body,
        status: 'pending',
      })
    } else {
      setShowInlinePlan((prev) => !prev)
    }
  }

  // Keyboard shortcut listener for numbers (1, 2, 3...) and Ctrl+Enter for Plan Proceed when not inside an input
  useEffect(() => {
    const handleKeyDown = (e: KeyboardEvent) => {
      const activeEl = document.activeElement as HTMLElement | null
      if (
        activeEl &&
        (activeEl.tagName === 'INPUT' || activeEl.tagName === 'TEXTAREA' || activeEl.isContentEditable)
      ) {
        return
      }

      if (isExitPlan && !revisingPlan && (e.ctrlKey || e.metaKey) && e.key === 'Enter') {
        e.preventDefault()
        onApproval(true, false)
        return
      }

      if (!isAskUser) {
        const num = parseInt(e.key, 10)
        if (!isNaN(num) && num >= 1 && num <= actionChoices.length) {
          e.preventDefault()
          actionChoices[num - 1].action()
        }
      } else if (isWizard) {
        if (e.key === 'ArrowLeft' && wizardTab > 0) {
          e.preventDefault()
          setWizardTab((t) => Math.max(0, t - 1))
        } else if (e.key === 'ArrowRight' && wizardTab < reviewTabIndex) {
          e.preventDefault()
          setWizardTab((t) => Math.min(reviewTabIndex, t + 1))
        } else if (!isReviewTab && !isMultiSelect && askOptions.length > 0) {
          const num = parseInt(e.key, 10)
          if (!isNaN(num) && num >= 1 && num <= askOptions.length) {
            e.preventDefault()
            const label = askOptions[num - 1].label
            updateWizardDraft(wizardTab, () => ({ selected: [label], customText: '' }))
            setWizardTab((t) => Math.min(reviewTabIndex, t + 1))
          }
        }
      } else if (!isMultiSelect && askOptions.length > 0) {
        const num = parseInt(e.key, 10)
        if (!isNaN(num) && num >= 1 && num <= askOptions.length) {
          e.preventDefault()
          onApproval(true, false, askOptions[num - 1].label)
        }
      }
    }

    window.addEventListener('keydown', handleKeyDown)
    return () => window.removeEventListener('keydown', handleKeyDown)
  }, [isAskUser, isExitPlan, revisingPlan, isWizard, isReviewTab, wizardTab, reviewTabIndex, isMultiSelect, askOptions, actionChoices, onApproval])

  return (
    <div className="message ai-message" style={{ width: '100%' }}>
      <div className="bubble-wrapper" style={{ width: '100%' }}>
        <div
          className="action-card approval-card"
          data-tier={details.isDangerous ? 'dangerous' : undefined}
          style={{ width: '100%', alignItems: 'stretch', textAlign: 'left' }}
        >
          {/* Card Header */}
          <div className="approval-card-header" style={{ width: '100%', textAlign: 'left' }}>
            <div className="approval-title-group" style={{ textAlign: 'left' }}>
              <div className="approval-title-text" style={{ textAlign: 'left' }}>{details.title}</div>
            </div>
            <span className={`approval-badge-chip ${toolMeta.badgeClass}`}>
              {toolMeta.badge}
            </span>
          </div>

          {/* Multi-Question Wizard Tab Bar */}
          {isWizard && (
            <div
              className="ask-wizard-tabs"
              role="tablist"
              style={{
                display: 'flex',
                flexWrap: 'wrap',
                gap: 6,
                marginBottom: 10,
                paddingBottom: 8,
                borderBottom: '1px solid var(--border)',
              }}
            >
              {wizardQuestions.map((q, idx) => {
                const answered = !!formatWizardAnswer(q, wizardDrafts[idx])
                const active = wizardTab === idx
                const label = (q.header && q.header.trim()) || `Q${idx + 1}`
                return (
                  <button
                    key={idx}
                    type="button"
                    role="tab"
                    aria-selected={active}
                    onClick={() => setWizardTab(idx)}
                    style={{
                      display: 'inline-flex',
                      alignItems: 'center',
                      gap: 5,
                      padding: '4px 10px',
                      fontSize: '0.76rem',
                      fontWeight: active ? 600 : 500,
                      borderRadius: 'var(--radius-sm, 8px)',
                      border: `1px solid ${active ? 'var(--accent-border)' : 'var(--border)'}`,
                      background: active ? 'var(--accent-subtle)' : 'transparent',
                      color: active ? 'var(--interactive-fg)' : answered ? 'var(--text-main)' : 'var(--text-muted)',
                      cursor: 'pointer',
                    }}
                  >
                    <span>{answered ? '✓' : `${idx + 1}.`}</span>
                    <span>{label}</span>
                  </button>
                )
              })}
              <button
                type="button"
                role="tab"
                aria-selected={isReviewTab}
                onClick={() => setWizardTab(reviewTabIndex)}
                style={{
                  display: 'inline-flex',
                  alignItems: 'center',
                  gap: 5,
                  padding: '4px 10px',
                  fontSize: '0.76rem',
                  fontWeight: isReviewTab ? 600 : 500,
                  borderRadius: 'var(--radius-sm, 8px)',
                  border: `1px solid ${isReviewTab ? 'var(--accent-border)' : 'var(--border)'}`,
                  background: isReviewTab ? 'var(--accent-subtle)' : 'transparent',
                  color: isReviewTab ? 'var(--interactive-fg)' : 'var(--text-muted)',
                  cursor: 'pointer',
                }}
              >
                <span>Submit</span>
              </button>
            </div>
          )}

          {/* Action / Question Content */}
          {diffText ? (
            <div className="approval-card-diff-container" style={{ width: '100%' }}>
              <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', marginBottom: '8px' }}>
                <span style={{ fontSize: '0.82rem', fontWeight: 600, color: 'var(--text-soft, #a1a1aa)' }}>
                  Diff: <code style={{ color: 'var(--text-main, #f4f4f5)' }}>{targetFilePath}</code>
                </span>
                <button
                  type="button"
                  className="management-action-btn"
                  onClick={() => setShowDiffModal(true)}
                  style={{
                    display: 'inline-flex',
                    alignItems: 'center',
                    gap: 6,
                    padding: '4px 10px',
                    fontSize: '0.75rem',
                    borderRadius: 'var(--radius-sm, 8px)',
                    background: 'var(--accent-subtle)',
                    border: '1px solid var(--accent-border)',
                    color: 'var(--interactive-fg)',
                    cursor: 'pointer',
                  }}
                >
                  Review Side-by-Side
                </button>
              </div>
              {renderDiff(diffText)}
            </div>
          ) : isExitPlan && planDoc ? (
            <div className="plan-approval-summary-box">
              <div className="plan-compact-header">
                <button
                  type="button"
                  className="plan-compact-title-btn"
                  onClick={openPlanInSidePanel}
                  title={onOpenPlan ? 'Open full plan in side panel' : 'Toggle full plan inline'}
                >
                  <FileText size={14} className="plan-compact-icon" aria-hidden="true" />
                  <span className="plan-compact-title">{planDoc.title}</span>
                </button>
                <div className="plan-compact-header-actions">
                  {onOpenPlan && (
                    <button
                      type="button"
                      className="plan-panel-action-btn"
                      onClick={openPlanInSidePanel}
                    >
                      <ExternalLink size={12} aria-hidden="true" />
                      <span>Open in panel</span>
                    </button>
                  )}
                  <button
                    type="button"
                    className="plan-panel-action-btn is-subtle"
                    onClick={() => setShowInlinePlan((prev) => !prev)}
                  >
                    {showInlinePlan ? <ChevronUp size={12} aria-hidden="true" /> : <ChevronDown size={12} aria-hidden="true" />}
                    <span>{showInlinePlan ? 'Hide inline' : 'Show inline'}</span>
                  </button>
                </div>
              </div>
              {planDoc.summary && (
                <p className="plan-compact-summary">{planDoc.summary}</p>
              )}
              {showInlinePlan && (
                <div className="approval-content-box plan-review-content" style={{ maxHeight: '360px', overflowY: 'auto', marginTop: '8px' }}>
                  <FormattedMessage text={planDoc.body} />
                </div>
              )}
            </div>
          ) : isWizard && isReviewTab ? (
            <div className="approval-content-box question-text" style={{ fontSize: '0.85rem' }}>
              Review your answers before submitting (click any question to edit):
            </div>
          ) : (
            <div className={`approval-content-box ${isAskUser ? 'question-text' : ''}`}>
              {isWizard ? activeWizardQuestion?.question : details.body}
            </div>
          )}

          {details.reason && !diffText && !isWizard && (
            <div className="approval-reason-text">{details.reason}</div>
          )}

          {/* Claude Desktop Choice Cards Stack */}
          {isAskUser && isWizard && isReviewTab ? (
            <div className="claude-choice-stack">
              <div style={{ display: 'flex', flexDirection: 'column', gap: 6, marginBottom: 8 }}>
                {wizardQuestions.map((q, idx) => {
                  const ans = formatWizardAnswer(q, wizardDrafts[idx])
                  return (
                    <button
                      key={idx}
                      type="button"
                      className="claude-choice-card"
                      onClick={() => setWizardTab(idx)}
                      style={{ textAlign: 'left' }}
                    >
                      <div className="claude-choice-left">
                        <span className="claude-choice-key">{idx + 1}</span>
                        <div className="claude-choice-text">
                          <span className="claude-choice-title">{q.header || q.question}</span>
                          <span
                            className="claude-choice-desc"
                            style={{ color: ans ? 'var(--interactive-fg)' : 'var(--text-muted)' }}
                          >
                            {ans || 'Not answered (click to answer)'}
                          </span>
                        </div>
                      </div>
                      <div className="claude-choice-right">✎</div>
                    </button>
                  )
                })}
              </div>
              <div style={{ display: 'flex', gap: 8, justifyContent: 'space-between', alignItems: 'center' }}>
                <button
                  type="button"
                  className="approval-btn"
                  style={{ padding: '8px 14px', borderRadius: 'var(--radius-sm, 8px)' }}
                  onClick={() => setWizardTab(Math.max(0, reviewTabIndex - 1))}
                >
                  ← Back
                </button>
                <div style={{ display: 'flex', gap: 8 }}>
                  <button
                    type="button"
                    className="approval-btn"
                    style={{ padding: '8px 14px', borderRadius: 'var(--radius-sm, 8px)' }}
                    onClick={() => onApproval(false)}
                  >
                    Cancel
                  </button>
                  <button
                    type="button"
                    className="approval-btn approval-btn-approve"
                    style={{ padding: '8px 18px', borderRadius: 'var(--radius-sm, 8px)' }}
                    onClick={submitWizardAnswers}
                  >
                    Submit answers
                  </button>
                </div>
              </div>
            </div>
          ) : isAskUser ? (
            <div className="claude-choice-stack">
              {askOptions.length > 0 && (
                <div className="claude-choice-options">
                  {askOptions.map((option, i) => {
                    const isSelected = isWizard
                      ? activeWizardDraft.selected.includes(option.label)
                      : isMultiSelect && selectedOptions.has(option.label)
                    return (
                      <button
                        key={i}
                        type="button"
                        className={`claude-choice-card ${isSelected ? 'selected' : ''}`}
                        onClick={() => {
                          if (isWizard) {
                            if (isMultiSelect) {
                              updateWizardDraft(wizardTab, (prev) => {
                                const exists = prev.selected.includes(option.label)
                                return {
                                  ...prev,
                                  selected: exists
                                    ? prev.selected.filter((l) => l !== option.label)
                                    : [...prev.selected, option.label],
                                }
                              })
                            } else {
                              updateWizardDraft(wizardTab, () => ({
                                selected: [option.label],
                                customText: '',
                              }))
                              setWizardTab((t) => Math.min(reviewTabIndex, t + 1))
                            }
                          } else {
                            if (isMultiSelect) toggleOption(option.label)
                            else onApproval(true, false, option.label)
                          }
                        }}
                      >
                        <div className="claude-choice-left">
                          <span className="claude-choice-key">{i + 1}</span>
                          <div className="claude-choice-text">
                            <span className="claude-choice-title" style={{ display: 'inline-flex', alignItems: 'center', gap: 6, flexWrap: 'wrap' }}>
                              <span>{option.label}</span>
                              {option.recommended && (
                                <span
                                  className="claude-choice-recommended-badge"
                                  style={{
                                    display: 'inline-flex',
                                    alignItems: 'center',
                                    padding: '1px 7px',
                                    fontSize: '0.68rem',
                                    fontWeight: 600,
                                    borderRadius: '999px',
                                    background: 'var(--accent-subtle)',
                                    border: '1px solid var(--accent-border)',
                                    color: 'var(--interactive-fg)',
                                    lineHeight: 1.4,
                                  }}
                                >
                                  Recommended
                                </span>
                              )}
                            </span>
                            {option.description && (
                              <span className="claude-choice-desc">{option.description}</span>
                            )}
                          </div>
                        </div>
                        <div className="claude-choice-right">
                          {isMultiSelect ? (
                            <span style={{ fontSize: '1.1rem', color: isSelected ? 'var(--interactive-fg)' : 'var(--text-muted)' }}>
                              {isSelected ? '☑' : '☐'}
                            </span>
                          ) : (
                            <span style={{ fontSize: '1rem', opacity: 0.6 }}>{isSelected ? '✓' : '›'}</span>
                          )}
                        </div>
                      </button>
                    )
                  })}
                </div>
              )}

              {/* Custom Answer Input Box */}
              <div className="claude-choice-custom-box">
                <div style={{ display: 'flex', gap: 8, alignItems: 'center', width: '100%' }}>
                  <input
                    type="text"
                    className="claude-choice-input"
                    placeholder={
                      askOptions.length > 0
                        ? (isWizard ? 'Or type custom response (Enter for next)...' : 'Or type custom response (press Enter to submit)...')
                        : (isWizard ? 'Type your response (Enter for next)...' : 'Type your response (press Enter to submit)...')
                    }
                    value={isWizard ? activeWizardDraft.customText : askAnswer}
                    onChange={(e) => {
                      const val = e.target.value
                      if (isWizard) {
                        updateWizardDraft(wizardTab, (prev) => ({
                          selected: isMultiSelect ? prev.selected : (val.trim() ? [] : prev.selected),
                          customText: val,
                        }))
                      } else {
                        setAskAnswer(val)
                      }
                    }}
                    onKeyDown={(e) => {
                      if (e.key === 'Enter' && !e.shiftKey) {
                        e.preventDefault()
                        if (isWizard) {
                          setWizardTab((t) => Math.min(reviewTabIndex, t + 1))
                        } else if (isMultiSelect) {
                          onApproval(true, false, buildMultiSelectAnswer())
                        } else if (askAnswer.trim()) {
                          onApproval(true, false, askAnswer.trim())
                        }
                      }
                    }}
                  />
                  {!isWizard && (isMultiSelect || askAnswer.trim()) && (
                    <button
                      type="button"
                      className="approval-btn approval-btn-approve"
                      style={{ whiteSpace: 'nowrap', padding: '9px 16px', borderRadius: 'var(--radius-sm, 8px)' }}
                      disabled={isMultiSelect ? selectedOptions.size === 0 && !askAnswer.trim() : !askAnswer.trim()}
                      onClick={() =>
                        onApproval(true, false, isMultiSelect ? buildMultiSelectAnswer() : askAnswer.trim())
                      }
                    >
                      Submit
                    </button>
                  )}
                </div>
              </div>

              {isWizard ? (
                <div style={{ display: 'flex', justifyContent: 'space-between', gap: 8, marginTop: 4 }}>
                  <button
                    type="button"
                    className="approval-btn"
                    style={{ padding: '7px 14px', borderRadius: 'var(--radius-sm, 8px)' }}
                    disabled={wizardTab === 0}
                    onClick={() => setWizardTab((t) => Math.max(0, t - 1))}
                  >
                    ← Back
                  </button>
                  <div style={{ display: 'flex', gap: 8 }}>
                    <button
                      type="button"
                      className="approval-btn"
                      style={{ padding: '7px 14px', borderRadius: 'var(--radius-sm, 8px)' }}
                      onClick={() => onApproval(false)}
                    >
                      Cancel
                    </button>
                    <button
                      type="button"
                      className="approval-btn approval-btn-approve"
                      style={{ padding: '7px 16px', borderRadius: 'var(--radius-sm, 8px)' }}
                      onClick={() => setWizardTab((t) => Math.min(reviewTabIndex, t + 1))}
                    >
                      {wizardTab + 1 === reviewTabIndex ? 'Review →' : 'Next →'}
                    </button>
                  </div>
                </div>
              ) : (
                /* Decline Choice Card */
                <button
                  type="button"
                  className="claude-choice-card variant-cancel"
                  onClick={() => onApproval(false)}
                  style={{ marginTop: 2 }}
                >
                  <div className="claude-choice-left">
                    <span className="claude-choice-key">✕</span>
                    <div className="claude-choice-text">
                      <span className="claude-choice-title">Decline / Skip</span>
                    </div>
                  </div>
                  <div className="claude-choice-right">›</div>
                </button>
              )}
            </div>
          ) : (
            <div className="claude-choice-stack">
              {isExitPlan && revisingPlan ? (
                <div className="claude-choice-custom-box">
                  <div style={{ display: 'flex', gap: 8, alignItems: 'center', width: '100%' }}>
                    <input
                      type="text"
                      autoFocus
                      className="claude-choice-input"
                      placeholder="Describe how to revise the plan (Enter to send, Esc to cancel)..."
                      value={planFeedback}
                      onChange={(e) => setPlanFeedback(e.target.value)}
                      onKeyDown={(e) => {
                        if (e.key === 'Escape') {
                          e.preventDefault()
                          setRevisingPlan(false)
                        } else if (e.key === 'Enter' && !e.shiftKey) {
                          e.preventDefault()
                          const trimmed = planFeedback.trim()
                          if (trimmed) onApproval(false, false, trimmed)
                        }
                      }}
                    />
                    <button
                      type="button"
                      className="approval-btn approval-btn-approve"
                      style={{ whiteSpace: 'nowrap', padding: '9px 14px', borderRadius: 'var(--radius-sm, 8px)' }}
                      disabled={!planFeedback.trim()}
                      onClick={() => {
                        const trimmed = planFeedback.trim()
                        if (trimmed) onApproval(false, false, trimmed)
                      }}
                    >
                      Send
                    </button>
                    <button
                      type="button"
                      className="approval-btn"
                      style={{ whiteSpace: 'nowrap', padding: '9px 12px', borderRadius: 'var(--radius-sm, 8px)' }}
                      onClick={() => setRevisingPlan(false)}
                    >
                      Back
                    </button>
                  </div>
                </div>
              ) : isExitPlan ? (
                <div className="plan-proceed-actions">
                  <button
                    type="button"
                    className="plan-proceed-btn"
                    onClick={() => onApproval(true, false)}
                  >
                    <span>Proceed</span>
                    <kbd className="plan-proceed-kbd">Ctrl+↵</kbd>
                  </button>
                  <button
                    type="button"
                    className="plan-secondary-btn"
                    onClick={() => setRevisingPlan(true)}
                  >
                    Revise with feedback...
                  </button>
                  <button
                    type="button"
                    className="plan-secondary-btn is-muted"
                    onClick={() => onApproval(false)}
                  >
                    Keep plan
                  </button>
                </div>
              ) : (
                actionChoices.map((choice) => (
                  <button
                    key={choice.key}
                    type="button"
                    className={`claude-choice-card variant-${choice.variant}`}
                    onClick={choice.action}
                  >
                    <div className="claude-choice-left">
                      <span className="claude-choice-key">{choice.key}</span>
                      <div className="claude-choice-text">
                        <span className="claude-choice-title">{choice.title}</span>
                        {'note' in choice && choice.note && <span className="claude-choice-desc">{choice.note}</span>}
                      </div>
                    </div>
                    <div className="claude-choice-right">›</div>
                  </button>
                ))
              )}
            </div>
          )}
        </div>
      </div>

      {showDiffModal && diffText && (
        <Suspense fallback={null}>
          <DiffReviewModal
            isOpen={showDiffModal}
            onClose={() => setShowDiffModal(false)}
            filePath={targetFilePath}
            diffText={diffText}
            isDangerous={details.isDangerous}
            onApprove={() => {
              setShowDiffModal(false)
              onApproval(true)
            }}
            onReject={() => {
              setShowDiffModal(false)
              onApproval(false)
            }}
          />
        </Suspense>
      )}
    </div>
  )
}

