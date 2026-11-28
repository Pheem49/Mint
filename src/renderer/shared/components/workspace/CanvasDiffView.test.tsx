import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it, vi } from 'vitest'
import { CanvasDiffView } from './CanvasDiffView'

describe('CanvasDiffView', () => {
  it('renders additions and removals for a proposed canvas edit', () => {
    const html = renderToStaticMarkup(
      <CanvasDiffView
        proposal={{
          startLine: 2,
          endLine: 3,
          originalText: 'const x = 1\nreturn x',
          proposedText: 'const x = 2\nif (!x) throw new Error("missing")\nreturn x',
          instruction: 'Add error handling',
        }}
        onAccept={vi.fn()}
        onReject={vi.fn()}
      />,
    )
    expect(html).toContain('Proposed Edit')
    expect(html).toContain('Lines 2–3 · Add error handling')
    expect(html).toContain('const x = 1')
    expect(html).toContain('throw new Error')
    expect(html).toContain('Accept')
    expect(html).toContain('Reject')
  })
})
