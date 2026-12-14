import { createElement } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { describe, it, expect } from 'vitest'
import { SubagentStatusStrip } from './SubagentStatusStrip'
import { SubagentInspectorPanel } from './SubagentInspectorPanel'
import { activitiesFrom, subagentActivitiesFrom } from '../../utils/agentActivity'
import type { AgentProgress } from '../../types'

describe('SubagentStatusStrip & Subagent Activity Pipeline', () => {
  it('renders nothing when there are no subagents', () => {
    const html = renderToStaticMarkup(createElement(SubagentStatusStrip, { progress: [] }))
    expect(html).toBe('')
  })

  it('renders running and completed subagent cards in Antigravity style', () => {
    const progress: AgentProgress[] = [
      {
        type: 'SubagentStarted',
        data: {
          subagent: 'Standards & Codebase-Design Reviewer',
          profile: 'explorer',
          task: 'Review changes against AGENTS.md and codebase-design',
        },
      },
      {
        type: 'SubagentStarted',
        data: {
          subagent: 'Spec & Edge-Case Reviewer',
          profile: 'explorer',
          task: 'Verify Ranks 1-3 against specs',
        },
      },
      {
        type: 'SubagentFinished',
        data: {
          subagent: 'Spec & Edge-Case Reviewer',
          status: 'completed',
          elapsed_ms: 3000,
          steps: 2,
          summary_preview: 'Checked all edge cases',
        },
      },
    ]

    const html = renderToStaticMarkup(createElement(SubagentStatusStrip, { progress }))
    expect(html).toContain('subagent-status-strip')
    expect(html).toContain('1 subagent running')
    expect(html).toContain('Subagents')
    expect(html).toContain('Standards &amp; Codebase-Design Reviewer')
    expect(html).toContain('Spec &amp; Edge-Case Reviewer')
    expect(html).toContain('3s')
  })

  it('renders failed subagents with failed status and count', () => {
    const progress: AgentProgress[] = [
      {
        type: 'SubagentStarted',
        data: {
          subagent: 'debugger',
          profile: 'explorer',
          task: 'Running tests',
        },
      },
      {
        type: 'SubagentFinished',
        data: {
          subagent: 'debugger',
          status: 'failed',
          elapsed_ms: 1500,
          steps: 1,
          summary_preview: 'Tests failed with panic',
        },
      },
    ]

    const html = renderToStaticMarkup(createElement(SubagentStatusStrip, { progress }))
    expect(html).toContain('subagent-status-strip')
    expect(html).toContain('0 completed, 1 failed')
    expect(html).toContain('debugger')
    expect(html).toContain('2s')
  })

  it('emits Started ⊙ <Subagent> in parent timeline and scopes child tools to subagentActivitiesFrom', () => {
    const progress: AgentProgress[] = [
      {
        type: 'SubagentStarted',
        data: {
          subagent: 'Standards & Codebase-Design Reviewer',
          profile: 'research',
          task: 'You are Axis 1 Reviewer. Read AGENTS.md first.',
        },
      },
      {
        type: 'ToolStart',
        data: {
          callId: 'c1',
          action: 'read_file',
          input: { path: '/repo/AGENTS.md', startLine: 1, endLine: 20 },
          subagent: 'Standards & Codebase-Design Reviewer',
        },
      },
      {
        type: 'ToolEnd',
        data: {
          callId: 'c1',
          action: 'read_file',
          input: { path: '/repo/AGENTS.md', startLine: 1, endLine: 20 },
          result: '# Workspace Rules',
          status: 'success',
          elapsed_ms: 45,
          subagent: 'Standards & Codebase-Design Reviewer',
        },
      },
      {
        type: 'ToolStart',
        data: {
          callId: 'c2',
          action: 'run_shell',
          input: { command: 'git status --short', toolSummary: 'Check git status and diff stat' },
          subagent: 'Standards & Codebase-Design Reviewer',
        },
      },
    ]

    const parentView = activitiesFrom(progress)
    expect(parentView.items).toHaveLength(1)
    expect(parentView.items[0].action).toBe('subagent_spawn')
    expect(parentView.items[0].semanticVerb).toBe('Started')
    expect(parentView.items[0].target).toBe('Standards & Codebase-Design Reviewer')
    expect(parentView.items[0].state).toBe('active')

    const subView = subagentActivitiesFrom(progress, 'Standards & Codebase-Design Reviewer')
    expect(subView.items).toHaveLength(2)
    expect(subView.items[0].semanticVerb).toBe('Analyzed')
    expect(subView.items[0].lineRange).toBe('#L1-20')
    expect(subView.items[1].intentTitle).toBe('Check git status and diff stat')

    const inspectorHtml = renderToStaticMarkup(
      createElement(SubagentInspectorPanel, {
        progress,
        subagentName: 'Standards & Codebase-Design Reviewer',
        onClose: () => {},
      }),
    )
    expect(inspectorHtml).toContain('Message from Parent Agent')
    expect(inspectorHtml).toContain('AGENTS.md')
    expect(inspectorHtml).toContain('#L1-20')
    expect(inspectorHtml).toContain('Check git status and diff stat')
    expect(inspectorHtml).toContain('Working')
  })

  it('renders live subagent Thinking blocks without leaking into parent timeline, plus interactive composer and Stop button', () => {
    const progress: AgentProgress[] = [
      {
        type: 'SubagentStarted',
        data: {
          subagent: 'Co-op Scrutinize E2E Tracer',
          profile: 'research',
          task: 'Trace all code paths',
          subagentId: 'chat-1::subagent::tracer::abcd',
          background: true,
        },
      },
      {
        type: 'ExtendedThinking',
        data: {
          id: 'think-1',
          thought: 'Checked api_server routes and permissions.',
          elapsed_ms: 15000,
          subagent: 'Co-op Scrutinize E2E Tracer',
        },
      },
      {
        type: 'ThinkingDelta',
        data: {
          id: 'think-2',
          delta: 'Verifying concurrent write semaphores across rooms.',
          elapsed_ms: 28000,
          subagent: 'Co-op Scrutinize E2E Tracer',
        },
      },
    ]

    // Parent timeline must NOT contain subagent thinking blocks
    const parentView = activitiesFrom(progress)
    expect(parentView.timeline?.some((item) => item.kind === 'extendedThinking')).toBe(false)

    // Subagent timeline DOES contain both Thought for 15s and live Thinking for 28s
    const subView = subagentActivitiesFrom(progress, 'Co-op Scrutinize E2E Tracer')
    const thinkingItems = (subView.timeline ?? []).filter((item) => item.kind === 'extendedThinking')
    expect(thinkingItems).toHaveLength(2)

    const inspectorHtml = renderToStaticMarkup(
      createElement(SubagentInspectorPanel, {
        progress,
        subagentName: 'Co-op Scrutinize E2E Tracer',
        onClose: () => {},
        onStopSubagent: () => {},
        onSendSubagentMessage: () => {},
      }),
    )
    expect(inspectorHtml).toContain('Verifying concurrent write semaphores')
    expect(inspectorHtml).toContain('Steer or queue a follow-up')
    expect(inspectorHtml).toContain('Stop only this subagent')
  })
})
