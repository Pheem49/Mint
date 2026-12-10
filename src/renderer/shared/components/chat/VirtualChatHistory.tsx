import { forwardRef, memo, useCallback, useEffect, useImperativeHandle, useLayoutEffect, useRef, useState, type ReactNode, type RefObject } from 'react'
import { defaultRangeExtractor, useVirtualizer, type Range } from '@tanstack/react-virtual'

export interface VirtualChatHistoryHandle {
  scrollToEnd: () => void
  scrollToIndex: (index: number) => void
  getTopPassedIndex: () => number | null
}

/**
 * Always measures a row's actual rendered height instead of returning stale
 * `itemSizeCache` entries when a row remounts after width changes or fast scrolling.
 */
export function measureVirtualRow(element: Element, entry?: ResizeObserverEntry): number {
  const box = entry?.borderBoxSize?.[0]
  if (box && box.blockSize > 0) {
    return Math.ceil(box.blockSize)
  }
  const rectHeight = typeof element.getBoundingClientRect === 'function'
    ? element.getBoundingClientRect().height
    : 0
  const fallbackHeight = 'offsetHeight' in element ? (element as HTMLElement).offsetHeight : 0
  return Math.ceil(rectHeight > 0 ? rectHeight : fallbackHeight)
}

/**
 * Sweeps currently mounted `.virtual-chat-row` elements after scroll/resize settles
 * and corrects any row whose virtualizer size was skipped during smooth scroll
 * (e.g. stuck at `estimateSize`) or went stale across width changes.
 */
export function reconcileMountedRowSizes(
  containerEl: ParentNode | null,
  virtualItems: ReadonlyArray<{ index: number; size: number }>,
  resizeItem: (index: number, size: number) => void,
): number {
  if (!containerEl || virtualItems.length === 0) return 0
  const sizeByIndex = new Map<number, number>()
  for (const item of virtualItems) {
    sizeByIndex.set(item.index, item.size)
  }
  let updated = 0
  const nodes = containerEl.querySelectorAll<HTMLElement>('.virtual-chat-row[data-index]')
  for (const node of nodes) {
    const idx = Number.parseInt(node.getAttribute('data-index') || '', 10)
    if (!Number.isFinite(idx)) continue
    const expected = sizeByIndex.get(idx)
    if (expected === undefined) continue
    const actual = measureVirtualRow(node)
    if (actual > 0 && Math.abs(actual - expected) > 1) {
      resizeItem(idx, actual)
      updated += 1
    }
  }
  return updated
}

interface Props {
  items: Array<{ id: string | number }>
  scrollRef: RefObject<HTMLDivElement | null>
  renderRow: (index: number) => ReactNode
  tail?: ReactNode
  hasOlder?: boolean
}

// The live turn is a measured row too: image, tool, and approval growth obey the
// same anchoring policy as history. Only the viewport and a few neighbors mount.
export const VirtualChatHistory = memo(forwardRef<VirtualChatHistoryHandle, Props>(function VirtualChatHistory({ items, scrollRef, renderRow, tail, hasOlder }, ref) {
  const container = useRef<HTMLDivElement>(null)
  const [scrollMargin, setScrollMargin] = useState(0)
  const measuredMargin = useRef<number | null>(null)
  const measuredWidth = useRef<number | null>(null)
  // Parent DOM refs attach after child layout effects. Publish the scroll host
  // after the commit so a newly mounted list always installs its observers.
  const [scrollElement, setScrollElement] = useState<HTMLDivElement | null>(null)
  useEffect(() => { setScrollElement(scrollRef.current) }, [scrollRef])
  const getItemKey = useCallback((index: number) => index < items.length ? `turn:${items[index].id}` : 'live-turn', [items])
  const hasTail = Boolean(tail)
  const rangeExtractor = useCallback((range: Range) => {
    const indexes = defaultRangeExtractor(range)
    // Approval inputs and other live controls must retain their local state
    // while the reader scrolls into history. Keep just this one extra row alive.
    if (hasTail && !indexes.includes(items.length)) indexes.push(items.length)
    return indexes
  }, [items.length, hasTail])
  const virtualizer = useVirtualizer<HTMLDivElement, HTMLDivElement>({
    count: items.length + (tail ? 1 : 0),
    getScrollElement: () => scrollElement,
    getItemKey,
    rangeExtractor,
    measureElement: measureVirtualRow,
    estimateSize: () => 320,
    overscan: 4,
    gap: 10,
    scrollMargin,
    anchorTo: 'end',
    followOnAppend: true,
    scrollEndThreshold: 48,
    useAnimationFrameWithResizeObserver: true,
  })

  useImperativeHandle(ref, () => ({
    scrollToEnd: () => virtualizer.scrollToEnd(),
    scrollToIndex: (index: number) => {
      const totalCount = items.length + (hasTail ? 1 : 0)
      if (index >= 0 && index < totalCount) {
        virtualizer.scrollToIndex(index, { align: 'start', behavior: 'smooth' })
      }
    },
    getTopPassedIndex: () => {
      const totalCount = items.length + (hasTail ? 1 : 0)
      if (!scrollElement || totalCount === 0) return null
      const top = scrollElement.scrollTop
      if (top <= 24) return null
      const virtualItems = virtualizer.getVirtualItems()
      // Hide the sticky banner whenever any turn's user prompt is already sitting
      // near the top of the viewport (for example right after jumping up to it)
      // so the previous turn's docked card never covers the target prompt.
      for (const row of virtualItems) {
        if (row.index >= totalCount) continue
        if (top >= row.start - 20 && top <= row.start + 88) {
          return null
        }
      }
      let passed: number | null = null
      for (const row of virtualItems) {
        if (row.index >= totalCount) continue
        if (row.start + 88 < top) {
          passed = row.index
        }
      }
      return passed
    },
  }), [virtualizer, scrollElement, items.length, hasTail])

  useLayoutEffect(() => {
    const scroll = scrollElement
    const list = container.current
    if (!scroll || !list) return
    let widthReconcileFrame: number | null = null
    const measureStart = () => {
      const margin = list.getBoundingClientRect().top - scroll.getBoundingClientRect().top - scroll.clientTop + scroll.scrollTop
      const previous = measuredMargin.current
      measuredMargin.current = margin
      setScrollMargin(margin)
      // A disappearing Load older button shifts the list without changing a
      // row's measured size. Compensate that prefix separately from row anchors.
      if (previous !== null && previous !== margin && scroll.scrollTop > Math.min(previous, margin)) {
        virtualizer.scrollToOffset(scroll.scrollTop + margin - previous)
      }
      // Opening/closing the Tools Panel or resizing the window changes line wrapping
      // for every off-screen turn, invalidating cached heights from the old width.
      const width = Math.round(scroll.clientWidth)
      const prevWidth = measuredWidth.current
      measuredWidth.current = width
      if (prevWidth !== null && width > 0 && Math.abs(prevWidth - width) > 1) {
        virtualizer.measure()
        if (widthReconcileFrame !== null) window.cancelAnimationFrame(widthReconcileFrame)
        widthReconcileFrame = window.requestAnimationFrame(() => {
          widthReconcileFrame = null
          reconcileMountedRowSizes(
            container.current,
            virtualizer.getVirtualItems(),
            (index, size) => virtualizer.resizeItem(index, size),
          )
        })
      }
    }
    measureStart()
    const observer = new ResizeObserver(measureStart)
    observer.observe(scroll)
    return () => {
      observer.disconnect()
      if (widthReconcileFrame !== null) window.cancelAnimationFrame(widthReconcileFrame)
    }
  }, [scrollElement, hasOlder, virtualizer])

  const virtualItems = virtualizer.getVirtualItems()
  const virtualItemsSignature = virtualItems.map((row) => `${row.index}:${Math.round(row.size)}`).join(',')

  useEffect(() => {
    if (virtualizer.isScrolling) return
    const frame = window.requestAnimationFrame(() => {
      reconcileMountedRowSizes(
        container.current,
        virtualizer.getVirtualItems(),
        (index, size) => virtualizer.resizeItem(index, size),
      )
    })
    return () => window.cancelAnimationFrame(frame)
  }, [virtualizer, virtualizer.isScrolling, virtualItemsSignature, scrollElement])

  useLayoutEffect(() => { if (scrollElement) virtualizer.scrollToEnd() }, [virtualizer, scrollElement])

  return <div ref={container} className="virtual-chat-history" style={{ position: 'relative', width: '100%', height: virtualizer.getTotalSize(), flexShrink: 0, overflowAnchor: 'none' }}>
    {virtualItems.map(row => <div key={row.key} data-index={row.index}
      ref={virtualizer.measureElement} className="virtual-chat-row"
      style={{ position: 'absolute', top: 0, left: 0, width: '100%', display: 'flow-root', transform: `translateY(${row.start - scrollMargin}px)` }}>
      {row.index < items.length ? renderRow(row.index) : tail}
    </div>)}
  </div>
}))
