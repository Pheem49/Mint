/**
 * shared/components/ChatCodeBlock.tsx
 * Syntax-highlighted code block with copy + download actions.
 * Shared by both Desktop and Web ChatPanel — do NOT duplicate this.
 */
import { memo, useState, useMemo } from 'react'
import { ListOrdered, Play } from 'lucide-react'
import { renderHighlightedCode } from '../../utils/syntaxHighlight'
import { useCommandRun } from '../../terminal/commandRuns'
import { CommandRunOutput } from './CommandRunOutput'
import { LongCode, LONG_CODE_LINES } from './LongCode'

interface Props {
  code: string
  language: string
  /** Whether line numbers are visible before the user toggles them. Defaults to false for chat snippets; pass true for full workspace file previews. */
  defaultShowLineNumbers?: boolean
  /** Only the code, for a file view that has its own header and actions. */
  bare?: boolean
  key?: any
}

export const ChatCodeBlock = memo(function ChatCodeBlock({
  code,
  language,
  defaultShowLineNumbers = false,
  bare = false,
}: Props) {
  const [copied, setCopied] = useState(false)
  const { command, run, start } = useCommandRun(code, language)
  const isRunning = run?.status === 'starting' || run?.status === 'running'

  const handleCopy = async () => {
    try {
      await navigator.clipboard.writeText(code)
      setCopied(true)
      setTimeout(() => setCopied(false), 2000)
    } catch (err) {
      console.error('Failed to copy code: ', err)
    }
  }

  const handleDownload = () => {
    try {
      const blob = new Blob([code], { type: 'text/plain;charset=utf-8' })
      const url = URL.createObjectURL(blob)
      const link = document.createElement('a')
      link.href = url
      const ext = language === 'plaintext' || !language ? 'txt' : language.toLowerCase()
      link.download = `code.${ext}`
      link.click()
      URL.revokeObjectURL(url)
    } catch (err) {
      console.error('Failed to download code: ', err)
    }
  }

  const cleanLang = (language || 'plaintext').toLowerCase().trim()
  const displayLang = cleanLang === 'plaintext' ? 'text' : cleanLang

  const lineCount = useMemo(() => {
    if (!code) return 1
    return code.split('\n').length
  }, [code])

  // Hide line numbers by default in chat snippets (clean, wider reading area);
  // full file previews opt in via `defaultShowLineNumbers`.
  const canToggleLineNumbers = lineCount > 5 || defaultShowLineNumbers
  const [toggleLineNumbers, setToggleLineNumbers] = useState<boolean | null>(null)
  const showLineNumbers = toggleLineNumbers !== null ? toggleLineNumbers : defaultShowLineNumbers
  const highlightedCode = useMemo(
    () => lineCount > LONG_CODE_LINES
      ? <LongCode code={code} language={cleanLang} showLineNumbers={showLineNumbers} />
      : renderHighlightedCode(code, cleanLang, showLineNumbers),
    [code, cleanLang, showLineNumbers, lineCount],
  )

  if (bare) return <pre className="chat-code-block-body is-bare"><code>{highlightedCode}</code></pre>

  return (
    <div className="chat-code-block-container" style={{ whiteSpace: 'normal' }}>
      <div className="chat-code-block-header">
        <div className="chat-code-block-meta">
          <span className="chat-code-block-lang">{displayLang}</span>
          {lineCount > 3 && (
            <span className="chat-code-block-lines">{lineCount} lines</span>
          )}
        </div>
        <div className="chat-code-block-actions">
          {canToggleLineNumbers && (
            <button
              type="button"
              onClick={() => setToggleLineNumbers(prev => (prev !== null ? !prev : !defaultShowLineNumbers))}
              title={showLineNumbers ? 'Hide line numbers' : 'Show line numbers'}
              aria-label={showLineNumbers ? 'Hide line numbers' : 'Show line numbers'}
              aria-pressed={showLineNumbers}
              className={`chat-code-action-btn chat-code-toggle-lines-btn ${showLineNumbers ? 'is-active' : ''}`}
            >
              <ListOrdered size={13} strokeWidth={2} aria-hidden="true" />
              <span className="chat-code-btn-label">Lines</span>
            </button>
          )}
          {command && (
            <button
              type="button"
              onClick={start}
              disabled={isRunning}
              title={isRunning ? 'Running in the terminal' : 'Run in terminal'}
              aria-label="Run in terminal"
              className="chat-code-action-btn chat-code-run-btn"
            >
              <Play size={13} strokeWidth={2} aria-hidden="true" />
              <span className="chat-code-btn-label">Run</span>
            </button>
          )}
          <button
            type="button"
            onClick={handleDownload}
            title="Download code"
            className="chat-code-action-btn chat-code-download-btn"
          >
            <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
              <path d="M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4" />
              <polyline points="7 10 12 15 17 10" />
              <line x1="12" y1="15" x2="12" y2="3" />
            </svg>
          </button>
          <button
            type="button"
            onClick={handleCopy}
            title="Copy code"
            className={`chat-code-action-btn chat-code-copy-btn ${copied ? 'is-copied' : ''}`}
          >
            {copied ? (
              <>
                <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.2" strokeLinecap="round" strokeLinejoin="round">
                  <polyline points="20 6 9 17 4 12" />
                </svg>
                <span className="chat-code-btn-label">Copied!</span>
              </>
            ) : (
              <>
                <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
                  <rect x="9" y="9" width="13" height="13" rx="2" ry="2" />
                  <path d="M5 15H4a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h9a2 2 0 0 1 2 2v1" />
                </svg>
                <span className="chat-code-btn-label">Copy</span>
              </>
            )}
          </button>
        </div>
      </div>
      <pre className="chat-code-block-body">
        <code>{highlightedCode}</code>
      </pre>
      {command && run && <CommandRunOutput run={run} />}
    </div>
  )
})
