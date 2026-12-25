import { describe, expect, it, vi } from 'vitest'
import { measureVirtualRow, reconcileMountedRowSizes } from './VirtualChatHistory'

function fakeRow(index: number, height: number): HTMLElement {
  return {
    getAttribute: (name: string) => (name === 'data-index' ? String(index) : null),
    getBoundingClientRect: () => ({ height }) as DOMRect,
    offsetHeight: Math.round(height),
  } as unknown as HTMLElement
}

describe('VirtualChatHistory row measurement & overlap prevention', () => {
  it('measures actual DOM height from borderBoxSize or bounding rect without rounding down', () => {
    const el = fakeRow(0, 642.2)
    expect(measureVirtualRow(el)).toBe(643)

    const entry = {
      borderBoxSize: [{ blockSize: 511.4, inlineSize: 600 }],
    } as unknown as ResizeObserverEntry
    expect(measureVirtualRow(el, entry)).toBe(512)
  })

  it('reconciles rows stuck at estimateSize after smooth scroll without touching accurate rows', () => {
    const rows = [
      fakeRow(3, 742.4), // stuck at 320px estimate -> must resize to 743
      fakeRow(4, 410.2), // already accurate within 1px -> must NOT resize
      fakeRow(5, 0),     // hidden tab (height 0) -> must NOT corrupt size
    ]
    const container = {
      querySelectorAll: () => rows,
    } as unknown as ParentNode

    const resizeItem = vi.fn()
    const updated = reconcileMountedRowSizes(
      container,
      [
        { index: 3, size: 320 },
        { index: 4, size: 411 },
        { index: 5, size: 500 },
      ],
      resizeItem,
    )

    expect(updated).toBe(1)
    expect(resizeItem).toHaveBeenCalledTimes(1)
    expect(resizeItem).toHaveBeenCalledWith(3, 743)
  })
})
