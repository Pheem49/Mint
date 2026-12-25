import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type PointerEvent as ReactPointerEvent,
} from 'react'
import { createPortal } from 'react-dom'
import {
  AlertTriangle,
  Check,
  Code2,
  Copy,
  Download,
  Eye,
  Maximize2,
  Minus,
  Plus,
  RotateCcw,
  Scan,
  Workflow,
  X,
} from 'lucide-react'
import { ChatCodeBlock } from '../chat/ChatCodeBlock'
import {
  buildMermaidInitConfig,
  detectMermaidDiagramMeta,
  normalizeMermaidSvg,
  readCurrentThemeSignature,
  type NormalizedMermaidSvg,
} from './mermaidTheme'
import '../../css/mermaid-card.css'

let diagramCounter = 0

// `mermaid.initialize()` + `mermaid.render()` mutate shared state on the single
// imported `mermaid` module. Serialize every card's render through one queue so
// only one initialize()+render() pair is ever in flight at a time.
let renderQueue: Promise<unknown> = Promise.resolve()
function enqueueMermaidRender<T>(task: () => Promise<T>): Promise<T> {
  const run = renderQueue.then(task, task)
  renderQueue = run.then(
    () => undefined,
    () => undefined,
  )
  return run
}

const MAX_CACHE_ENTRIES = 64
const svgCache = new Map<string, NormalizedMermaidSvg>()

function cacheKey(code: string): string {
  const sig = readCurrentThemeSignature()
  return `${sig.theme}::${sig.accent}::${sig.accentMode}::${code}`
}

function setCachedSvg(key: string, value: NormalizedMermaidSvg): void {
  if (svgCache.has(key)) svgCache.delete(key)
  svgCache.set(key, value)
  if (svgCache.size > MAX_CACHE_ENTRIES) {
    const oldest = svgCache.keys().next().value
    if (oldest !== undefined) svgCache.delete(oldest)
  }
}

// Sweep any stray throwaway render/measurement containers Mermaid parked on <body>.
function cleanupOrphanMermaidNodes(): void {
  if (typeof document === 'undefined') return
  document
    .querySelectorAll('[id^="dmermaid-diagram-"], [id^="mermaid-diagram-"]')
    .forEach((el) => {
      if (el.parentElement === document.body) el.remove()
    })
}

let sharedThemeObserver: MutationObserver | null = null
const themeSubscribers = new Set<() => void>()

export function subscribeThemeChanges(listener: () => void): () => void {
  themeSubscribers.add(listener)
  if (
    !sharedThemeObserver &&
    typeof MutationObserver !== 'undefined' &&
    typeof document !== 'undefined' &&
    document.documentElement
  ) {
    sharedThemeObserver = new MutationObserver(() => {
      themeSubscribers.forEach((fn) => fn())
    })
    sharedThemeObserver.observe(document.documentElement, {
      attributeFilter: ['data-theme', 'data-accent', 'data-accent-mode'],
    })
  }
  return () => {
    themeSubscribers.delete(listener)
    if (themeSubscribers.size === 0 && sharedThemeObserver) {
      sharedThemeObserver.disconnect()
      sharedThemeObserver = null
    }
  }
}

type Status = 'loading' | 'ready' | 'error'
type ViewMode = 'diagram' | 'code'

const MIN_SCALE = 0.08
const MAX_SCALE = 4.5
const ZOOM_STEP = 1.25

interface Transform {
  x: number
  y: number
  scale: number
}

interface StageProps {
  rendered: NormalizedMermaidSvg
  fullscreen?: boolean
  onRequestFullscreen?: () => void
}

function MermaidStage({ rendered, fullscreen = false, onRequestFullscreen }: StageProps) {
  const stageRef = useRef<HTMLDivElement>(null)
  const dragRef = useRef<{
    pointerId: number
    startX: number
    startY: number
    originX: number
    originY: number
  } | null>(null)
  const userAdjustedRef = useRef(false)

  const [dragging, setDragging] = useState(false)
  const [stageHeight, setStageHeight] = useState<number>(() =>
    fullscreen ? 0 : Math.max(200, Math.min(440, rendered.height + 56)),
  )
  const [transform, setTransform] = useState<Transform>({ x: 24, y: 24, scale: 1 })

  const computeFitTransform = useCallback(
    (containerWidth: number, containerHeight: number): Transform => {
      const pad = fullscreen ? 40 : 24
      const availW = Math.max(80, containerWidth - pad * 2)
      const availH = Math.max(80, containerHeight - pad * 2)
      const fitScale = Math.max(
        MIN_SCALE,
        Math.min(availW / rendered.width, availH / rendered.height, 1),
      )
      const x = (containerWidth - rendered.width * fitScale) / 2
      const y = (containerHeight - rendered.height * fitScale) / 2
      return { x, y, scale: fitScale }
    },
    [fullscreen, rendered.height, rendered.width],
  )

  const fitToStage = useCallback(() => {
    const el = stageRef.current
    if (!el) return
    const rect = el.getBoundingClientRect()
    if (rect.width <= 0 || rect.height <= 0) return
    userAdjustedRef.current = false
    setTransform(computeFitTransform(rect.width, rect.height))
  }, [computeFitTransform])

  const resetToActualSize = useCallback(() => {
    const el = stageRef.current
    if (!el) return
    const rect = el.getBoundingClientRect()
    userAdjustedRef.current = true
    const scale = 1
    const x = Math.min(24, (rect.width - rendered.width * scale) / 2)
    const y = Math.min(24, (rect.height - rendered.height * scale) / 2)
    setTransform({
      x: rect.width > rendered.width ? (rect.width - rendered.width) / 2 : x,
      y: rect.height > rendered.height ? (rect.height - rendered.height) / 2 : y,
      scale,
    })
  }, [rendered.height, rendered.width])

  const zoomAtPoint = useCallback((factor: number, clientX?: number, clientY?: number) => {
    const el = stageRef.current
    if (!el) return
    const rect = el.getBoundingClientRect()
    const pivotX = clientX !== undefined ? clientX - rect.left : rect.width / 2
    const pivotY = clientY !== undefined ? clientY - rect.top : rect.height / 2

    userAdjustedRef.current = true
    setTransform((prev) => {
      const nextScale = Math.max(MIN_SCALE, Math.min(MAX_SCALE, prev.scale * factor))
      const ratio = nextScale / prev.scale
      return {
        scale: nextScale,
        x: pivotX - (pivotX - prev.x) * ratio,
        y: pivotY - (pivotY - prev.y) * ratio,
      }
    })
  }, [])

  // Fit on mount, on rendered SVG change, and whenever the container resizes
  useEffect(() => {
    userAdjustedRef.current = false
    const el = stageRef.current
    if (!el) return

    const syncLayout = () => {
      const rect = el.getBoundingClientRect()
      if (rect.width <= 0) return

      let targetHeight = rect.height
      if (!fullscreen) {
        const widthFit = Math.min(1, Math.max(0.2, (rect.width - 48) / rendered.width))
        const desiredHeight = Math.max(200, Math.min(460, Math.ceil(rendered.height * widthFit + 56)))
        setStageHeight(desiredHeight)
        targetHeight = desiredHeight
      }

      if (!userAdjustedRef.current && targetHeight > 0) {
        setTransform(computeFitTransform(rect.width, targetHeight))
      }
    }

    syncLayout()

    if (typeof ResizeObserver === 'undefined') return
    const ro = new ResizeObserver(syncLayout)
    ro.observe(el)
    return () => ro.disconnect()
  }, [computeFitTransform, fullscreen, rendered.height, rendered.width, rendered.svg])

  // Keyboard zoom shortcuts inside fullscreen modal
  useEffect(() => {
    if (!fullscreen) return
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === '+' || e.key === '=') {
        e.preventDefault()
        zoomAtPoint(ZOOM_STEP)
      } else if (e.key === '-') {
        e.preventDefault()
        zoomAtPoint(1 / ZOOM_STEP)
      } else if (e.key === '0') {
        e.preventDefault()
        fitToStage()
      }
    }
    window.addEventListener('keydown', onKeyDown)
    return () => window.removeEventListener('keydown', onKeyDown)
  }, [fitToStage, fullscreen, zoomAtPoint])

  const handlePointerDown = (e: ReactPointerEvent<HTMLDivElement>) => {
    if (e.button !== 0) return
    if ((e.target as HTMLElement).closest('.mermaid-hud')) return
    e.currentTarget.setPointerCapture(e.pointerId)
    dragRef.current = {
      pointerId: e.pointerId,
      startX: e.clientX,
      startY: e.clientY,
      originX: transform.x,
      originY: transform.y,
    }
    userAdjustedRef.current = true
    setDragging(true)
  }

  const handlePointerMove = (e: ReactPointerEvent<HTMLDivElement>) => {
    const drag = dragRef.current
    if (!drag || drag.pointerId !== e.pointerId) return
    const dx = e.clientX - drag.startX
    const dy = e.clientY - drag.startY
    setTransform((prev) => ({
      ...prev,
      x: drag.originX + dx,
      y: drag.originY + dy,
    }))
  }

  const endDrag = (e: ReactPointerEvent<HTMLDivElement>) => {
    const drag = dragRef.current
    if (!drag || drag.pointerId !== e.pointerId) return
    dragRef.current = null
    setDragging(false)
    if (e.currentTarget.hasPointerCapture(e.pointerId)) {
      e.currentTarget.releasePointerCapture(e.pointerId)
    }
  }

  // Attach a non-passive wheel listener so preventDefault() genuinely blocks browser
  // pinch/Ctrl+scroll zoom (inline) and background scroll (fullscreen) without warnings.
  useEffect(() => {
    const el = stageRef.current
    if (!el) return
    const onWheel = (e: WheelEvent) => {
      if (!fullscreen && !e.ctrlKey && !e.metaKey) return
      e.preventDefault()
      const factor = e.deltaY < 0 ? 1.14 : 1 / 1.14
      zoomAtPoint(factor, e.clientX, e.clientY)
    }
    el.addEventListener('wheel', onWheel, { passive: false })
    return () => el.removeEventListener('wheel', onWheel)
  }, [fullscreen, zoomAtPoint])

  const handleDoubleClick = (e: React.MouseEvent<HTMLDivElement>) => {
    if ((e.target as HTMLElement).closest('.mermaid-hud')) return
    if (fullscreen) {
      fitToStage()
    } else if (onRequestFullscreen) {
      onRequestFullscreen()
    }
  }

  const zoomPercent = Math.round(transform.scale * 100)

  return (
    <div
      ref={stageRef}
      className={`mermaid-stage${dragging ? ' is-dragging' : ''}`}
      style={fullscreen ? undefined : { height: `${stageHeight}px` }}
      onPointerDown={handlePointerDown}
      onPointerMove={handlePointerMove}
      onPointerUp={endDrag}
      onPointerCancel={endDrag}
      onDoubleClick={handleDoubleClick}
      role="region"
      aria-label="Interactive diagram canvas"
    >
      <div
        className="mermaid-stage-canvas"
        style={{
          transform: `translate3d(${transform.x}px, ${transform.y}px, 0) scale(${transform.scale})`,
        }}
      >
        <div
          className="mermaid-stage-svg"
          // eslint-disable-next-line react/no-danger
          dangerouslySetInnerHTML={{ __html: rendered.svg }}
        />
      </div>

      <span className="mermaid-stage-hint" aria-hidden="true">
        {fullscreen ? 'Scroll to zoom · Drag to pan · Esc to close' : 'Drag to pan · Ctrl+Scroll to zoom · Double-click to expand'}
      </span>

      <div className="mermaid-hud" role="toolbar" aria-label="Diagram zoom controls">
        <button
          type="button"
          className="mermaid-hud-btn"
          onClick={() => zoomAtPoint(1 / ZOOM_STEP)}
          title="Zoom out"
          aria-label="Zoom out"
        >
          <Minus size={13} strokeWidth={2.2} />
        </button>
        <button
          type="button"
          className="mermaid-hud-btn"
          onClick={fitToStage}
          title="Fit diagram to view"
          aria-label={`Zoom ${zoomPercent}%, click to fit`}
        >
          {zoomPercent}%
        </button>
        <button
          type="button"
          className="mermaid-hud-btn"
          onClick={() => zoomAtPoint(ZOOM_STEP)}
          title="Zoom in"
          aria-label="Zoom in"
        >
          <Plus size={13} strokeWidth={2.2} />
        </button>
        <span className="mermaid-hud-divider" aria-hidden="true" />
        <button
          type="button"
          className="mermaid-hud-btn"
          onClick={Math.abs(transform.scale - 1) < 0.04 ? fitToStage : resetToActualSize}
          title={Math.abs(transform.scale - 1) < 0.04 ? 'Fit to view' : 'Actual size (100%)'}
          aria-label={Math.abs(transform.scale - 1) < 0.04 ? 'Fit to view' : 'Actual size (100%)'}
        >
          {Math.abs(transform.scale - 1) < 0.04 ? <Scan size={13} strokeWidth={2} /> : '1:1'}
        </button>
      </div>
    </div>
  )
}

export default function MermaidCard({ code }: { code: string }) {
  const meta = useMemo(() => detectMermaidDiagramMeta(code), [code])

  const [status, setStatus] = useState<Status>('loading')
  const [rendered, setRendered] = useState<NormalizedMermaidSvg | null>(null)
  const [errorMessage, setErrorMessage] = useState<string | null>(null)
  const [viewMode, setViewMode] = useState<ViewMode>('diagram')
  const [expanded, setExpanded] = useState(false)
  const [copied, setCopied] = useState(false)
  const [retryCount, setRetryCount] = useState(0)

  useEffect(() => {
    let cancelled = false
    let debounceTimer: ReturnType<typeof setTimeout> | null = null

    async function renderDiagram(bypassCache = false) {
      const key = cacheKey(code)
      if (!bypassCache) {
        const cached = svgCache.get(key)
        if (cached) {
          setRendered(cached)
          setErrorMessage(null)
          setStatus('ready')
          return
        }
      }

      // Let the browser paint before Mermaid's synchronous layout pass runs
      await new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve)))
      if (cancelled) return

      try {
        const result = await enqueueMermaidRender(async () => {
          const mermaid = (await import('mermaid')).default
          const config = buildMermaidInitConfig(readCurrentThemeSignature())
          mermaid.initialize(config)
          const parsed = await mermaid.parse(code, { suppressErrors: true })
          if (!parsed) throw new Error('Invalid Mermaid syntax')
          return mermaid.render(`mermaid-diagram-${++diagramCounter}`, code)
        })
        if (cancelled) return
        const normalized = normalizeMermaidSvg(result.svg)
        setCachedSvg(key, normalized)
        setRendered(normalized)
        setErrorMessage(null)
        setStatus('ready')
      } catch (err) {
        console.error('Mermaid render failed:', err)
        cleanupOrphanMermaidNodes()
        if (!cancelled) {
          const msg = err instanceof Error ? err.message : String(err)
          setErrorMessage(msg.split('\n')[0] || 'Unable to render Mermaid diagram')
          setStatus('error')
        }
      }
    }

    const cached = retryCount === 0 ? svgCache.get(cacheKey(code)) : undefined
    if (cached) {
      setRendered(cached)
      setErrorMessage(null)
      setStatus('ready')
    } else {
      setStatus('loading')
      // Short debounce avoids re-rendering on every streamed token while staying snappy on file previews
      debounceTimer = setTimeout(() => {
        void renderDiagram(retryCount > 0)
      }, retryCount > 0 ? 0 : 180)
    }

    const unsubscribeTheme = subscribeThemeChanges(() => {
      void renderDiagram(false)
    })

    return () => {
      cancelled = true
      if (debounceTimer) clearTimeout(debounceTimer)
      unsubscribeTheme()
      cleanupOrphanMermaidNodes()
    }
  }, [code, retryCount])

  useEffect(() => {
    if (!expanded) return
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        e.preventDefault()
        setExpanded(false)
      }
    }
    window.addEventListener('keydown', onKeyDown)
    return () => window.removeEventListener('keydown', onKeyDown)
  }, [expanded])

  const handleCopy = async () => {
    try {
      await navigator.clipboard.writeText(code)
      setCopied(true)
      setTimeout(() => setCopied(false), 1800)
    } catch (err) {
      console.error('Failed to copy diagram source:', err)
    }
  }

  const handleDownloadSvg = () => {
    if (!rendered) return
    try {
      const blob = new Blob([rendered.svg], { type: 'image/svg+xml;charset=utf-8' })
      const url = URL.createObjectURL(blob)
      const link = document.createElement('a')
      link.href = url
      link.download = `mermaid-${meta.kind}.svg`
      document.body.appendChild(link)
      link.click()
      document.body.removeChild(link)
      URL.revokeObjectURL(url)
    } catch (err) {
      console.error('Failed to download diagram:', err)
    }
  }

  const handleRetry = () => {
    svgCache.delete(cacheKey(code))
    setErrorMessage(null)
    setViewMode('diagram')
    setRetryCount((n) => n + 1)
  }

  const renderHeader = (inLightbox: boolean) => (
    <div className="mermaid-card-header">
      <div className="mermaid-card-title-group">
        <span className="mermaid-card-icon-chip" aria-hidden="true">
          <Workflow size={13} strokeWidth={2.2} />
        </span>
        <span className="mermaid-card-kind">{meta.label}</span>
        <span className="mermaid-card-badge">Mermaid</span>
      </div>

      <div className="mermaid-card-controls">
        {status !== 'error' && (
          <div className="mermaid-card-tabs" role="tablist" aria-label="Diagram view mode">
            <button
              type="button"
              role="tab"
              aria-selected={viewMode === 'diagram'}
              className={`mermaid-card-tab${viewMode === 'diagram' ? ' is-active' : ''}`}
              onClick={() => setViewMode('diagram')}
            >
              <Eye size={12} strokeWidth={2} />
              <span>Diagram</span>
            </button>
            <button
              type="button"
              role="tab"
              aria-selected={viewMode === 'code'}
              className={`mermaid-card-tab${viewMode === 'code' ? ' is-active' : ''}`}
              onClick={() => setViewMode('code')}
            >
              <Code2 size={12} strokeWidth={2} />
              <span>Code</span>
            </button>
          </div>
        )}

        <div className="mermaid-card-actions">
          {status === 'ready' && !inLightbox && (
            <button
              type="button"
              className="mermaid-icon-btn"
              onClick={() => setExpanded(true)}
              title="Expand fullscreen"
              aria-label="Expand diagram fullscreen"
            >
              <Maximize2 size={13} strokeWidth={2} />
            </button>
          )}
          {status === 'ready' && (
            <button
              type="button"
              className="mermaid-icon-btn"
              onClick={handleDownloadSvg}
              title="Download SVG"
              aria-label="Download diagram SVG"
            >
              <Download size={13} strokeWidth={2} />
            </button>
          )}
          <button
            type="button"
            className={`mermaid-icon-btn${copied ? ' is-copied' : ''}`}
            onClick={() => { void handleCopy() }}
            title={copied ? 'Copied' : 'Copy Mermaid source'}
            aria-label={copied ? 'Copied Mermaid source' : 'Copy Mermaid source'}
          >
            {copied ? <Check size={13} strokeWidth={2.3} /> : <Copy size={13} strokeWidth={2} />}
          </button>
          {inLightbox && (
            <button
              type="button"
              className="mermaid-icon-btn"
              onClick={() => setExpanded(false)}
              title="Close fullscreen (Esc)"
              aria-label="Close fullscreen diagram"
            >
              <X size={15} strokeWidth={2.2} />
            </button>
          )}
        </div>
      </div>
    </div>
  )

  return (
    <>
      <div className="mermaid-card" data-diagram-kind={meta.kind} data-status={status}>
        {renderHeader(false)}

        {status === 'error' ? (
          <>
            <div className="mermaid-error-banner" role="alert">
              <div className="mermaid-error-info">
                <AlertTriangle size={14} className="mermaid-error-icon" aria-hidden="true" />
                <span className="mermaid-error-text" title={errorMessage || undefined}>
                  {errorMessage ? `Diagram render failed: ${errorMessage}` : 'Unable to render Mermaid diagram'}
                </span>
              </div>
              <button type="button" className="mermaid-retry-btn" onClick={handleRetry}>
                <RotateCcw size={12} strokeWidth={2} />
                <span>Retry</span>
              </button>
            </div>
            <div className="mermaid-code-wrap">
              <ChatCodeBlock code={code} language="mermaid" />
            </div>
          </>
        ) : viewMode === 'code' ? (
          <div className="mermaid-code-wrap">
            <ChatCodeBlock code={code} language="mermaid" />
          </div>
        ) : status === 'loading' || !rendered ? (
          <div className="mermaid-loading" role="status" aria-live="polite">
            <div className="mermaid-loading-spinner" />
            <span>Rendering {meta.label.toLowerCase()}…</span>
          </div>
        ) : (
          <MermaidStage rendered={rendered} onRequestFullscreen={() => setExpanded(true)} />
        )}
      </div>

      {expanded &&
        status === 'ready' &&
        rendered &&
        typeof document !== 'undefined' &&
        createPortal(
          <div
            className="mermaid-lightbox-backdrop"
            role="dialog"
            aria-modal="true"
            aria-label={`${meta.label} fullscreen viewer`}
            onClick={(e) => {
              if (e.target === e.currentTarget) setExpanded(false)
            }}
          >
            <div className="mermaid-lightbox-dialog">
              {renderHeader(true)}
              <div className="mermaid-lightbox-body">
                {viewMode === 'code' ? (
                  <div className="mermaid-code-wrap">
                    <ChatCodeBlock code={code} language="mermaid" />
                  </div>
                ) : (
                  <MermaidStage rendered={rendered} fullscreen />
                )}
              </div>
            </div>
          </div>,
          document.body,
        )}
    </>
  )
}
