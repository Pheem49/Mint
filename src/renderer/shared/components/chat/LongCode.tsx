import { memo, useEffect, useMemo, useRef, useState } from 'react'
import { renderCodeLines } from '../../utils/syntaxHighlight'

/** Above this, coloring every line at once is slow enough to notice. */
export const LONG_CODE_LINES = 300
const CHUNK_LINES = 100

function scrollParent(element: HTMLElement): HTMLElement | null {
  for (let parent = element.parentElement; parent; parent = parent.parentElement) {
    if (/auto|scroll/.test(getComputedStyle(parent).overflowY) && parent.scrollHeight > parent.clientHeight + 1) return parent
  }
  return null
}

const Chunk = memo(function Chunk({ text, first, colored, language, showLineNumbers }: {
  text: string; first: number; colored: boolean; language: string; showLineNumbers: boolean
}) {
  const lines = text.split('\n')
  return (
    <div className="chat-code-chunk" data-chunk={first}>
      {colored ? renderCodeLines(lines, language, showLineNumbers, first) : (
        <div className="chat-code-lines"><div className="chat-code-line is-plain">
          {showLineNumbers && <span className="chat-code-line-num" aria-hidden="true">{lines.map((_, index) => first + index).join('\n')}</span>}
          <span className="chat-code-line-content">{text}</span>
        </div></div>
      )}
    </div>
  )
})

/**
 * A long file. All of its text is there from the start, so scrolling, selecting and
 * copying work as usual, but each part is only colored once it is about to be seen.
 */
export function LongCode({ code, language, showLineNumbers }: { code: string; language: string; showLineNumbers: boolean }) {
  const root = useRef<HTMLDivElement>(null)
  const chunks = useMemo(() => {
    const lines = code.split('\n')
    return Array.from({ length: Math.ceil(lines.length / CHUNK_LINES) }, (_, index) =>
      lines.slice(index * CHUNK_LINES, (index + 1) * CHUNK_LINES).join('\n'))
  }, [code])
  const [seen, setSeen] = useState<ReadonlySet<number>>(() => new Set([1]))

  useEffect(() => {
    const element = root.current
    if (!element || typeof IntersectionObserver === 'undefined') return
    const observer = new IntersectionObserver(entries => {
      const visible = entries.filter(entry => entry.isIntersecting)
      if (!visible.length) return
      visible.forEach(entry => observer.unobserve(entry.target))
      // Never undone: redrawing a part would drop a selection made in it.
      setSeen(current => new Set([...current, ...visible.map(entry => Number((entry.target as HTMLElement).dataset.chunk))]))
    }, { root: scrollParent(element), rootMargin: '800px 0px' })
    element.querySelectorAll('[data-chunk]').forEach(chunk => observer.observe(chunk))
    return () => observer.disconnect()
  }, [chunks])

  return (
    <div ref={root} className="chat-code-long">
      {chunks.map((text, index) => {
        const first = index * CHUNK_LINES + 1
        return <Chunk key={first} text={text} first={first} colored={seen.has(first)} language={language} showLineNumbers={showLineNumbers} />
      })}
    </div>
  )
}
