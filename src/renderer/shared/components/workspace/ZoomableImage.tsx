import { useEffect, useLayoutEffect, useRef, useState, type DragEvent as ReactDragEvent } from 'react'
import '../../css/zoomable-image.css'

/** Fits the image to its box; a click shows it enlarged, where dragging pans. */
export default function ZoomableImage({ src, alt, onDimensions, onDragStart }: {
  src: string
  alt: string
  onDimensions: (width: number, height: number) => void
  /** Drag-out while fitted. Enlarged, a drag pans instead. */
  onDragStart: (event: ReactDragEvent) => void
}) {
  const box = useRef<HTMLDivElement>(null)
  const image = useRef<HTMLImageElement | null>(null)
  const [width, setWidth] = useState(0)
  const focus = useRef({ x: 0.5, y: 0.5 })
  const pan = useRef<{ x: number; y: number; left: number; top: number; moved: boolean } | null>(null)
  const panned = useRef(false)
  const zoomed = width > 0

  useEffect(() => { setWidth(0) }, [src])

  const report = (element: HTMLImageElement | null) => {
    image.current = element
    if (element?.complete && element.naturalWidth) onDimensions(element.naturalWidth, element.naturalHeight)
  }

  const toggle = (clientX?: number, clientY?: number) => {
    const element = image.current
    if (!element) return
    if (zoomed) {
      setWidth(0)
      return
    }
    // The fitted picture is letterboxed inside its element.
    const rect = element.getBoundingClientRect()
    const scale = Math.min(rect.width / element.naturalWidth, rect.height / element.naturalHeight) || 1
    const shownWidth = element.naturalWidth * scale
    const shownHeight = element.naturalHeight * scale
    focus.current = {
      x: clientX === undefined ? 0.5 : (clientX - rect.left - (rect.width - shownWidth) / 2) / shownWidth,
      y: clientY === undefined ? 0.5 : (clientY - rect.top - (rect.height - shownHeight) / 2) / shownHeight,
    }
    // Actual size, or twice the fitted size for pictures that already fit.
    setWidth(Math.round(Math.max(element.naturalWidth, shownWidth * 2)))
  }

  // Keep the clicked spot in the middle once the enlarged image is laid out.
  useLayoutEffect(() => {
    const container = box.current
    const element = image.current
    if (!width || !container || !element) return
    container.scrollLeft = element.offsetLeft + element.offsetWidth * focus.current.x - container.clientWidth / 2
    container.scrollTop = element.offsetTop + element.offsetHeight * focus.current.y - container.clientHeight / 2
  }, [width])

  return (
    <div ref={box} className={`zoomable-image${zoomed ? ' is-zoomed' : ''}`}>
      <img
        ref={report}
        src={src}
        alt={alt}
        role="button"
        tabIndex={0}
        aria-pressed={zoomed}
        title={zoomed ? 'Click to fit, drag to move' : 'Click to zoom'}
        style={zoomed ? { width } : undefined}
        draggable={!zoomed}
        onDragStart={onDragStart}
        onLoad={event => onDimensions(event.currentTarget.naturalWidth, event.currentTarget.naturalHeight)}
        onClick={event => {
          if (panned.current) panned.current = false
          else toggle(event.clientX, event.clientY)
        }}
        onKeyDown={event => {
          if (event.key !== 'Enter' && event.key !== ' ') return
          event.preventDefault()
          toggle()
        }}
        onPointerDown={event => {
          panned.current = false
          if (!zoomed || event.button !== 0 || !box.current) return
          event.currentTarget.setPointerCapture(event.pointerId)
          pan.current = { x: event.clientX, y: event.clientY, left: box.current.scrollLeft, top: box.current.scrollTop, moved: false }
        }}
        onPointerMove={event => {
          const start = pan.current
          if (!start || !box.current) return
          const dx = event.clientX - start.x
          const dy = event.clientY - start.y
          if (!start.moved && Math.hypot(dx, dy) < 4) return
          start.moved = true
          box.current.scrollLeft = start.left - dx
          box.current.scrollTop = start.top - dy
        }}
        onPointerUp={() => {
          panned.current = Boolean(pan.current?.moved)
          pan.current = null
        }}
        onPointerCancel={() => { pan.current = null }}
      />
    </div>
  )
}
