import { lazy, Suspense, useRef, useState, type CSSProperties, type ReactNode } from 'react'
import { Folder, PanelRight } from 'lucide-react'
import type { ArtifactFile } from '../../utils/artifacts'

const ArtifactPreviewPanel = lazy(() => import('./ArtifactPreviewPanel').then(m => ({ default: m.ArtifactPreviewPanel })))

const WIDTH_KEY = 'mint:files-list-width'
const OPEN_KEY = 'mint:files-list-open'
const DEFAULT_WIDTH = 240
const MIN_WIDTH = 170
const VIEWER_MIN = 240

const read = (key: string) => { try { return window.localStorage.getItem(key) } catch { return null } }
const save = (key: string, value: string) => { try { window.localStorage.setItem(key, value) } catch { /* Storage may be disabled. */ } }

interface Props {
  artifact?: ArtifactFile
  workspacePath?: string
  onCloseFile: () => void
  /** The file list. It stays mounted, so it keeps its place while files come and go. */
  children: ReactNode
}

/** The Files tab: the open file, or an empty place for it, with the list on its right. */
export default function FilesSurface({ artifact, workspacePath, onCloseFile, children }: Props) {
  const root = useRef<HTMLDivElement>(null)
  const [width, setWidth] = useState(() => Math.max(MIN_WIDTH, Number(read(WIDTH_KEY)) || DEFAULT_WIDTH))
  const [listOpen, setListOpen] = useState(() => read(OPEN_KEY) !== 'false')
  const drag = useRef<{ x: number; width: number } | null>(null)

  const clamp = (next: number) => {
    const available = root.current?.clientWidth || 720
    return Math.round(Math.max(MIN_WIDTH, Math.min(available - VIEWER_MIN, next)))
  }
  const resize = (next: number) => { const value = clamp(next); setWidth(value); return value }
  const finish = () => { if (drag.current) { drag.current = null; save(WIDTH_KEY, String(width)) } }
  const toggleList = () => { save(OPEN_KEY, String(!listOpen)); setListOpen(!listOpen) }

  // With nothing open, the empty side keeps its place, so opening a file moves nothing.
  return (
    <div
      ref={root}
      className={`files-surface ${artifact ? 'has-file' : ''} ${artifact && !listOpen ? 'is-list-hidden' : ''}`}
      style={{ '--files-list-width': `${width}px` } as CSSProperties}
    >
      <div className="files-surface-layout">
        <div className="files-surface-viewer">
          {artifact ? (
            <Suspense fallback={null}>
              <ArtifactPreviewPanel
                inToolsTab
                key={`${artifact.workspacePath}:${artifact.path}`}
                artifact={artifact}
                workspacePath={workspacePath}
                onClose={onCloseFile}
                headerActions={
                  <button type="button" className="tool-header-btn" aria-pressed={listOpen} onClick={toggleList}
                    aria-label={listOpen ? 'Hide file list' : 'Show file list'} title={listOpen ? 'Hide file list' : 'Show file list'}>
                    <PanelRight size={15} aria-hidden="true" />
                  </button>
                }
              />
            </Suspense>
          ) : (
            <div className="files-surface-empty">
              <Folder size={26} strokeWidth={1.5} aria-hidden="true" />
              <strong>Open files appear here</strong>
              <span>Pick a file from the list</span>
            </div>
          )}
        </div>
        {(!artifact || listOpen) && (
          <div
            className="files-surface-resizer"
            role="separator"
            aria-orientation="vertical"
            aria-label="Resize file list"
            aria-valuenow={width}
            aria-valuemin={MIN_WIDTH}
            tabIndex={0}
            title="Drag to resize. Double-click to reset."
            onPointerDown={event => {
              if (event.button !== 0) return
              event.preventDefault()
              event.currentTarget.setPointerCapture(event.pointerId)
              drag.current = { x: event.clientX, width: clamp(width) }
            }}
            onPointerMove={event => { if (drag.current) resize(drag.current.width + drag.current.x - event.clientX) }}
            onPointerUp={finish}
            onLostPointerCapture={finish}
            onDoubleClick={() => save(WIDTH_KEY, String(resize(DEFAULT_WIDTH)))}
            onKeyDown={event => {
              const step = event.key === 'ArrowLeft' ? 24 : event.key === 'ArrowRight' ? -24 : 0
              if (!step) return
              event.preventDefault()
              save(WIDTH_KEY, String(resize(width + step)))
            }}
          />
        )}
        <div className="files-surface-list" key="list">{children}</div>
      </div>
    </div>
  )
}
