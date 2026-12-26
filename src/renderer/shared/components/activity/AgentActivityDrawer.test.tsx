import { describe, it, expect } from 'vitest'
// @ts-ignore react-dom/server lacks types without @types/react-dom
import { renderToStaticMarkup } from 'react-dom/server'
import React from 'react'
import { AgentActivityDrawer } from './AgentActivityDrawer'
import type { AgentProgress } from '../../types'

const render = (last: string, isOpen: boolean) => {
  const progress = [
    {
      type: 'PlanUpdated',
      data: {
        plan: {
          objective: 'Ship it',
          tasks: [
            { id: '1', title: 'Write code', status: 'completed' },
            { id: '2', title: 'Run tests', status: last },
          ],
        },
      },
    },
  ] as AgentProgress[]
  return renderToStaticMarkup(<AgentActivityDrawer progress={progress} historical isOpen={isOpen} />)
}

describe('AgentActivityDrawer plan', () => {
  it('folds a finished plan and leaves its count', () => {
    const html = render('completed', false)
    expect(html).not.toContain('plan-checklist-card')
    expect(html).toContain('📋 2/2')
    expect(render('completed', true)).toContain('plan-checklist-card')
  })

  it('keeps an unfinished plan in view, once, without a running spinner', () => {
    for (const status of ['pending', 'failed', 'in_progress']) {
      for (const isOpen of [false, true]) {
        const html = render(status, isOpen)
        expect(html.match(/plan-checklist-card/g)).toHaveLength(1)
        expect(html).not.toContain('spin 1s')
        expect(html).not.toContain('📋')
      }
    }
  })
})
