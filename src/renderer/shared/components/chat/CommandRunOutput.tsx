import { useLayoutEffect, useRef } from 'react'
import { SquareTerminal } from 'lucide-react'
import { isTerminalOpen, showTerminal, type CommandRun } from '../../terminal/commandRuns'
import './command-run.css'

const STATUS: Record<CommandRun['status'], string> = {
  starting: 'Opening terminal…',
  running: 'Running',
  finished: 'Finished',
  closed: 'Terminal closed',
  failed: 'Could not run',
}

/** What a command run from this code block has printed so far. */
export function CommandRunOutput({ run }: { run: CommandRun }) {
  const bodyRef = useRef<HTMLPreElement>(null)
  const followRef = useRef(true)
  useLayoutEffect(() => {
    const body = bodyRef.current
    if (body && followRef.current) body.scrollTop = body.scrollHeight
  }, [run.output])

  const text = run.error || run.output
  return (
    <div className={`command-run is-${run.status}`}>
      <div className="command-run-header">
        <span className="command-run-status" role="status"><span className="command-run-dot" aria-hidden="true" />{STATUS[run.status]}</span>
        {isTerminalOpen(run.terminalId) && (
          <button type="button" className="chat-code-action-btn" onClick={() => showTerminal(run.terminalId!)} title="Show terminal" aria-label="Show terminal">
            <SquareTerminal size={14} aria-hidden="true" />
          </button>
        )}
      </div>
      {text && (
        <pre
          ref={bodyRef}
          className="command-run-output"
          tabIndex={0}
          aria-label="Command output"
          onScroll={event => {
            const body = event.currentTarget
            followRef.current = body.scrollHeight - body.scrollTop - body.clientHeight < 24
          }}
        >{text}</pre>
      )}
    </div>
  )
}
