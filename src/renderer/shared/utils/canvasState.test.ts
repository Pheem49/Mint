import { describe, expect, it } from 'vitest'
import { applyLineRangeEdit, computeLineDiff, injectIframeErrorBridge } from './canvasState'

describe('canvasState utilities', () => {
  it('replaces an inclusive 1-based line range cleanly', () => {
    const src = 'line 1\nline 2\nline 3\nline 4'
    const updated = applyLineRangeEdit(src, 2, 3, 'new 2\nnew 3')
    expect(updated).toBe('line 1\nnew 2\nnew 3\nline 4')
  })

  it('computes line diffs with context, removals, and additions', () => {
    const diff = computeLineDiff('a\nb\nc', 'a\nx\nc\nd')
    expect(diff.map((d) => `${d.type}:${d.text}`)).toEqual([
      'context:a',
      'remove:b',
      'add:x',
      'context:c',
      'add:d',
    ])
  })

  it('injects the runtime error bridge into HTML head or top of document', () => {
    const withHead = injectIframeErrorBridge('<html><head><title>x</title></head><body></body></html>')
    expect(withHead).toContain('__mintErrorBridge')
    expect(withHead).toContain('mint-artifact')

    const bare = injectIframeErrorBridge('<div>hello</div>')
    expect(bare.startsWith('<script>')).toBe(true)
  })
})
