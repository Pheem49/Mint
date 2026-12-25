import { describe, expect, it } from 'vitest'
import React from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { PlanCard } from './PlanCard'
import { extractToolCardPayloads } from './ToolResultCards'
import { extractPendingExitPlan, extractPlanDocument } from '../../utils/planDocument'
import type { AgentProgress } from '../../types'

describe('PlanCard and ToolResultCards plan extraction', () => {
  it('extracts planData from exit_plan_mode ToolEnd event', () => {
    const progress: AgentProgress[] = [
      {
        type: 'ToolEnd',
        data: {
          action: 'exit_plan_mode',
          input: { plan: '## Implementation Plan\n1. Step one\n2. Step two' },
          result: 'Plan approved by user',
        },
      },
    ]

    const payloads = extractToolCardPayloads(progress, 'Proceeding with the implementation.')
    expect(payloads.planData).toBe('## Implementation Plan\n1. Step one\n2. Step two')
  })

  it('extracts title and summary from arbitrary provider markdown plans', () => {
    const sample = '# Implementation Plan: Item 3\n\nEliminate avoidable token spikes in `agy / CLI` mode.\n\n## Details\n- Step 1'
    const doc = extractPlanDocument(sample)
    expect(doc.title).toBe('Implementation Plan: Item 3')
    expect(doc.summary).toBe('Eliminate avoidable token spikes in agy / CLI mode.')
  })

  it('renders compact PlanCard with extracted title, Plan badge, summary, and Proceeded pill', () => {
    const sample = '## Objectives\nInitialize the new pipeline and verify output.\n- [ ] Task 1: Initialize'
    const html = renderToStaticMarkup(<PlanCard plan={sample} />)

    expect(html).toContain('Objectives')
    expect(html).toContain('approval-badge-chip plan')
    expect(html).toContain('Plan')
    expect(html).toContain('Initialize the new pipeline and verify output.')
    expect(html).toContain('Proceeded with')
  })

  it('returns null if plan is empty', () => {
    const html = renderToStaticMarkup(<PlanCard plan="   " />)
    expect(html).toBe('')
  })

  it('extracts ExitPlanMode from real approval envelope and tracks latest revised/kept plan status', () => {
    const extracted = extractPendingExitPlan({
      token: 'tok-123',
      approval: { ExitPlanMode: { plan: '# แผนการพัฒนา\n\nรายละเอียดสั้น ๆ' } },
    })
    expect(extracted?.key).toBe('tok-123')
    expect(extracted?.doc.title).toBe('แผนการพัฒนา')

    const progress: AgentProgress[] = [
      {
        type: 'ToolEnd',
        data: {
          action: 'exit_plan_mode',
          input: { plan: '## Draft v1\nOld plan' },
          result: 'The user did not approve the plan yet and left this feedback: tighten scope',
        },
      },
      {
        type: 'ToolEnd',
        data: {
          action: 'exit_plan_mode',
          input: { plan: '## Draft v2\nUpdated plan' },
          result: 'Plan kept for review. Plan mode remains active.',
        },
      },
    ]
    const payloads = extractToolCardPayloads(progress, '')
    expect(payloads.planData).toBe('## Draft v2\nUpdated plan')
    expect(payloads.planStatus).toBe('rejected')

    const keptHtml = renderToStaticMarkup(<PlanCard plan={payloads.planData!} status={payloads.planStatus} />)
    expect(keptHtml).toContain('Plan kept for review:')
    expect(keptHtml).not.toContain('Proceeded with')
  })
})
