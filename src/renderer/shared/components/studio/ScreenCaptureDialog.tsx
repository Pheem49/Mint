import { useCallback, useEffect, useRef, useState, type PointerEvent } from 'react'
import { X } from 'lucide-react'
import './ScreenCaptureDialog.css'

type Selection = { x: number; y: number; width: number; height: number }
type Point = { x: number; y: number }

interface Props {
  onClose: () => void
  onAttach: (image: string) => void
  capture: () => Promise<string>
}

function pointInImage(event: PointerEvent, element: HTMLElement): Point {
  const bounds = element.getBoundingClientRect()
  return {
    x: Math.max(0, Math.min(1, (event.clientX - bounds.left) / bounds.width)),
    y: Math.max(0, Math.min(1, (event.clientY - bounds.top) / bounds.height)),
  }
}

function selectionFromPoints(start: Point, end: Point): Selection {
  return {
    x: Math.min(start.x, end.x),
    y: Math.min(start.y, end.y),
    width: Math.abs(end.x - start.x),
    height: Math.abs(end.y - start.y),
  }
}

/** Takes a screenshot as soon as it opens, then lets the user attach all or part of it. */
export default function ScreenCaptureDialog({ onClose, onAttach, capture }: Props) {
  const [image, setImage] = useState('')
  const [imageReady, setImageReady] = useState(false)
  const [selection, setSelection] = useState<Selection | null>(null)
  const [error, setError] = useState('')
  const [busy, setBusy] = useState(true)
  const [attaching, setAttaching] = useState(false)
  const started = useRef(false)
  const dragStart = useRef<Point | null>(null)
  const imageRef = useRef<HTMLImageElement>(null)
  const dialogRef = useRef<HTMLDivElement>(null)
  const attachRef = useRef<HTMLButtonElement>(null)
  const retakeRef = useRef<HTMLButtonElement>(null)
  const latest = useRef({ onClose, capture })
  latest.current = { onClose, capture }

  const takeCapture = useCallback(async () => {
    setBusy(true)
    setError('')
    setSelection(null)
    setImage('')
    setImageReady(false)
    try {
      const result = await latest.current.capture()
      if (!result.startsWith('data:image/')) throw new Error('The screen capture returned no image.')
      setImage(result)
    } catch (reason) {
      // Declining the system's screen-share prompt is a cancel, not a failure.
      if (reason instanceof DOMException && reason.name === 'NotAllowedError') {
        latest.current.onClose()
        return
      }
      const message = reason instanceof Error ? reason.message : String(reason)
      setError(message || 'Screen capture failed. Please try again.')
    } finally {
      setBusy(false)
    }
  }, [])

  useEffect(() => {
    if (started.current) return
    started.current = true
    void takeCapture()
  }, [takeCapture])

  useEffect(() => {
    if (imageReady) attachRef.current?.focus()
    else if (error) retakeRef.current?.focus()
  }, [imageReady, error])

  useEffect(() => {
    const previousFocus = document.activeElement instanceof HTMLElement ? document.activeElement : null
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === 'Escape') latest.current.onClose()
      if (event.key !== 'Tab') return
      const buttons = Array.from(dialogRef.current?.querySelectorAll<HTMLButtonElement>('button:not(:disabled)') ?? [])
      if (!buttons.length) return
      const first = buttons[0]
      const last = buttons[buttons.length - 1]
      if (event.shiftKey && document.activeElement === first) {
        event.preventDefault()
        last.focus()
      } else if (!event.shiftKey && document.activeElement === last) {
        event.preventDefault()
        first.focus()
      }
    }
    window.addEventListener('keydown', onKeyDown)
    return () => {
      window.removeEventListener('keydown', onKeyDown)
      previousFocus?.focus()
    }
  }, [])

  const startSelection = (event: PointerEvent<HTMLDivElement>) => {
    if (!imageReady || attaching) return
    event.preventDefault()
    const start = pointInImage(event, event.currentTarget)
    dragStart.current = start
    setSelection(null)
    event.currentTarget.setPointerCapture(event.pointerId)
  }

  const moveSelection = (event: PointerEvent<HTMLDivElement>) => {
    if (!dragStart.current) return
    setSelection(selectionFromPoints(dragStart.current, pointInImage(event, event.currentTarget)))
  }

  const finishSelection = (event: PointerEvent<HTMLDivElement>) => {
    if (!dragStart.current) return
    const next = selectionFromPoints(dragStart.current, pointInImage(event, event.currentTarget))
    dragStart.current = null
    setSelection(next.width > 0.003 && next.height > 0.003 ? next : null)
    if (event.currentTarget.hasPointerCapture(event.pointerId)) event.currentTarget.releasePointerCapture(event.pointerId)
  }

  const attach = () => {
    if (!image || !imageReady || attaching) return
    setAttaching(true)
    try {
      if (!selection) {
        onAttach(image)
        return
      }
      const source = imageRef.current
      if (!source || !source.naturalWidth || !source.naturalHeight) {
        throw new Error('The screenshot is still loading. Please try again.')
      }
      const canvas = document.createElement('canvas')
      const x = Math.floor(selection.x * source.naturalWidth)
      const y = Math.floor(selection.y * source.naturalHeight)
      canvas.width = Math.max(1, Math.min(source.naturalWidth - x, Math.ceil(selection.width * source.naturalWidth)))
      canvas.height = Math.max(1, Math.min(source.naturalHeight - y, Math.ceil(selection.height * source.naturalHeight)))
      const context = canvas.getContext('2d')
      if (!context) throw new Error('Unable to prepare the selected image.')
      context.drawImage(source, x, y, canvas.width, canvas.height, 0, 0, canvas.width, canvas.height)
      onAttach(canvas.toDataURL('image/png'))
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason))
      setAttaching(false)
    }
  }

  return (
    <div ref={dialogRef} className={`screen-capture-dialog ${busy ? 'is-capturing' : ''}`} role="dialog" aria-modal="true" aria-labelledby="screen-capture-title">
      <div className="screen-capture-panel">
        <header className="screen-capture-header">
          <div>
            <h2 id="screen-capture-title">Attach a screenshot</h2>
            {image && <p>Drag across the image to attach only that part.</p>}
          </div>
          <button type="button" className="screen-capture-close" onClick={onClose} aria-label="Close screen capture"><X size={18} aria-hidden="true" /></button>
        </header>

        {image && (
          <div className="screen-capture-stage">
            <div
              className="screen-capture-image-wrap"
              onPointerDown={startSelection}
              onPointerMove={moveSelection}
              onPointerUp={finishSelection}
              onPointerCancel={finishSelection}
            >
              <img
                ref={imageRef}
                src={image}
                alt="Captured screen preview"
                draggable={false}
                onLoad={() => setImageReady(true)}
                onError={() => { setImage(''); setError('Unable to display the screenshot. Please capture it again.') }}
              />
              {selection && (
                <div className="screen-capture-selection" style={{ left: `${selection.x * 100}%`, top: `${selection.y * 100}%`, width: `${selection.width * 100}%`, height: `${selection.height * 100}%` }} />
              )}
            </div>
          </div>
        )}

        {error && <p className="screen-capture-error" role="alert">{error}</p>}

        <footer className="screen-capture-footer">
          <button ref={retakeRef} type="button" className="screen-capture-secondary" onClick={() => void takeCapture()} disabled={busy || attaching}>{image ? 'Retake' : 'Try again'}</button>
          <div className="screen-capture-actions">
            <button type="button" className="screen-capture-secondary" onClick={onClose}>Cancel</button>
            {image && <button ref={attachRef} type="button" className="screen-capture-primary" onClick={attach} disabled={!imageReady || busy || attaching}>{selection ? 'Attach selection' : 'Attach full screen'}</button>}
          </div>
        </footer>
      </div>
    </div>
  )
}
