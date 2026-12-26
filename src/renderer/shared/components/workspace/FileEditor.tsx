import { useMemo, useRef } from 'react'
import { renderHighlightedCode } from '../../utils/syntaxHighlight'

// Every keystroke colors the whole text again, so longer files stay plain.
const COLOR_LIMIT = 400

interface Props {
  name: string
  value: string
  language: string
  readOnly?: boolean
  onChange: (next: string) => void
  onBlur: () => void
  onSelectLines: (range: { startLine: number; endLine: number; text: string } | null) => void
}

/** A text box over a colored copy of its text, with line numbers beside it. */
export default function FileEditor({ name, value, language, readOnly, onChange, onBlur, onSelectLines }: Props) {
  const colors = useRef<HTMLPreElement>(null)
  const numbers = useRef<HTMLPreElement>(null)
  const lines = useMemo(() => value.split('\n').length, [value])
  const gutter = useMemo(() => Array.from({ length: lines }, (_, index) => index + 1).join('\n'), [lines])
  const colored = lines <= COLOR_LIMIT && value.length <= 50_000

  return (
    <div className={`canvas-editor-stage ${colored ? '' : 'is-plain'}`}>
      <pre ref={numbers} className="canvas-editor-gutter" aria-hidden="true">{gutter}</pre>
      <div className="canvas-editor-text">
        {colored && (
          <pre ref={colors} className="canvas-editor-highlight" aria-hidden="true">
            <code>{renderHighlightedCode(value, language, false)}</code>
          </pre>
        )}
        <textarea
          className="canvas-editor-textarea"
          aria-label={`Edit ${name}`}
          spellCheck={false}
          wrap="off"
          readOnly={readOnly}
          value={value}
          onScroll={({ currentTarget: { scrollTop, scrollLeft } }) => {
            if (numbers.current) numbers.current.scrollTop = scrollTop
            if (colors.current) { colors.current.scrollTop = scrollTop; colors.current.scrollLeft = scrollLeft }
          }}
          onChange={event => onChange(event.target.value)}
          onBlur={onBlur}
          onSelect={({ currentTarget: { selectionStart: start, selectionEnd: end, value: text } }) => onSelectLines(end > start ? {
            startLine: text.slice(0, start).split('\n').length,
            endLine: text.slice(0, end).split('\n').length,
            text: text.slice(start, end),
          } : null)}
        />
      </div>
    </div>
  )
}
