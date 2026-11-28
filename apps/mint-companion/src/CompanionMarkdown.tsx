import { Fragment, type ReactNode } from 'react'

const ALERT_STYLES: Record<string, { label: string; border: string; bg: string; title: string }> = {
  NOTE: { label: 'Note', border: 'border-sky-400/40', bg: 'bg-sky-400/10', title: 'text-sky-300' },
  TIP: { label: 'Tip', border: 'border-emerald-400/40', bg: 'bg-emerald-400/10', title: 'text-emerald-300' },
  IMPORTANT: { label: 'Important', border: 'border-violet-400/40', bg: 'bg-violet-400/10', title: 'text-violet-300' },
  WARNING: { label: 'Warning', border: 'border-amber-400/40', bg: 'bg-amber-400/10', title: 'text-amber-300' },
  CAUTION: { label: 'Caution', border: 'border-rose-400/40', bg: 'bg-rose-400/10', title: 'text-rose-300' },
}

const INLINE_RE = /(`[^`\n]+`|\*\*[^*\n]+\*\*|\*[^*\n]+\*|\[[^\]\n]+\]\(https?:\/\/[^\s)]+\))/g

export function renderInlineMarkdown(text: string, keyPrefix = 'i'): ReactNode {
  const parts = text.split(INLINE_RE)
  if (parts.length <= 1) return text

  return parts.map((part, idx) => {
    if (!part) return null
    const key = `${keyPrefix}-${idx}`

    if (part.startsWith('`') && part.endsWith('`') && part.length >= 2) {
      return (
        <code
          key={key}
          className="rounded bg-white/10 px-1 py-0.5 font-mono text-[11px] font-medium text-white/95"
        >
          {part.slice(1, -1)}
        </code>
      )
    }

    if (part.startsWith('**') && part.endsWith('**') && part.length >= 4) {
      return (
        <strong key={key} className="font-semibold text-white">
          {renderInlineMarkdown(part.slice(2, -2), key)}
        </strong>
      )
    }

    if (part.startsWith('*') && part.endsWith('*') && part.length >= 2) {
      return (
        <em key={key} className="italic text-white/85">
          {renderInlineMarkdown(part.slice(1, -1), key)}
        </em>
      )
    }

    const linkMatch = part.match(/^\[([^\]]+)\]\((https?:\/\/[^\s)]+)\)$/)
    if (linkMatch) {
      return (
        <a
          key={key}
          href={linkMatch[2]}
          target="_blank"
          rel="noopener noreferrer"
          className="text-emerald-300 underline decoration-emerald-400/40 underline-offset-2 hover:text-emerald-200"
        >
          {linkMatch[1]}
        </a>
      )
    }

    return <Fragment key={key}>{part}</Fragment>
  })
}

export default function CompanionMarkdown({ text }: { text: string }) {
  const lines = text.replace(/\r\n?/g, '\n').split('\n')
  const blocks: ReactNode[] = []
  let i = 0

  while (i < lines.length) {
    const line = lines[i]

    if (line.trim() === '') {
      i++
      continue
    }

    // Fenced code block
    if (line.trimStart().startsWith('```')) {
      const lang = line.trimStart().slice(3).trim()
      const codeLines: string[] = []
      i++
      while (i < lines.length && !lines[i].trimStart().startsWith('```')) {
        codeLines.push(lines[i])
        i++
      }
      if (i < lines.length) i++
      blocks.push(
        <pre key={`b-${i}`} className="my-1.5 overflow-x-auto rounded-xl border border-white/10 bg-black/45 p-2.5 font-mono text-[11px] leading-relaxed text-white/90">
          {lang && <div className="mb-1 text-[9px] uppercase tracking-wider text-white/40">{lang}</div>}
          <code>{codeLines.join('\n')}</code>
        </pre>
      )
      continue
    }

    // Heading (# .. ###)
    const headingMatch = line.match(/^(#{1,3})\s+(.+)$/)
    if (headingMatch) {
      blocks.push(
        <div key={`b-${i}`} className="mt-2 mb-1 text-[12.5px] font-semibold text-white first:mt-0">
          {renderInlineMarkdown(headingMatch[2], `h-${i}`)}
        </div>
      )
      i++
      continue
    }

    // Blockquote / GitHub Alert (> [!NOTE], > ...)
    if (line.trimStart().startsWith('>')) {
      const quoteLines: string[] = []
      while (i < lines.length && lines[i].trimStart().startsWith('>')) {
        quoteLines.push(lines[i].replace(/^\s*>\s?/, ''))
        i++
      }
      const first = quoteLines[0]?.trim() ?? ''
      const alertMatch = first.match(/^\[!(NOTE|TIP|IMPORTANT|WARNING|CAUTION)\]\s*(.*)$/i)
      if (alertMatch) {
        const kind = alertMatch[1].toUpperCase()
        const style = ALERT_STYLES[kind] ?? ALERT_STYLES.NOTE
        const bodyLines = [alertMatch[2], ...quoteLines.slice(1)].filter(Boolean)
        blocks.push(
          <div key={`b-${i}`} className={`my-1.5 rounded-xl border-l-2 ${style.border} ${style.bg} px-2.5 py-2`}>
            <div className={`mb-0.5 text-[10px] font-semibold uppercase tracking-wider ${style.title}`}>
              {style.label}
            </div>
            <div className="space-y-1 text-white/90">
              {bodyLines.map((l, idx) => (
                <p key={idx}>{renderInlineMarkdown(l, `qa-${i}-${idx}`)}</p>
              ))}
            </div>
          </div>
        )
      } else {
        blocks.push(
          <blockquote key={`b-${i}`} className="my-1.5 border-l-2 border-white/25 pl-2.5 text-white/80">
            {quoteLines.map((l, idx) => (
              <p key={idx}>{renderInlineMarkdown(l, `q-${i}-${idx}`)}</p>
            ))}
          </blockquote>
        )
      }
      continue
    }

    // Unordered list
    if (/^\s*[-*]\s+/.test(line)) {
      const items: string[] = []
      while (i < lines.length && /^\s*[-*]\s+/.test(lines[i])) {
        items.push(lines[i].replace(/^\s*[-*]\s+/, ''))
        i++
      }
      blocks.push(
        <ul key={`b-${i}`} className="my-1 list-disc space-y-0.5 pl-4 text-white/90">
          {items.map((item, idx) => (
            <li key={idx}>{renderInlineMarkdown(item, `ul-${i}-${idx}`)}</li>
          ))}
        </ul>
      )
      continue
    }

    // Ordered list
    if (/^\s*\d+\.\s+/.test(line)) {
      const items: string[] = []
      while (i < lines.length && /^\s*\d+\.\s+/.test(lines[i])) {
        items.push(lines[i].replace(/^\s*\d+\.\s+/, ''))
        i++
      }
      blocks.push(
        <ol key={`b-${i}`} className="my-1 list-decimal space-y-0.5 pl-4 text-white/90">
          {items.map((item, idx) => (
            <li key={idx}>{renderInlineMarkdown(item, `ol-${i}-${idx}`)}</li>
          ))}
        </ol>
      )
      continue
    }

    // Paragraph (collect consecutive plain lines)
    const paraLines: string[] = []
    while (
      i < lines.length &&
      lines[i].trim() !== '' &&
      !lines[i].trimStart().startsWith('```') &&
      !lines[i].trimStart().startsWith('>') &&
      !/^(#{1,3})\s+/.test(lines[i]) &&
      !/^\s*[-*]\s+/.test(lines[i]) &&
      !/^\s*\d+\.\s+/.test(lines[i])
    ) {
      paraLines.push(lines[i])
      i++
    }
    blocks.push(
      <p key={`b-${i}`} className="my-1 whitespace-pre-wrap text-white/90 first:mt-0 last:mb-0">
        {renderInlineMarkdown(paraLines.join('\n'), `p-${i}`)}
      </p>
    )
  }

  return <div className="space-y-1 leading-relaxed">{blocks}</div>
}
