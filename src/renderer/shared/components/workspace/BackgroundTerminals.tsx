import { useEffect, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import { ChevronDown, ChevronRight, ExternalLink, GitBranch, GitMerge, Square, Trash2, X } from 'lucide-react'
import { backgroundPlatform, runtimePlatform, worktreeTasksPlatform } from '../../platform'
import type { BackgroundJob, BackgroundJobOutput, WorkspaceFileChange, WorktreeTask } from '../../types'
import './background-terminals.css'

const active = (job: BackgroundJob) => job.status === 'running' || job.status === 'stopping'
export const formatElapsed = (seconds: number): string => {
  if (seconds < 60) return `${seconds}s`
  const pad = (value: number) => value.toString().padStart(2, '0')
  if (seconds < 3600) return `${Math.floor(seconds / 60)}m ${pad(seconds % 60)}s`
  return `${Math.floor(seconds / 3600)}h ${pad(Math.floor(seconds / 60) % 60)}m`
}
export const jobTitle = (job: BackgroundJob): string => job.title?.trim() || job.command.trim().split('\n')[0]
/** How long a job took, or how it ended when that matters more. */
export const jobOutcome = (job: BackgroundJob): string => {
  if (job.status === 'stopping') return 'Stopping…'
  if (job.status === 'stopped') return 'Stopped'
  if (job.status === 'failed') return job.exitCode !== null && job.exitCode !== undefined ? `Exit ${job.exitCode}` : 'Failed'
  return formatElapsed(job.elapsedSeconds)
}
const workspaceName = (path: string) => path.split(/[\\/]/).filter(Boolean).pop() || path

export const filterScopedJobs = (jobs: BackgroundJob[], workspacePath?: string | null): BackgroundJob[] =>
  workspacePath ? jobs.filter(job => job.workspacePath === workspacePath) : []

export const backgroundPollIntervalMs = (open: boolean, jobs: BackgroundJob[]): number =>
  open || jobs.some(active) ? 3000 : 10000

export function BackgroundTerminals({ workspacePath, panelTarget, onCountChange, onOpenTaskChat }: {
  workspacePath?: string | null; panelTarget: HTMLElement | null; onCountChange: (count: number) => void; onOpenTaskChat?: (task: WorktreeTask) => void
}) {
  const [jobs, setJobs] = useState<BackgroundJob[]>([])
  const [scope, setScope] = useState<{ workspace: string | null | undefined; ids: Set<string> }>({ workspace: undefined, ids: new Set() })
  const open = Boolean(panelTarget)
  const openRef = useRef(open)
  openRef.current = open
  const jobsRef = useRef(jobs)
  jobsRef.current = jobs
  const [all, setAll] = useState(false)
  const [selected, setSelected] = useState<string | null>(null)
  const [output, setOutput] = useState<BackgroundJobOutput | null>(null)
  const [error, setError] = useState('')
  const [actionError, setActionError] = useState('')
  const [loading, setLoading] = useState(true)
  const [notice, setNotice] = useState('')
  const [follow, setFollow] = useState(true)
  const [showFinished, setShowFinished] = useState(true)
  const [pending, setPending] = useState<Set<string>>(new Set())
  const [worktreeTasks, setWorktreeTasks] = useState<WorktreeTask[]>([])
  const [taskPrompt, setTaskPrompt] = useState('')
  const [selectedTaskId, setSelectedTaskId] = useState<string | null>(null)
  const [taskDiff, setTaskDiff] = useState<WorkspaceFileChange[] | null>(null)
  const log = useRef<HTMLDivElement>(null)
  const statuses = useRef(new Map<string, string>())
  const taskStatuses = useRef(new Map<string, string>())

  useEffect(() => {
    let disposed = false
    let busy = false
    let timer: ReturnType<typeof window.setTimeout> | undefined
    setLoading(true)
    const scheduleNext = (latestJobs: BackgroundJob[]) => {
      if (disposed) return
      if (timer !== undefined) window.clearTimeout(timer)
      timer = window.setTimeout(() => void refresh(), backgroundPollIntervalMs(openRef.current, latestJobs))
    }
    const refresh = async () => {
      if (busy || document.hidden) {
        scheduleNext(jobsRef.current)
        return
      }
      busy = true
      let latestJobs = jobsRef.current
      try {
        const next = await backgroundPlatform.list()
        if (disposed) return
        latestJobs = next
        const scoped = filterScopedJobs(next, workspacePath)
        let message = ''
        for (const job of next) {
          const previous = statuses.current.get(job.id)
          if (previous && (previous === 'running' || previous === 'stopping') && !active(job)) {
            message = `${jobTitle(job)}: ${job.status}${job.exitCode ? ` (exit ${job.exitCode})` : ''}`
          }
          statuses.current.set(job.id, job.status)
        }
        if (message) setNotice(message)
        setJobs(next)
        setScope({ workspace: workspacePath, ids: new Set(scoped.map(job => job.id)) })
        setError('')

        try {
          const nextTasks = await worktreeTasksPlatform.list(all ? undefined : workspacePath || undefined)
          if (!disposed) {
            for (const task of nextTasks) {
              const prev = taskStatuses.current.get(task.id)
              if (prev === 'running' && (task.status === 'needs_review' || task.status === 'failed')) {
                setNotice(`Worktree task ${task.id}: ${task.status}`)
              }
              taskStatuses.current.set(task.id, task.status)
            }
            setWorktreeTasks(nextTasks)
          }
        } catch {
          // Worktree tasks API is optional in unit test mocks.
        }
      } catch (cause) {
        if (!disposed) {
          const message = String(cause)
          setError(`Status unavailable · ${message}`)
          if (/401:|403:/.test(message)) { latestJobs = []; setJobs([]); setOutput(null); statuses.current.clear() }
        }
      } finally {
        busy = false
        if (!disposed) {
          setLoading(false)
          scheduleNext(latestJobs)
        }
      }
    }
    void refresh()
    const resume = () => { if (!document.hidden) void refresh() }
    document.addEventListener('visibilitychange', resume)
    return () => {
      disposed = true
      if (timer !== undefined) window.clearTimeout(timer)
      document.removeEventListener('visibilitychange', resume)
    }
  }, [workspacePath, open])

  useEffect(() => {
    if (!open || !selected) { setOutput(null); return }
    let disposed = false
    let busy = false
    setOutput(null)
    setActionError('')
    setFollow(true)
    const refresh = async () => {
      if (busy || document.hidden) return
      busy = true
      try {
        const next = await backgroundPlatform.output(selected)
        if (!disposed) { setOutput(next); setActionError('') }
      } catch (cause) { if (!disposed) setActionError(String(cause)) }
      finally { busy = false }
    }
    void refresh()
    const timer = window.setInterval(() => void refresh(), 1000)
    document.addEventListener('visibilitychange', refresh)
    return () => { disposed = true; window.clearInterval(timer); document.removeEventListener('visibilitychange', refresh) }
  }, [open, selected])

  useEffect(() => { if (follow && log.current) log.current.scrollTop = log.current.scrollHeight }, [output, follow])
  useEffect(() => { if (!notice) return; const timer = window.setTimeout(() => setNotice(''), 6000); return () => window.clearTimeout(timer) }, [notice])
  useEffect(() => {
    setSelected(null)
    setAll(false)
  }, [workspacePath])

  const current = jobs.filter(job => scope.workspace === workspacePath && scope.ids.has(job.id))
  const count = current.filter(active).length
  useEffect(() => { onCountChange(count) }, [count, onCountChange])
  const visible = all ? jobs : current
  const openServer = async (url: string) => {
    setActionError('')
    try {
      if (runtimePlatform.isTauriRuntime()) {
        const { invoke } = await import('@tauri-apps/api/core')
        await invoke('run_desktop_action', { action: { type: 'open_url', target: url } })
      } else {
        const opened = window.open(url, '_blank', 'noopener,noreferrer')
        if (!opened) throw new Error('The browser blocked the new tab')
      }
    } catch (cause) {
      setActionError(`Could not open browser: ${String(cause)}`)
    }
  }
  const stop = async (job: BackgroundJob) => {
    setPending(previous => new Set(previous).add(job.id))
    setActionError('')
    try {
      const next = await backgroundPlatform.stop(job.id)
      setJobs(previous => previous.map(item => item.id === job.id ? next : item))
    } catch (cause) { setActionError(String(cause)) }
    finally { setPending(previous => { const next = new Set(previous); next.delete(job.id); return next }) }
  }
  const remove = async (job: BackgroundJob) => {
    setPending(previous => new Set(previous).add(job.id))
    setActionError('')
    try {
      await backgroundPlatform.delete(job.id)
      setJobs(previous => previous.filter(item => item.id !== job.id))
      if (selected === job.id) setSelected(null)
      statuses.current.delete(job.id)
    } catch (cause) { setActionError(String(cause)) }
    finally { setPending(previous => { const next = new Set(previous); next.delete(job.id); return next }) }
  }
  const clearFinished = async () => {
    setActionError('')
    const removed = new Set<string>()
    for (const job of visible.filter(item => !active(item))) {
      try {
        await backgroundPlatform.delete(job.id)
        removed.add(job.id)
        statuses.current.delete(job.id)
      } catch (cause) { setActionError(String(cause)) }
    }
    setJobs(previous => previous.filter(item => !removed.has(item.id)))
    setSelected(previous => previous && removed.has(previous) ? null : previous)
  }
  const canOpen = Boolean(runtimePlatform.isTauriRuntime()) || ['localhost', '127.0.0.1', '[::1]'].includes(window.location.hostname)

  const startWorktree = async () => {
    const prompt = taskPrompt.trim()
    if (!prompt || !workspacePath) return
    setActionError('')
    try {
      const created = await worktreeTasksPlatform.start(workspacePath, prompt)
      setWorktreeTasks(prev => [created, ...prev])
      setTaskPrompt('')
      setNotice(`Started worktree task ${created.id} (${created.branchName})`)
    } catch (cause) {
      setActionError(String(cause))
    }
  }

  const viewTaskDiff = async (taskId: string) => {
    setActionError('')
    setSelectedTaskId(taskId)
    try {
      const changes = await worktreeTasksPlatform.diff(taskId)
      setTaskDiff(changes)
    } catch (cause) {
      setActionError(String(cause))
    }
  }

  const mergeTask = async (taskId: string) => {
    setActionError('')
    setPending(prev => new Set(prev).add(taskId))
    try {
      const outcome = await worktreeTasksPlatform.merge(taskId)
      setWorktreeTasks(prev => prev.map(t => t.id === taskId ? { ...t, status: 'merged' } : t))
      if (selectedTaskId === taskId) { setSelectedTaskId(null); setTaskDiff(null) }
      setNotice(`Merged worktree task ${taskId} (${outcome.filesChanged} files)`)
    } catch (cause) {
      setActionError(String(cause))
    } finally {
      setPending(prev => { const next = new Set(prev); next.delete(taskId); return next })
    }
  }

  const discardTask = async (taskId: string) => {
    setActionError('')
    setPending(prev => new Set(prev).add(taskId))
    try {
      await worktreeTasksPlatform.discard(taskId)
      setWorktreeTasks(prev => prev.map(t => t.id === taskId ? { ...t, status: 'discarded' } : t))
      if (selectedTaskId === taskId) { setSelectedTaskId(null); setTaskDiff(null) }
    } catch (cause) {
      setActionError(String(cause))
    } finally {
      setPending(prev => { const next = new Set(prev); next.delete(taskId); return next })
    }
  }

  const cancelTask = async (taskId: string) => {
    setActionError('')
    setPending(prev => new Set(prev).add(taskId))
    try {
      await worktreeTasksPlatform.cancel(taskId)
      setWorktreeTasks(prev => prev.map(t => t.id === taskId ? { ...t, status: 'failed', error: 'Cancelled by user' } : t))
    } catch (cause) {
      setActionError(String(cause))
    } finally {
      setPending(prev => { const next = new Set(prev); next.delete(taskId); return next })
    }
  }

  const visibleTasks = all ? worktreeTasks : (workspacePath ? worktreeTasks.filter(t => t.repoRoot === workspacePath) : worktreeTasks)

  const newestFirst = [...visible].reverse()
  const running = newestFirst.filter(active)
  const finished = newestFirst.filter(job => !active(job))

  const renderOutput = (job: BackgroundJob) => {
    if (!output || output.id !== job.id) return <p>{actionError ? 'Output unavailable.' : 'Loading output…'}</p>
    if (!output.stdout && !output.stderr) {
      return <p>{active(job) ? (job.source ? `Output appears when ${job.source} finishes this command.` : 'No output yet.') : 'No output.'}</p>
    }
    return <>
      {output.truncated && <p>Older output was truncated.</p>}
      {output.stdout && <pre>{output.stdout}</pre>}
      {output.stderr && <pre className="is-stderr">{output.stderr}</pre>}
    </>
  }

  const renderJob = (job: BackgroundJob) => {
    const expanded = selected === job.id
    const title = jobTitle(job)
    return <article key={job.id} className={`background-terminal-job${expanded ? ' is-expanded' : ''}`}>
      <div className="background-terminal-job-heading">
        <button type="button" className="background-terminal-toggle" aria-expanded={expanded} onClick={() => setSelected(expanded ? null : job.id)}>
          <span className="background-terminal-title" title={title}>{title}</span>
          {expanded ? <ChevronDown size={14} aria-hidden="true" /> : <ChevronRight size={14} aria-hidden="true" />}
        </button>
        <span className={`background-terminal-state ${job.status}`}>{pending.has(job.id) && active(job) ? 'Stopping…' : jobOutcome(job)}</span>
        {active(job)
          ? <button type="button" className="background-terminal-icon background-terminal-stop" aria-label={`Stop ${title}`} title="Stop" disabled={Boolean(error) || pending.has(job.id) || job.status === 'stopping'} onClick={() => void stop(job)}><Square size={11} fill="currentColor" aria-hidden="true" /></button>
          : <button type="button" className="background-terminal-icon background-terminal-delete" aria-label={`Remove ${title}`} title="Remove" disabled={pending.has(job.id)} onClick={() => void remove(job)}><X size={13} aria-hidden="true" /></button>}
      </div>
      {job.serverUrl && <div className="background-terminal-actions">{canOpen
        ? <button type="button" onClick={() => void openServer(job.serverUrl!)}><ExternalLink size={12} aria-hidden="true" /> {job.serverUrl}</button>
        : <small>Backend-local address: {job.serverUrl} · unavailable from this device</small>}</div>}
      {expanded && <>
        <code className="background-terminal-command">$ {job.command}</code>
        {job.error && <small className="background-terminal-error">{job.error}</small>}
        <div ref={log} className="background-terminal-log" aria-label={`Output of ${title}`} tabIndex={0}
          onWheel={event => { if (event.deltaY < 0) setFollow(false) }}
          onKeyDown={event => { if (['PageUp', 'ArrowUp', 'Home'].includes(event.key)) setFollow(false) }}
          onScroll={event => {
            const element = event.currentTarget
            setFollow(element.scrollHeight - element.scrollTop - element.clientHeight <= 30)
          }}>{renderOutput(job)}</div>
        <small>{[job.source, job.id, all ? workspaceName(job.workspacePath) : null, job.cwd].filter(Boolean).join(' · ')}</small>
      </>}
    </article>
  }

  return <>
    {notice && <span className="background-task-announcement" role="status">{notice}</span>}
    {panelTarget && createPortal(<section className="background-terminals background-terminal-panel" aria-label="Background tasks">
      <header className="background-terminal-panel-header">
        <label className="background-terminal-filter"><input type="checkbox" checked={all} onChange={event => { setAll(event.target.checked); setSelected(null) }} /> All workspaces</label>
        <button type="button" className="background-terminal-icon background-terminal-clear" aria-label="Clear finished tasks" title="Clear finished tasks" disabled={!finished.length} onClick={() => void clearFinished()}><Trash2 size={14} aria-hidden="true" /></button>
      </header>
      {workspacePath && (
        <form className="background-worktree-form" onSubmit={e => { e.preventDefault(); void startWorktree() }}>
          <input
            type="text"
            value={taskPrompt}
            onChange={e => setTaskPrompt(e.target.value)}
            placeholder="Start autonomous worktree task…"
            aria-label="New worktree task prompt"
          />
          <button type="submit" disabled={!taskPrompt.trim()}>Run</button>
        </form>
      )}
      {error && <p role="status" className="background-terminal-error">{error}</p>}
      {actionError && <p role="alert" className="background-terminal-error">{actionError}</p>}
      <div className="background-terminal-list">
        {!visible.length && !visibleTasks.length && <div className="background-terminal-empty" role="status">
          <span aria-hidden="true">›_</span>
          <strong>{loading ? 'Loading tasks…' : error ? 'Waiting for connection…' : 'No background tasks'}</strong>
          {!loading && !error && <small>Commands that take a while appear here, whether Mint or a provider CLI runs them.</small>}
        </div>}
        {visibleTasks.map(task => <article key={`wt-${task.id}`} className="background-terminal-job">
          <div className="background-terminal-job-heading">
            <strong style={{ display: 'inline-flex', alignItems: 'center', gap: 4 }}><GitBranch size={13} aria-hidden="true" /> {task.id}</strong>
            <span className={`background-terminal-state ${task.status}`}>{task.status}</span>
          </div>
          <code title={task.prompt}>{task.prompt}</code>
          <small>{task.branchName} → {task.baseBranch}</small>
          {task.summary && <small>{task.summary.slice(0, 180)}{task.summary.length > 180 ? '…' : ''}</small>}
          {task.error && <small className="background-terminal-error">{task.error}</small>}
          <div className="background-terminal-actions">
            {(task.status === 'needs_review' || task.status === 'failed') && (
              <button type="button" onClick={() => void viewTaskDiff(task.id)}>View diff</button>
            )}
            <button
              type="button"
              onClick={() => {
                if (onOpenTaskChat) {
                  onOpenTaskChat(task)
                } else {
                  window.dispatchEvent(new CustomEvent('mint:open-worktree-chat', { detail: task }))
                  setNotice(`Opened worktree task ${task.id} (${task.branchName})`)
                }
              }}
            >
              Open in Chat
            </button>
            {task.status === 'needs_review' && (
              <button type="button" disabled={pending.has(task.id)} onClick={() => void mergeTask(task.id)}>
                <GitMerge size={13} aria-hidden="true" /> Merge
              </button>
            )}
            {task.status === 'running' && (
              <button type="button" className="background-terminal-stop" disabled={pending.has(task.id)} onClick={() => void cancelTask(task.id)}>Cancel</button>
            )}
            {task.status !== 'merged' && task.status !== 'discarded' && (
              <button type="button" className="background-terminal-delete" disabled={pending.has(task.id)} onClick={() => void discardTask(task.id)} title="Discard worktree">
                <Trash2 size={14} aria-hidden="true" />
              </button>
            )}
          </div>
        </article>)}
        {running.length > 0 && <h3 className="background-terminal-group">Running {running.length}</h3>}
        {running.map(renderJob)}
        {finished.length > 0 && <h3 className="background-terminal-group">
          <button type="button" aria-expanded={showFinished} onClick={() => setShowFinished(!showFinished)}>Finished {finished.length} {showFinished ? <ChevronDown size={13} aria-hidden="true" /> : <ChevronRight size={13} aria-hidden="true" />}</button>
        </h3>}
        {showFinished && finished.map(renderJob)}
      </div>
      {selectedTaskId && (
        <section aria-label={`Diff for ${selectedTaskId}`} className="background-terminal-output">
          <header>
            <strong>{selectedTaskId} · diff</strong>
            <button type="button" aria-label="Close diff" onClick={() => { setSelectedTaskId(null); setTaskDiff(null) }}><X size={14} aria-hidden="true" /></button>
          </header>
          <div className="background-terminal-log">
            {!taskDiff ? 'Loading diff…' : taskDiff.length === 0 ? 'No changes in worktree.' : taskDiff.map(ch => (
              <div key={ch.path} style={{ marginBottom: 8 }}>
                <strong>{ch.path}</strong> (+{ch.additions} / -{ch.deletions})
                {ch.hunks.map((h, idx) => (
                  <pre key={idx} style={{ whiteSpace: 'pre-wrap', fontSize: 11 }}>{h.newText || h.oldText}</pre>
                ))}
              </div>
            ))}
          </div>
        </section>
      )}
    </section>, panelTarget)}
  </>
}
