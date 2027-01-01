import React from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it } from 'vitest'
import { ApprovalCard } from './ApprovalCard'
import { requiresExplicitApproval } from '../../utils/approval'

describe('skill approval', () => {
  it('excludes skill proposals from session auto approval while keeping ordinary tool permissions', () => {
    expect(requiresExplicitApproval({ SkillWrite: { path: 'SKILL.md' } })).toBe(true)
    expect(requiresExplicitApproval({ WriteFile: { path: 'app.ts' } })).toBe(false)
    expect(requiresExplicitApproval(undefined)).toBe(false)
  })
  it('shows the proposed skill and diff review without offering session permission', () => {
    const html = renderToStaticMarkup(<ApprovalCard
      pendingApproval={{ approval: { SkillWrite: { path: '.agents/skills/build/SKILL.md', diff: '+Use the build command', content: 'Use the build command' } } }}
      onApproval={() => {}}
    />)
    expect(html).toContain('.agents/skills/build/SKILL.md')
    expect(html).toContain('Review')
    expect(html).toContain('Allow once')
    expect(html).toContain('Reject')
    expect(html).not.toContain('Always allow for this session')
  })

  it('renders compact plan review card with Proceed, Open in panel, and 3-way actions', () => {
    const html = renderToStaticMarkup(<ApprovalCard
      pendingApproval={{ approval: { ExitPlanMode: { plan: '## Implementation Steps\n- [ ] Step 1\n- [x] Step 2' } } }}
      onApproval={() => {}}
      onOpenPlan={() => {}}
    />)
    expect(html).toContain('Plan Review')
    expect(html).toContain('Implementation Steps')
    expect(html).toContain('Open in panel')
    expect(html).toContain('Proceed')
    expect(html).toContain('Ctrl+↵')
    expect(html).toContain('Revise with feedback...')
    expect(html).toContain('Keep plan')
    expect(html).not.toContain('Always allow for this session')
  })
})

describe('remembered approvals', () => {
  const card = (remember?: { label: string; project: boolean } | null) => renderToStaticMarkup(<ApprovalCard
    pendingApproval={{ approval: { RunShell: { command: 'npm test', mode: 'Claude CLI', background: false } }, ...(remember !== undefined && { remember }) }}
    onApproval={() => {}}
  />)

  it('names what would stop asking, in this chat or this project', () => {
    const html = card({ label: 'npm test *', project: true })
    expect(html).toContain('in this chat: npm test *')
    expect(html).toContain('in this project: npm test *')
    expect(html).not.toContain('Always allow for this session')
  })

  it('offers only once or not at all when the action must be decided every time', () => {
    const html = card(null)
    expect(html).toContain('Allow once')
    expect(html).toContain('Reject')
    expect(html).not.toContain('Always allow')
    expect(html).not.toContain('ask again')
  })

  it('says why it cannot be remembered', () => {
    const html = renderToStaticMarkup(<ApprovalCard
      pendingApproval={{ approval: { RunShell: { command: 'rm a', mode: 'Claude CLI', background: false } }, remember: null, askReason: 'rm always asks' }}
      onApproval={() => {}}
    />)
    expect(html).toContain('be remembered: rm always asks')
    expect(card({ label: 'npm test *', project: true })).not.toContain('be remembered')
  })

  it('keeps the session choice where no policy is involved', () => {
    expect(card()).toContain('Always allow for this session')
  })
})
