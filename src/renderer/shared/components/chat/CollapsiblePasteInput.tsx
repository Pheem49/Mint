import { useEffect, useRef, useState, type RefObject, type TextareaHTMLAttributes } from 'react'
import {
  collapsePasteTokens,
  expandPasteTokens,
  insertPastedText,
  makePasteToken,
  pruneMissingPastes,
  splitDisplayValueByTokens,
  type PastedBlock,
} from '../../utils/pastedText'
import '../../css/collapsed-paste.css'

type Props = Omit<TextareaHTMLAttributes<HTMLTextAreaElement>, 'value'> & {
  value: string
  inputRef: RefObject<HTMLTextAreaElement | null>
  onValueChange: (value: string) => void
  onResizeInput?: (input: HTMLTextAreaElement) => void
}

export function CollapsiblePasteInput({ value, inputRef, onValueChange, onResizeInput, ...props }: Props) {
  // The owner always keeps the complete prompt. Folding changes presentation,
  // so every submit path (including queued messages) receives the real text.
  const [pastes, setPastes] = useState<PastedBlock[]>([])
  const [expanded, setExpanded] = useState(false)

  useEffect(() => {
    setPastes((prev) => {
      if (prev.length === 0) return prev
      const next = prev.filter((paste) => value.includes(paste.text))
      if (next.length === prev.length) return prev
      if (next.length === 0) setExpanded(false)
      return next
    })
  }, [value])

  const mirrorRef = useRef<HTMLDivElement>(null)
  const isCollapsed = pastes.length > 0 && !expanded
  const displayValue = isCollapsed ? collapsePasteTokens(value, pastes) : value
  const mirrorParts = isCollapsed
    ? splitDisplayValueByTokens(displayValue, pastes.map((paste) => paste.token))
    : []

  const toggleExpanded = () => {
    setExpanded((prev) => !prev)
    setTimeout(() => {
      const input = inputRef.current
      if (!input) return
      input.focus()
      onResizeInput?.(input)
    }, 0)
  }

  return <>
    <div className={`chat-paste-input-wrap${isCollapsed ? ' is-mirrored' : ''}`}>
      {isCollapsed && (
        <div ref={mirrorRef} className="chat-paste-mirror" aria-hidden="true">
          {mirrorParts.map((part, index) => (
            part.isToken
              ? <span key={index} className="chat-paste-token">{part.text}</span>
              : <span key={index}>{part.text}</span>
          ))}
          {displayValue.endsWith('\n') ? '\n' : null}
        </div>
      )}
      <textarea
        {...props}
        ref={inputRef}
        value={displayValue}
        aria-keyshortcuts={pastes.length > 0 ? 'F2' : props['aria-keyshortcuts']}
        title={pastes.length > 0 ? 'F2: open/collapse pasted content' : props.title}
        onScroll={event => {
          if (mirrorRef.current) {
            mirrorRef.current.scrollTop = event.currentTarget.scrollTop
          }
          props.onScroll?.(event)
        }}
      onKeyDown={event => {
        if (event.key === 'F2' && pastes.length > 0 && !event.nativeEvent.isComposing) {
          event.preventDefault()
          event.stopPropagation()
          toggleExpanded()
        } else props.onKeyDown?.(event)
      }}
      onChange={event => {
        if (isCollapsed) {
          const nextDisplay = event.target.value
          const nextPastes = pruneMissingPastes(nextDisplay, pastes)
          if (nextPastes.length !== pastes.length) {
            setPastes(nextPastes)
          }
          onValueChange(expandPasteTokens(nextDisplay, nextPastes))
          onResizeInput?.(event.currentTarget)
        } else {
          props.onChange?.(event)
        }
      }}
      onPaste={event => {
        props.onPaste?.(event)
        if (event.defaultPrevented) return
        const text = event.clipboardData.getData('text/plain')
        if (!text) return
        event.preventDefault()
        event.stopPropagation()
        const input = event.currentTarget
        const start = input.selectionStart ?? displayValue.length
        const end = input.selectionEnd ?? displayValue.length
        const draft = insertPastedText(displayValue, start, end, text)
        if (draft.collapsed) {
          const token = makePasteToken(draft.text, pastes.map((paste) => paste.token))
          const nextPastes = [...pastes, { token, text: draft.text }]
          const nextDisplay = displayValue.slice(0, start) + token + displayValue.slice(end)
          const nextFull = expandPasteTokens(nextDisplay, nextPastes)
          setPastes(nextPastes)
          setExpanded(false)
          onValueChange(nextFull)
          const caret = start + token.length
          setTimeout(() => {
            input.focus()
            input.setSelectionRange(caret, caret)
            onResizeInput?.(input)
          }, 0)
        } else {
          const nextFull = isCollapsed ? expandPasteTokens(draft.value, pastes) : draft.value
          onValueChange(nextFull)
          setTimeout(() => {
            input.setSelectionRange(draft.caret, draft.caret)
            onResizeInput?.(input)
          }, 0)
        }
      }}
    />
    {pastes.length > 0 && (
      <button
        type="button"
        className="chat-pasted-content-hint"
        onClick={toggleExpanded}
      >
        <span>{isCollapsed ? 'F2: View / edit pasted content' : 'F2: Collapse pasted content'}</span>
      </button>
    )}
    </div>
  </>
}
