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
