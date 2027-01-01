import { describe, expect, it } from 'vitest'
import { backgroundPollIntervalMs, filterScopedJobs, formatElapsed, jobOutcome, jobTitle } from './BackgroundTerminals'
import { shouldPollSessionSources } from '../../utils/useSessionSources'
import type { BackgroundJob } from '../../types'

describe('BackgroundTerminals scoping and polling optimization', () => {
  const sampleJobs: BackgroundJob[] = [
    {
      id: 'job-1',
      command: 'npm run dev',
      workspacePath: '/home/user/project-a',
      status: 'running',
      createdAt: '2026-10-21T00:00:00Z',
      exitCode: null,
    },
    {
      id: 'job-2',
      command: 'cargo build',
      workspacePath: '/home/user/project-b',
      status: 'completed',
      createdAt: '2026-10-21T00:00:00Z',
      exitCode: 0,
    },
    {
      id: 'job-3',
      command: 'vite preview',
      workspacePath: '/home/user/project-a',
      status: 'running',
      createdAt: '2026-10-21T00:00:00Z',
      exitCode: null,
    },
  ]

  it('filters scoped jobs in memory without needing a second API request', () => {
    const scopedA = filterScopedJobs(sampleJobs, '/home/user/project-a')
    expect(scopedA.map(j => j.id)).toEqual(['job-1', 'job-3'])

    const scopedB = filterScopedJobs(sampleJobs, '/home/user/project-b')
    expect(scopedB.map(j => j.id)).toEqual(['job-2'])
  })

  it('returns empty array when workspacePath is null or undefined', () => {
    expect(filterScopedJobs(sampleJobs, null)).toEqual([])
    expect(filterScopedJobs(sampleJobs, undefined)).toEqual([])
    expect(filterScopedJobs(sampleJobs, '')).toEqual([])
  })

  it('uses adaptive polling interval when background panel is closed and no jobs are running', () => {
    const idleJobs = sampleJobs.filter(j => j.status === 'completed')
    expect(backgroundPollIntervalMs(false, [])).toBe(10000)
    expect(backgroundPollIntervalMs(false, idleJobs)).toBe(10000)
    expect(backgroundPollIntervalMs(true, idleJobs)).toBe(3000)
    expect(backgroundPollIntervalMs(false, sampleJobs)).toBe(3000)
  })

  it('titles a task by its description, or the first line of its command', () => {
    const job = { ...sampleJobs[0], command: 'cd app\nnpm run dev' }
    expect(jobTitle({ ...job, title: 'Start the dev server' })).toBe('Start the dev server')
    expect(jobTitle({ ...job, title: ' ' })).toBe('cd app')
  })

  it('shows how long a task took, or how it ended', () => {
    expect([4, 181, 3720].map(formatElapsed)).toEqual(['4s', '3m 01s', '1h 02m'])
    const job = { ...sampleJobs[0], elapsedSeconds: 4 }
    expect(jobOutcome(job)).toBe('4s')
    expect(jobOutcome({ ...job, status: 'completed', exitCode: 0 })).toBe('4s')
    expect(jobOutcome({ ...job, status: 'stopped' })).toBe('Stopped')
    expect(jobOutcome({ ...job, status: 'failed', exitCode: 2 })).toBe('Exit 2')
    expect(jobOutcome({ ...job, status: 'failed', exitCode: null })).toBe('Failed')
  })

  it('polls session sources only when the Tools launcher or Sources tab is active', () => {
    expect(shouldPollSessionSources(false, null)).toBe(false)
    expect(shouldPollSessionSources(true, null)).toBe(true)
    expect(shouldPollSessionSources(true, 'sources')).toBe(true)
    expect(shouldPollSessionSources(true, 'term-1')).toBe(false)
    expect(shouldPollSessionSources(true, 'review:1')).toBe(false)
  })
})
