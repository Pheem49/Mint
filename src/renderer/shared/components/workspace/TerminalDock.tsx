import { useCallback, useEffect, useRef, useState, type CSSProperties, type KeyboardEvent as ReactKeyboardEvent, type MouseEvent as ReactMouseEvent } from 'react'
import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import { FitAddon } from '@xterm/addon-fit'
import { Terminal } from '@xterm/xterm'
import '@xterm/xterm/css/xterm.css'
import { registerTerminal, type TerminalHandle } from '../../terminal/commandRuns'
import { outputSince } from '../../terminal/terminalText'

const PROMPT_WAIT_MS = 5000
const sleep = (ms: number) => new Promise<void>(resolve => setTimeout(resolve, ms))

interface TerminalDockProps {
  id: string
  title: string
  visible: boolean
  page?: boolean
  size: number
  cwd?: string | null
  onClose: () => void
  onResize: (size: number) => void
}

export default function TerminalDock({ id, title, visible, page = false, size, cwd, onClose, onResize }: TerminalDockProps) {
  const hostRef = useRef<HTMLDivElement>(null)
  const terminalRef = useRef<Terminal | null>(null)
  const fitRef = useRef<FitAddon | null>(null)
  const sessionRef = useRef<string | null>(null)
  const startedCwdRef = useRef(cwd || '')
  const decoderRef = useRef(new TextDecoder())
  const resizeCleanupRef = useRef<(() => void) | null>(null)
  // Shells turn bracketed paste on when they show a prompt and off when a
  // command starts, which tells where its output begins and when it is over without changing the user's shell setup.
  const promptsRef = useRef(0)
  const onPromptRef = useRef<(() => void) | null>(null)
  const onSubmitRef = useRef<(() => void) | null>(null)
  const hasTypedRef = useRef(false)
  const claimedRef = useRef(false)
  const [resizing, setResizing] = useState(false)
  const [terminalReady, setTerminalReady] = useState(false)

  // Let the tab/header paint before xterm allocates its canvas, measurements,
  // and event listeners. This keeps opening a terminal responsive on slower
  // machines while the shell starts immediately after the first frame.
  useEffect(() => {
    const frame = window.requestAnimationFrame(() => setTerminalReady(true))
    return () => window.cancelAnimationFrame(frame)
  }, [])

  const clampSize = useCallback((next: number) => {
    const min = 280
    const max = Math.max(min, Math.min(900, window.innerWidth - 560))
    return Math.round(Math.min(max, Math.max(min, next)))
  }, [])

  const startResize = (event: ReactMouseEvent<HTMLDivElement>) => {
    event.preventDefault()
    const startCoordinate = event.clientX
    const startSize = size
    const previousCursor = document.body.style.cursor
    const previousUserSelect = document.body.style.userSelect
    document.body.style.cursor = 'col-resize'
    document.body.style.userSelect = 'none'
    setResizing(true)

    const handleMove = (moveEvent: MouseEvent) => {
      const current = moveEvent.clientX
      onResize(clampSize(startSize + startCoordinate - current))
    }
    const handleUp = () => {
      window.removeEventListener('mousemove', handleMove)
      window.removeEventListener('mouseup', handleUp)
      document.body.style.cursor = previousCursor
      document.body.style.userSelect = previousUserSelect
      resizeCleanupRef.current = null
      setResizing(false)
    }
    resizeCleanupRef.current?.()
    resizeCleanupRef.current = handleUp
    window.addEventListener('mousemove', handleMove)
    window.addEventListener('mouseup', handleUp)
  }

  const resizeWithKeyboard = (event: ReactKeyboardEvent<HTMLDivElement>) => {
    const increase = event.key === 'ArrowLeft'
    const decrease = event.key === 'ArrowRight'
    if (!increase && !decrease) return
    event.preventDefault()
    onResize(clampSize(size + (increase ? 16 : -16)))
  }

  const lastColsRef = useRef(0)
  const lastRowsRef = useRef(0)

  const fit = useCallback(() => {
    const terminal = terminalRef.current
    const addon = fitRef.current
    const sessionId = sessionRef.current
    if (!terminal || !addon || !sessionId || !visible) return
    try {
      addon.fit()
      if (terminal.cols === lastColsRef.current && terminal.rows === lastRowsRef.current) {
        return
      }
      lastColsRef.current = terminal.cols
      lastRowsRef.current = terminal.rows
      void invoke('resize_interactive_terminal', {
        sessionId,
        cols: terminal.cols,
        rows: terminal.rows,
      }).catch((error) => terminal.write(`\r\n\x1b[31mTerminal resize failed: ${String(error)}\x1b[0m\r\n`))
    } catch {
      // The panel may briefly have zero size during a window transition.
    }
  }, [visible])

  useEffect(() => {
    if (!terminalReady) return
    if (!hostRef.current) return
    const style = getComputedStyle(document.documentElement)
    const termBg = style.getPropertyValue('--bg-terminal').trim() || '#111318'
    const accentHex = style.getPropertyValue('--accent-default').trim() || '#7dd3a7'
    const terminal = new Terminal({
      cursorBlink: true,
      convertEol: true,
      scrollback: 5000,
      fontFamily: '"Fira Code", "Cascadia Code", monospace',
      fontSize: 13,
      theme: {
        background: termBg,
        foreground: '#e5e7eb',
        cursor: accentHex,
        selectionBackground: '#365c4a',
      },
    })
    const fitAddon = new FitAddon()
    terminal.loadAddon(fitAddon)
    terminal.open(hostRef.current)
    terminalRef.current = terminal
    fitRef.current = fitAddon

    const dataListener = terminal.onData((data) => {
      const sessionId = sessionRef.current
      // Text left at the prompt must not be joined with a command from the chat.
      // Other escape sequences are terminal replies, not text; up and down recall a command.
      if (/[\r\x03\x04\x15]$/.test(data)) hasTypedRef.current = false
      else if (!data.startsWith('\x1b') || /^\x1b(?:\[200~|[[O][AB])/.test(data)) hasTypedRef.current = true
      if (sessionId) void invoke('write_interactive_terminal', { sessionId, data })
    })
    const promptListener = terminal.parser.registerCsiHandler({ prefix: '?', final: 'h' }, params => {
      if (params.includes(2004)) {
        promptsRef.current++
        onPromptRef.current?.()
      }
      return false
    })
    const submitListener = terminal.parser.registerCsiHandler({ prefix: '?', final: 'l' }, params => {
      if (params.includes(2004)) onSubmitRef.current?.()
      return false
    })
    let unlistenOutput: (() => void) | undefined
    let unlistenExit: (() => void) | undefined
    let mounted = true
    void listen<{ sessionId: string; data: string }>('terminal-output', (event) => {
      if (event.payload.sessionId === sessionRef.current) {
        const bytes = Uint8Array.from(atob(event.payload.data), (char) => char.charCodeAt(0))
        terminal.write(decoderRef.current.decode(bytes, { stream: true }))
      }
    }).then((unlisten) => {
      if (mounted) unlistenOutput = unlisten
      else unlisten()
    })
    void listen<{ sessionId: string; exitCode: number | null }>('terminal-exit', (event) => {
      if (event.payload.sessionId === sessionRef.current) {
        const trailingText = decoderRef.current.decode()
        if (trailingText) terminal.write(trailingText)
        sessionRef.current = null
        terminal.write(`\r\n\x1b[90m[process exited${event.payload.exitCode == null ? '' : ` with code ${event.payload.exitCode}`} ]\x1b[0m\r\n`)
      }
    }).then((unlisten) => {
      if (mounted) unlistenExit = unlisten
      else unlisten()
    })

    return () => {
      mounted = false
      dataListener.dispose()
      promptListener.dispose()
      submitListener.dispose()
      unlistenOutput?.()
      unlistenExit?.()
      if (sessionRef.current) void invoke('stop_interactive_terminal', { sessionId: sessionRef.current })
      sessionRef.current = null
      terminal.dispose()
      terminalRef.current = null
      fitRef.current = null
    }
  }, [terminalReady])

  useEffect(() => {
    if (!terminalReady || !visible || sessionRef.current) return
    const terminal = terminalRef.current
    if (!terminal) return
    terminal.clear()
    decoderRef.current = new TextDecoder()
    terminal.write('\x1b[90mStarting shell…\x1b[0m\r\n')
    let cancelled = false
    void invoke<string>('start_interactive_terminal', { cwd: cwd || null, title }).then((sessionId) => {
      if (cancelled) {
        void invoke('stop_interactive_terminal', { sessionId })
        return
      }
      sessionRef.current = sessionId
      startedCwdRef.current = cwd || ''
      terminal.clear()
      requestAnimationFrame(() => {
        fitRef.current?.fit()
        if (terminalRef.current) {
          void invoke('resize_interactive_terminal', {
            sessionId,
            cols: terminal.cols,
            rows: terminal.rows,
          })
          terminal.focus()
        }
      })
    }).catch((error) => {
      terminal.write(`\r\n\x1b[31mCould not start terminal: ${String(error)}\x1b[0m\r\n`)
    })
    return () => { cancelled = true }
  }, [terminalReady, visible, cwd])

  useEffect(() => {
    if (!terminalReady || !visible || !hostRef.current) return
    const observer = new ResizeObserver(fit)
    observer.observe(hostRef.current)
    const frame = window.requestAnimationFrame(() => {
      fit()
      terminalRef.current?.focus()
    })
    return () => {
      observer.disconnect()
      window.cancelAnimationFrame(frame)
    }
  }, [terminalReady, visible, fit])

  useEffect(() => () => resizeCleanupRef.current?.(), [])

  useEffect(() => {
    // null: this system cannot tell (Windows).
    const isIdle = () => sessionRef.current
      ? invoke<boolean | null>('interactive_terminal_idle', { sessionId: sessionRef.current }).catch(() => null)
      : Promise.resolve(null)
    const atPrompt = () => Boolean(terminalRef.current?.modes.bracketedPasteMode)

    const waitForPrompt = async () => {
      const deadline = Date.now() + PROMPT_WAIT_MS
      while (Date.now() < deadline && !(sessionRef.current && atPrompt())) await sleep(50)
      if (!sessionRef.current || !terminalRef.current) throw new Error('The terminal did not start.')
      if (await isIdle() === false) throw new Error('The terminal is still busy starting up. Try again in a moment.')
      return terminalRef.current
    }

    const handle: TerminalHandle = {
      get cwd() { return startedCwdRef.current },
      isFree: async () => {
        const terminal = terminalRef.current
        if (!terminal || !sessionRef.current || claimedRef.current || hasTypedRef.current || terminal.buffer.active.type !== 'normal') return false
        const idle = await isIdle()
        return (idle ?? atPrompt()) && !claimedRef.current
      },
      run: async (command, onUpdate) => {
        if (claimedRef.current) throw new Error('The terminal is running another command.')
        claimedRef.current = true
        try {
          const terminal = await waitForPrompt()
          const bracketed = atPrompt()
          const commandLines = command.split('\n').length
          if (commandLines > 1 && !bracketed) throw new Error('This shell takes one line at a time. Copy the lines instead.')
          await new Promise<void>(resolve => terminal.write('', resolve))
          let marker = terminal.registerMarker(0)
          let typedLines = commandLines
          const sessionId = sessionRef.current
          const promptsBefore = promptsRef.current
          const startedAt = Date.now()
          const read = (done: boolean) => terminal.buffer.active.type === 'normal'
            ? outputSince(terminal.buffer.active, marker, typedLines, done)
            : ''
          onUpdate({ status: 'running', output: '' })

          await new Promise<void>((resolve, reject) => {
            let ended = false
            let pending: ReturnType<typeof setTimeout> | undefined
            const end = (status: 'finished' | 'closed') => {
              if (ended) return
              ended = true
              clearInterval(timer)
              clearTimeout(pending)
              parsed.dispose()
              onPromptRef.current = null
              onSubmitRef.current = null
              if (terminalRef.current === terminal) onUpdate({ status, output: read(status === 'finished') })
              marker?.dispose()
              resolve()
            }
            // A program can turn bracketed paste on as well, so ask who has the terminal.
            const checkPrompt = async () => {
              if (promptsRef.current > promptsBefore && await isIdle() !== false) end('finished')
            }
            const parsed = terminal.onWriteParsed(() => {
              pending ??= setTimeout(() => {
                pending = undefined
                if (!ended) onUpdate({ status: 'running', output: read(false) })
              }, 100)
            })
            onSubmitRef.current = () => {
              onSubmitRef.current = null
              const buffer = terminal.buffer.active
              // Bash has moved to a new line by now; zsh and fish are still on the command.
              typedLines = buffer.getLine(buffer.baseY + buffer.cursorY)?.translateToString(true) ? 1 : 0
              marker?.dispose()
              marker = terminal.registerMarker(0)
            }
            onPromptRef.current = () => setTimeout(() => void checkPrompt(), 30)
            const timer = setInterval(async () => {
              if (sessionRef.current !== sessionId || terminalRef.current !== terminal) end('closed')
              else if (bracketed) void checkPrompt()
              else if (Date.now() - startedAt > 1500 && await isIdle() === true) end('finished')
            }, 1000)
            const data = bracketed ? `\x1b[200~${command.replace(/\n/g, '\r')}\x1b[201~\r` : `${command}\r`
            invoke('write_interactive_terminal', { sessionId, data }).catch(error => {
              end('closed')
              reject(error)
            })
          })
        } finally {
          claimedRef.current = false
        }
      },
    }
    return registerTerminal(id, handle)
  }, [id])

  return (
    <section
      className={`terminal-dock is-right ${visible ? 'is-open' : ''} ${page ? 'is-page' : ''} ${resizing ? 'is-resizing' : ''}`}
      style={{ '--terminal-dock-size': `${size}px` } as CSSProperties}
      aria-hidden={!visible}
    >
      {visible && !page && (
        <div
          className="terminal-dock-resize-handle"
          role="separator"
          aria-label="Resize terminal width"
          aria-orientation="vertical"
          aria-valuenow={size}
          tabIndex={0}
          onMouseDown={startResize}
          onKeyDown={resizeWithKeyboard}
        />
      )}
      {!page && (
        <header className="terminal-dock-header">
          <div className="terminal-dock-title"><span className="terminal-dock-status" />Terminal{cwd ? <span className="terminal-dock-cwd">{cwd}</span> : null}</div>
          <div className="terminal-dock-header-actions">
            <button type="button" onClick={onClose} aria-label="Close terminal" title="Close terminal">×</button>
          </div>
        </header>
      )}
      <div className="terminal-dock-surface" ref={hostRef} />
    </section>
  )
}
