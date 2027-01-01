/**
 * Commands the user runs from a code block in the chat. They go to a terminal
 * beside the chat, and what they print comes back under the code block.
 * Only a click starts one: nothing here is reachable from a model's reply.
 */
import { createContext, useContext, useSyncExternalStore } from 'react'

export type CommandRunStatus = 'starting' | 'running' | 'finished' | 'closed' | 'failed'

export interface CommandRun {
  command: string
  status: CommandRunStatus
  output: string
  terminalId: string | null
  error?: string
}

/** One open terminal, as its panel offers it. */
export interface TerminalHandle {
  cwd: string
  /** Whether it waits at an empty prompt, so a command can be typed for the user. */
  isFree: () => Promise<boolean>
  /** Types the command and reports until it ends. Must claim the terminal at once. */
  run: (command: string, onUpdate: (update: Pick<CommandRun, 'status' | 'output'>) => void) => Promise<void>
}

/** The app window that can show terminals. Web has none. */
export interface TerminalHost {
  cwd: string
  open: () => string
  show: (terminalId: string) => void
}

const OPEN_TIMEOUT_MS = 10_000
const RUNNABLE = new Set(['bash', 'sh', 'shell', 'zsh', 'fish', 'powershell', 'pwsh', 'ps1', 'cmd', 'bat'])
// Control characters could end the paste early and hidden ones could show a
// different command than the one that runs.
const UNSAFE = /[\u0000-\u0008\u000b-\u001f\u007f-\u009f\u200b\u200e\u200f\u2028-\u202e\u2060-\u2069\ufeff]/

/** The command to type for a code block, or null when it should not get a Run button. */
export function runnableCommand(code: string, language: string): string | null {
  if (!RUNNABLE.has(language.toLowerCase().trim())) return null
  let command = code.replace(/\r\n?/g, '\n').trim()
  if (!command.includes('\n')) command = command.replace(/^\$\s+/, '')
  if (!command || command.length > 8000 || UNSAFE.test(command)) return null
  return command
}

let host: TerminalHost | null = null
const terminals = new Map<string, TerminalHandle>()
const runs = new Map<string, CommandRun>()
const listeners = new Set<() => void>()

function notify() {
  for (const listener of [...listeners]) listener()
}

function subscribe(listener: () => void) {
  listeners.add(listener)
  return () => { listeners.delete(listener) }
}

export function setTerminalHost(next: TerminalHost | null) {
  const changed = Boolean(host) !== Boolean(next)
  host = next
  if (changed) notify()
}

export function registerTerminal(id: string, handle: TerminalHandle) {
  terminals.set(id, handle)
  notify()
  return () => {
    if (terminals.get(id) !== handle) return
    terminals.delete(id)
    for (const [key, run] of runs) {
      if (run.terminalId === id && (run.status === 'starting' || run.status === 'running')) {
        runs.set(key, { ...run, status: 'closed' })
      }
    }
    notify()
  }
}

const samePath = (a: string, b: string) => a.replace(/[\\/]+$/, '') === b.replace(/[\\/]+$/, '')

async function freeTerminal(cwd: string): Promise<string | null> {
  for (const [id, handle] of [...terminals].reverse()) {
    if (samePath(handle.cwd, cwd) && await handle.isFree().catch(() => false)) return id
  }
  return null
}

function whenRegistered(id: string): Promise<TerminalHandle> {
  return new Promise((resolve, reject) => {
    const check = () => {
      const handle = terminals.get(id)
      if (!handle) return
      clearTimeout(timer)
      unsubscribe()
      resolve(handle)
    }
    const unsubscribe = subscribe(check)
    const timer = setTimeout(() => {
      unsubscribe()
      reject(new Error('The terminal did not open.'))
    }, OPEN_TIMEOUT_MS)
    check()
  })
}

export async function runInTerminal(key: string, command: string) {
  const current = host
  const previous = runs.get(key)
  if (!current || previous?.status === 'starting' || previous?.status === 'running') return
  const update = (change: Partial<CommandRun>) => {
    const run = runs.get(key)
    if (!run) return
    runs.set(key, { ...run, ...change })
    notify()
  }
  runs.set(key, { command, status: 'starting', output: '', terminalId: null })
  notify()
  try {
    const terminalId = await freeTerminal(current.cwd) ?? current.open()
    update({ terminalId })
    current.show(terminalId)
    await (await whenRegistered(terminalId)).run(command, update)
  } catch (error) {
    update({ status: 'failed', error: error instanceof Error ? error.message : String(error) })
  }
}

export function showTerminal(terminalId: string) {
  host?.show(terminalId)
}

export function isTerminalOpen(terminalId: string | null) {
  return terminalId !== null && terminals.has(terminalId)
}

/** Set around a finished reply; code elsewhere (drafts, files, plans) has no Run button. */
export const CommandRunScope = createContext<string | null>(null)

export function useCommandRun(code: string, language: string) {
  const scope = useContext(CommandRunScope)
  const available = useSyncExternalStore(subscribe, () => host !== null, () => false)
  const command = scope !== null && available ? runnableCommand(code, language) : null
  const key = `${scope}:${command}`
  const run = useSyncExternalStore(subscribe, () => runs.get(key), () => undefined)
  return { command, run, start: () => { if (command) void runInTerminal(key, command) } }
}
