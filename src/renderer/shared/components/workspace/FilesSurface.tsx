import { lazy, Suspense, useRef, useState, type CSSProperties, type ReactNode } from 'react'
import { Folder, PanelRight } from 'lucide-react'
import type { ArtifactFile } from '../../utils/artifacts'
import { readChoice, saveChoice, useListWidth } from './useListWidth'

const ArtifactPreviewPanel = lazy(() => import('./ArtifactPreviewPanel').then(m => ({ default: m.ArtifactPreviewPanel })))

const OPEN_KEY = 'mint:files-list-open'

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
  const { width, resizer } = useListWidth(root)
  const [listOpen, setListOpen] = useState(() => readChoice(OPEN_KEY) !== 'false')

  const toggleList = () => { saveChoice(OPEN_KEY, String(!listOpen)); setListOpen(!listOpen) }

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
        {(!artifact || listOpen) && <div {...resizer} />}
        <div className="files-surface-list" key="list">{children}</div>
      </div>
    </div>
  )
}
