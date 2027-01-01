import { afterEach, describe, expect, it, vi } from 'vitest'
import { registerTerminal, runInTerminal, runnableCommand, setTerminalHost, type TerminalHandle } from './commandRuns'

const handle = (over: Partial<TerminalHandle> = {}): TerminalHandle => ({
  cwd: '/work',
  isFree: async () => true,
  run: async (_command, onUpdate) => { onUpdate({ status: 'finished', output: 'ok' }) },
  ...over,
})

describe('runnableCommand', () => {
  it('offers shell code only, without a copied prompt sign', () => {
    expect(runnableCommand('$ npm test\n', 'bash')).toBe('npm test')
    expect(runnableCommand('a \\\n  b', 'sh')).toBe('a \\\n  b')
    expect(runnableCommand('print(1)', 'python')).toBeNull()
    expect(runnableCommand('npm test', '')).toBeNull()
    expect(runnableCommand('  \n', 'bash')).toBeNull()
  })

  it('refuses text that could run something other than what is shown', () => {
    expect(runnableCommand('echo hi\u001b[201~\nrm x', 'bash')).toBeNull()
    expect(runnableCommand('echo \u202etxt.sh', 'bash')).toBeNull()
  })
})

describe('runInTerminal', () => {
  let cleanups: Array<() => void> = []
  afterEach(() => {
    cleanups.forEach(done => done())
    cleanups = []
    setTerminalHost(null)
  })

  it('uses a free terminal of the same workspace', async () => {
    const run = vi.fn(handle().run)
    const open = vi.fn(() => 'new')
    const show = vi.fn()
    setTerminalHost({ cwd: '/work/', open, show })
    cleanups.push(registerTerminal('free', handle({ run })))
    cleanups.push(registerTerminal('busy', handle({ isFree: async () => false })))
    cleanups.push(registerTerminal('elsewhere', handle({ cwd: '/other' })))
    await runInTerminal('m1:ls', 'ls')
    expect(run).toHaveBeenCalledWith('ls', expect.any(Function))
    expect(show).toHaveBeenCalledWith('free')
    expect(open).not.toHaveBeenCalled()
  })

  it('opens a terminal when none is free, and waits for it', async () => {
    const run = vi.fn(handle().run)
    setTerminalHost({
      cwd: '/work',
      open: () => {
        setTimeout(() => cleanups.push(registerTerminal('new', handle({ run }))), 5)
        return 'new'
      },
      show: () => {},
    })
    await runInTerminal('m2:ls', 'ls')
    expect(run).toHaveBeenCalledOnce()
  })

  it('does not start a command twice while it runs', async () => {
    let finish = () => {}
    const run = vi.fn(() => new Promise<void>(resolve => { finish = resolve }))
    setTerminalHost({ cwd: '/work', open: () => 'free', show: () => {} })
    cleanups.push(registerTerminal('free', handle({ run })))
    const first = runInTerminal('m3:ls', 'ls')
    await runInTerminal('m3:ls', 'ls')
    await vi.waitFor(() => expect(run).toHaveBeenCalledOnce())
    finish()
    await first
  })
})
