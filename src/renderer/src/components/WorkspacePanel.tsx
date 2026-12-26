import React, { forwardRef, useCallback, useDeferredValue, useEffect, useImperativeHandle, useLayoutEffect, useMemo, useRef, useState, type RefObject } from 'react'
import { defaultRangeExtractor, useVirtualizer } from '@tanstack/react-virtual'
import { FilePlus, FolderPlus, RefreshCw, Search, X } from 'lucide-react'
import MoreMenu from '@shared/components/workspace/MoreMenu'
import { filterWorkspaceTree, flattenWorkspaceTree, TREE_FILTER_LIMIT } from '@shared/utils/workspaceTreeFilter'
import { createPortal } from 'react-dom'
import WorkspacePreviewActions from '@shared/components/workspace/WorkspacePreviewActions'
import { WorkspaceSnapshotReader } from '@shared/utils/workspaceSnapshot'
import { detectArtifactType } from '@shared/utils/artifacts'
import { workspacePlatform } from '@shared/platform'
import { draftKey, useFileDrafts } from '@shared/utils/fileDrafts'
import { announceWorkspaceChange, useWorkspaceUndo } from '@shared/workspaceUndo'
import { normalizeWorkspacePath } from '@shared/utils/workspaces'
import { WORKSPACE_FILE_MIME, setWorkspaceDragData } from '@shared/utils/workspaceDrag'
import type { WorkspaceSnapshot, WorkspaceTreeEntry } from '@shared/types'
import {
  materialFolderIcon,
  materialFileIcon,
  getExtension as extension,
} from '../../shared/utils/fileIcons'


interface WorkspacePanelProps {
  /** Show a clicked file beside the list. Without it, files open through onOpenPreview. */
  onBrowseFile?: (root: string, path: string) => Promise<void>
  openFile?: string
  /** Raised to move the cursor into the filter box. */
  focusRequest?: number
  onOpenPreview?: (root: string, path: string) => Promise<void>
  onOpenHtml?: (root: string, path: string, mode: 'external' | 'mint') => Promise<void>
  workspacePath: string
  onWorkspaceReady: (path: string) => void
  refreshRevision?: number
}

const FILE_LABEL: Record<string, string> = {
  css: '#',
  html: '<>',
  js: 'JS',
  json: '{}',
  md: 'MD',
  rs: 'RS',
  ts: 'TS',
  tsx: 'TS',
}


interface WorkspaceMenu {
  entry: WorkspaceTreeEntry
  x: number
  y: number
  trigger: HTMLButtonElement
}

const ROW_HEIGHT = 29

interface WorkspaceTreeHandle {
  /** Move from the filter box into the list. */
  focusFirst: () => void
  openFirstFile: () => void
}

interface WorkspaceTreeProps {
  workspacePath: string
  entries: WorkspaceTreeEntry[]
  hidden?: number
  filter: string
  openFile?: string
  scrollRef: RefObject<HTMLDivElement | null>
  onOpenFile: (entry: WorkspaceTreeEntry) => void
  onContextMenu: (event: React.MouseEvent<HTMLButtonElement>, entry: WorkspaceTreeEntry) => void
}

const WorkspaceTree = forwardRef<WorkspaceTreeHandle, WorkspaceTreeProps>(function WorkspaceTree({ workspacePath, entries, hidden, filter, openFile, scrollRef, onOpenFile, onContextMenu }, ref) {
  const storageKey = `mint:workspace-expanded-folders:${encodeURIComponent(workspacePath)}`
  const [expanded, setExpanded] = useState<Set<string>>(() => {
    try {
      const saved: unknown = JSON.parse(window.localStorage.getItem(storageKey) || '[]')
      return new Set(Array.isArray(saved) ? saved.filter((path): path is string => typeof path === 'string') : [])
    } catch { return new Set() }
  })
  const filtering = Boolean(filter.trim())
  const result = useMemo(() => filterWorkspaceTree(entries, filter), [entries, filter])
  // Folders of a filtered list start open, and closing one is forgotten with the filter.
  const [closed, setClosed] = useState<Set<string>>(new Set())
  useEffect(() => setClosed(new Set()), [filter])
  const shown = useMemo(
    () => filtering ? new Set([...result.open].filter(path => !closed.has(path))) : expanded,
    [filtering, result, closed, expanded],
  )
  const rows = useMemo(() => flattenWorkspaceTree(result.entries, shown), [result, shown])

  const toggle = (path: string) => {
    const next = new Set(filtering ? closed : expanded)
    if (!next.delete(path)) next.add(path)
    if (filtering) { setClosed(next); return }
    setExpanded(next)
    try { window.localStorage.setItem(storageKey, JSON.stringify([...next])) } catch { /* Keep this view usable when storage is unavailable. */ }
  }

  // The row in use stays drawn while scrolled away, or focus and drags would be lost with it.
  const [held, setHeld] = useState<string | null>(null)
  const heldIndex = useMemo(() => held === null ? -1 : rows.findIndex(row => row.entry.path === held && !row.hidden), [held, rows])
  const virtualizer = useVirtualizer({
    count: rows.length,
    getScrollElement: () => scrollRef.current,
    estimateSize: () => ROW_HEIGHT,
    overscan: 12,
    // Room for the note that can sit above the rows.
    scrollPaddingStart: 8,
    scrollPaddingEnd: 36,
    getItemKey: index => `${rows[index].hidden ? 'hidden:' : ''}${rows[index].entry.path}`,
    rangeExtractor: range => {
      const indexes = defaultRangeExtractor(range)
      return heldIndex < 0 || indexes.includes(heldIndex) ? indexes : [...indexes, heldIndex].sort((a, b) => a - b)
    },
  })

  const listRef = useRef<HTMLDivElement>(null)
  const pendingFocus = useRef<number | null>(null)
  // Runs at once when the row is already drawn, else after the render that draws it.
  const focusPending = () => {
    if (pendingFocus.current === null) return
    const row = listRef.current?.querySelector<HTMLButtonElement>(`.workspace-tree-row[data-index="${pendingFocus.current}"]`)
    if (!row) return
    pendingFocus.current = null
    row.focus({ preventScroll: true })
  }
  const drafts = useFileDrafts()
  const focusRow = (index: number) => {
    pendingFocus.current = index
    setHeld(rows[index].entry.path)
    virtualizer.scrollToIndex(index)
    focusPending()
  }
  useLayoutEffect(focusPending)
  useImperativeHandle(ref, () => ({
    focusFirst: () => { if (rows.length) focusRow(0) },
    openFirstFile: () => {
      const index = rows.findIndex(row => row.entry.kind === 'file')
      if (index < 0) return
      focusRow(index)
      onOpenFile(rows[index].entry)
    },
  }))

  // Arrow keys walk the rows. With a file open beside the list, the next file is
  // shown as it is reached, except HTML, which starts a preview server.
  const handleKeys = (event: React.KeyboardEvent<HTMLDivElement>) => {
    const index = Number((event.target as HTMLElement).closest<HTMLElement>('.workspace-tree-row')?.dataset.index ?? -1)
    const entry = rows[index]?.entry
    if (!entry) return
    if (entry.children.length && event.key === (shown.has(entry.path) ? 'ArrowLeft' : 'ArrowRight')) {
      event.preventDefault()
      toggle(entry.path)
      return
    }
    const step = event.key === 'ArrowDown' ? 1 : event.key === 'ArrowUp' ? -1 : 0
    if (!step) return
    event.preventDefault()
    let next = index + step
    while (rows[next]?.hidden) next += step
    if (!rows[next]) return
    focusRow(next)
    const target = rows[next].entry
    if (openFile && target.kind === 'file' && detectArtifactType(target.name) !== 'html') onOpenFile(target)
  }

  if (filtering && !rows.length) return <div className="workspace-tree-empty" role="status">No files match “{filter.trim()}”.</div>
  return <div className="workspace-tree" onKeyDown={handleKeys}>
    {result.truncated && <div className="workspace-tree-note" role="status">Showing the first {TREE_FILTER_LIMIT.toLocaleString()} matches</div>}
    <div ref={listRef} className="workspace-tree-rows" style={{ height: virtualizer.getTotalSize() }}>
      {virtualizer.getVirtualItems().map(({ index, key, start }) => {
        const { entry, level, hidden: more } = rows[index]
        const style = { transform: `translateY(${start}px)`, paddingLeft: `${level * 16 + 8}px` }
        if (more) return <div key={key} className="workspace-tree-more" style={style}>{more.toLocaleString()} more not shown</div>
        const open = shown.has(entry.path)
        const isDirectory = entry.kind === 'directory'
        const hasChildren = entry.children.length > 0
        const fileExtension = extension(entry.name)
        const icon = isDirectory ? materialFolderIcon(entry.name, open) : materialFileIcon(entry.name, fileExtension)
        return (
          <button
            key={key}
            type="button"
            data-index={index}
            className={`workspace-tree-row ${isDirectory ? 'is-directory' : 'is-file'} ${entry.path === openFile ? 'is-open' : ''}`}
            aria-current={entry.path === openFile || undefined}
            style={style}
            onClick={() => {
              if (!isDirectory) onOpenFile(entry)
              else if (hasChildren) toggle(entry.path)
            }}
            onFocus={() => setHeld(entry.path)}
            onContextMenu={(event) => onContextMenu(event, entry)}
            aria-haspopup="menu"
            aria-expanded={isDirectory ? open : undefined}
            title={entry.path}
            draggable
            onDragStart={(event) => {
              setHeld(entry.path)
              setWorkspaceDragData(event.dataTransfer, {
                path: entry.path,
                root: workspacePath,
                kind: isDirectory ? 'directory' : 'file',
              })
            }}
          >
            <span className={`workspace-tree-chevron ${isDirectory && hasChildren ? '' : 'is-spacer'}`} data-open={open} aria-hidden="true" />
            <span className={`workspace-tree-icon material-icon ${isDirectory ? 'folder' : fileExtension || 'file'}`} aria-hidden="true">
              {icon ? <img src={icon} alt="" draggable={false} /> : isDirectory ? '' : FILE_LABEL[fileExtension] || ''}
            </span>
            <span className="workspace-tree-name">{entry.name}</span>
            {!isDirectory && drafts.has(draftKey(workspacePath, entry.path)) && <span className="file-unsaved-dot" role="img" aria-label="Unsaved changes" title="Unsaved changes" />}
          </button>
        )
      })}
    </div>
    {Boolean(hidden) && <div className="workspace-tree-note">{hidden!.toLocaleString()} more not shown</div>}
  </div>
})

export default function WorkspacePanel({ workspacePath, onWorkspaceReady, refreshRevision = 0, onOpenHtml, onOpenPreview, onBrowseFile, openFile, focusRequest = 0 }: WorkspacePanelProps) {
  const [filter, setFilter] = useState('')
  const deferredFilter = useDeferredValue(filter)
  const filterRef = useRef<HTMLInputElement>(null)
  const treeRef = useRef<WorkspaceTreeHandle>(null)
  const shellRef = useRef<HTMLDivElement>(null)
  useEffect(() => {
    if (!focusRequest) return
    // The tab strip takes focus when a tab opens; go after it.
    const frame = requestAnimationFrame(() => { filterRef.current?.focus(); filterRef.current?.select() })
    return () => cancelAnimationFrame(frame)
  }, [focusRequest])
  const [tree, setTree] = useState<WorkspaceTreeEntry | null>(null)
  const [revision, setRevision] = useState(0)
  const revisionRef = useRef(0)
  const snapshotReaderRef = useRef<WorkspaceSnapshotReader | null>(null)
  const mountedRef = useRef(false)
  useEffect(() => {
    mountedRef.current = true
    const reader = new WorkspaceSnapshotReader(operation => workspacePlatform.getWorkspaceSnapshot(operation))
    snapshotReaderRef.current = reader
    return () => { mountedRef.current = false; reader.dispose(); snapshotReaderRef.current = null }
  }, [])
  const [error, setError] = useState('')
  const [menu, setMenu] = useState<WorkspaceMenu | null>(null)
  const [editTarget, setEditTarget] = useState<{ entry: WorkspaceTreeEntry; mode: 'rename' | 'move'; value: string } | null>(null)
  const [mutationPending, setMutationPending] = useState(false)
  const menuRef = useRef<HTMLDivElement>(null)
  const trashInFlightRef = useRef(false)
  const workspacePathRef = useRef(workspacePath)
  workspacePathRef.current = workspacePath

  const closeMenu = useCallback(() => {
    menu?.trigger.focus()
    setMenu(null)
  }, [menu])

  useEffect(() => { setMenu(null); setEditTarget(null) }, [workspacePath])

  useEffect(() => {
    if (!menu) return
    menuRef.current?.querySelector('button')?.focus()
    const closeOnOutsidePointer = (event: PointerEvent) => {
      if (!menuRef.current?.contains(event.target as Node)) setMenu(null)
    }
    const closeOnKey = (event: KeyboardEvent) => {
      if (event.key === 'Escape' || event.key === 'Tab') {
        if (event.key === 'Escape') event.preventDefault()
        closeMenu()
      }
    }
    const dismiss = () => setMenu(null)
    document.addEventListener('pointerdown', closeOnOutsidePointer)
    document.addEventListener('keydown', closeOnKey)
    window.addEventListener('resize', dismiss)
    window.addEventListener('blur', dismiss)
    document.addEventListener('scroll', dismiss, true)
    return () => {
      document.removeEventListener('pointerdown', closeOnOutsidePointer)
      document.removeEventListener('keydown', closeOnKey)
      window.removeEventListener('resize', dismiss)
      window.removeEventListener('blur', dismiss)
      document.removeEventListener('scroll', dismiss, true)
    }
  }, [menu, closeMenu])

  const handleContextMenu = (event: React.MouseEvent<HTMLButtonElement>, entry: WorkspaceTreeEntry) => {
    event.preventDefault()
    event.stopPropagation()
    if (trashInFlightRef.current) return
    const bounds = event.currentTarget.getBoundingClientRect()
    const type = detectArtifactType(entry.name)
    const previewActions = entry.kind === 'file'
      ? Number(!!onOpenPreview && type !== 'code') + Number(!!onOpenHtml && type === 'html')
      : 0
    const menuHeight = 132 + previewActions * 34
    setMenu({
      entry,
      x: Math.max(8, Math.min(event.clientX || bounds.left, window.innerWidth - 200)),
      y: Math.max(8, Math.min(event.clientY || bounds.bottom, window.innerHeight - menuHeight)),
      trigger: event.currentTarget,
    })
  }

  const handleMoveToTrash = async () => {
    if (!menu || trashInFlightRef.current) return
    const { entry } = menu
    const root = workspacePath
    trashInFlightRef.current = true
    setMutationPending(true)
    closeMenu()
    try {
      const { confirm } = await import('@tauri-apps/plugin-dialog')
      const confirmed = await confirm(`Move "${entry.name}"${entry.kind === 'directory' ? ' and all its contents' : ''} to Trash? You can restore it from your system Trash.`, {
        title: 'Move to Trash',
        kind: 'warning',
        okLabel: 'Move to Trash',
        cancelLabel: 'Cancel',
      })
      if (!confirmed || workspacePathRef.current !== root) return
      setError('')
      const snapshot = await workspacePlatform.deleteWorkspaceItem({ root, relativePath: entry.path, revision: revisionRef.current })
      if (workspacePathRef.current === root) {
        applySnapshot(snapshot)
      }
      announceWorkspaceChange(snapshot)
    } catch (reason) {
      if (workspacePathRef.current === root) setError(reason instanceof Error ? reason.message : String(reason))
    } finally {
      trashInFlightRef.current = false
      setMutationPending(false)
    }
  }

  const applySnapshot = useCallback((snapshot: WorkspaceSnapshot) => {
    if (!mountedRef.current || workspacePathRef.current !== workspacePath) return
    setTree(snapshot.tree)
    revisionRef.current = snapshot.revision
    setRevision(snapshot.revision)
    if (snapshot.path !== workspacePath) onWorkspaceReady(snapshot.path)
  }, [onWorkspaceReady, workspacePath])
  const history = useWorkspaceUndo(workspacePath, refreshRevision, applySnapshot)

  const openHtml = async (mode: 'external' | 'mint') => {
    if (!menu || !onOpenHtml || mutationPending) return
    const { entry } = menu
    const root = workspacePath
    closeMenu()
    setMutationPending(true)
    setError('')
    try { await onOpenHtml(root, entry.path, mode) }
    catch (reason) { if (workspacePathRef.current === root) setError(reason instanceof Error ? reason.message : String(reason)) }
    finally { setMutationPending(false) }
  }

  const previewEntry = async (entry: WorkspaceTreeEntry) => {
    if (entry.kind !== 'file' || !onOpenPreview || mutationPending) return
    const root = workspacePath
    closeMenu()
    setMutationPending(true)
    setError('')
    try { await onOpenPreview(root, entry.path) }
    catch (reason) { if (workspacePathRef.current === root) setError(reason instanceof Error ? reason.message : String(reason)) }
    finally { setMutationPending(false) }
  }

  // Reading a file does not change the workspace, so quick clicks are never held back.
  const browseEntry = async (entry: WorkspaceTreeEntry) => {
    if (!onBrowseFile) { await previewEntry(entry); return }
    const root = normalizeWorkspacePath(workspacePath)
    setError('')
    try { await onBrowseFile(root, entry.path) }
    catch (reason) { if (mountedRef.current && normalizeWorkspacePath(workspacePathRef.current) === root) setError(reason instanceof Error ? reason.message : String(reason)) }
  }

  const openPreview = () => {
    if (menu) void previewEntry(menu.entry)
  }

  const openMoveDialog = (mode: 'rename' | 'move') => {
    if (!menu || mutationPending) return
    const { entry } = menu
    setEditTarget({ entry, mode, value: mode === 'rename' ? entry.name : entry.path })
    setError('')
    closeMenu()
  }

  const handleMove = async (event: React.FormEvent) => {
    event.preventDefault()
    if (!editTarget || trashInFlightRef.current) return
    const { entry, mode, value } = editTarget
    const root = workspacePath
    const name = value.trim()
    if (!name || (mode === 'rename' && /[\\/]/.test(name))) {
      setError('Enter a valid name without path separators.'); return
    }
    const parent = entry.path.split('/').slice(0, -1).join('/')
    const destination = mode === 'rename' ? [parent, name].filter(Boolean).join('/') : name
    if (destination === entry.path) { setEditTarget(null); return }
    trashInFlightRef.current = true
    setMutationPending(true)
    try {
      const snapshot = await workspacePlatform.moveWorkspaceItem({ root, relativePath: entry.path, revision: revisionRef.current }, destination)
      if (workspacePathRef.current === root) {
        applySnapshot(snapshot)
        setEditTarget(null)
        setError('')
      }
      announceWorkspaceChange(snapshot)
    } catch (reason) {
      if (workspacePathRef.current === root) setError(reason instanceof Error ? reason.message : String(reason))
    } finally {
      trashInFlightRef.current = false
      setMutationPending(false)
    }
  }
  const refresh = useCallback(async () => {
    if (!workspacePath.trim()) {
      setError('')
      setTree(null)
      return
    }
    try {
      setError('')
      const snapshot = await snapshotReaderRef.current?.refresh({ root: workspacePath, relativePath: '', revision: revisionRef.current })
      if (snapshot) applySnapshot(snapshot)
    } catch (reason) {
      if (mountedRef.current && workspacePathRef.current === workspacePath) setError(reason instanceof Error ? reason.message : String(reason))
    }
  }, [applySnapshot, workspacePath])

  useEffect(() => {
    void refresh()

    // There is no filesystem event stream behind this native snapshot API.
    // Catch up immediately when returning to the app and use a low-frequency
    // fallback only while this panel is actually visible and focused.
    const refreshWhenActive = () => {
      if (document.visibilityState === 'visible' && document.hasFocus()) void refresh()
    }
    window.addEventListener('focus', refreshWhenActive)
    document.addEventListener('visibilitychange', refreshWhenActive)

    const interval = window.setInterval(refreshWhenActive, 30000)

    return () => {
      window.removeEventListener('focus', refreshWhenActive)
      document.removeEventListener('visibilitychange', refreshWhenActive)
      clearInterval(interval)
    }
  }, [workspacePath, refreshRevision, refresh])

  const handleCreateFile = async () => {
    if (!workspacePath.trim()) return
    const name = prompt('Enter name of new file:')
    if (!name || !name.trim()) return

    try {
      setError('')
      const snapshot = await workspacePlatform.createWorkspaceFile({ root: workspacePath, relativePath: name.trim(), revision })
      applySnapshot(snapshot)
      announceWorkspaceChange(snapshot)
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err))
    }
  }

  const handleCreateFolder = async () => {
    if (!workspacePath.trim()) return
    const name = prompt('Enter name of new folder:')
    if (!name || !name.trim()) return

    try {
      setError('')
      const snapshot = await workspacePlatform.createWorkspaceFolder({ root: workspacePath, relativePath: name.trim(), revision })
      applySnapshot(snapshot)
      announceWorkspaceChange(snapshot)
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err))
    }
  }

  return (
    <section className="workspace-panel" id="workspace-file-panel">

      <header className="tool-header workspace-list-header">
        <h2 className="visually-hidden">{tree?.name || workspacePath.split(/[\\/]/).filter(Boolean).pop() || 'Workspace'}</h2>
        <div className="workspace-filter">
          <Search size={14} aria-hidden="true" />
          <input
            ref={filterRef}
            type="text"
            value={filter}
            placeholder="Filter files"
            aria-label="Filter files"
            spellCheck={false}
            onChange={event => setFilter(event.target.value)}
            onKeyDown={event => {
              if (event.key === 'Escape' && filter) { event.preventDefault(); setFilter('') }
              else if (event.key === 'ArrowDown') { event.preventDefault(); treeRef.current?.focusFirst() }
              else if (event.key === 'Enter' && filter) { event.preventDefault(); treeRef.current?.openFirstFile() }
            }}
          />
          {filter && <button type="button" aria-label="Clear filter" title="Clear filter" onClick={() => { setFilter(''); filterRef.current?.focus() }}><X size={13} aria-hidden="true" /></button>}
        </div>
        <MoreMenu label="Workspace actions" items={[
          { label: 'New file', icon: <FilePlus size={14} />, disabled: !workspacePath.trim(), onSelect: () => { void handleCreateFile() } },
          { label: 'New folder', icon: <FolderPlus size={14} />, disabled: !workspacePath.trim(), onSelect: () => { void handleCreateFolder() } },
          { label: 'Refresh', title: 'Refresh workspace', icon: <RefreshCw size={14} />, disabled: !workspacePath.trim(), onSelect: () => { void refresh() } },
        ]} />
      </header>

      <div className="workspace-tree-shell" ref={shellRef}>
        {(error || history.error) && <div className="workspace-history-error" role="alert">{error || history.error}</div>}
        {tree ? (
          <>
            <WorkspaceTree ref={treeRef} scrollRef={shellRef} hidden={tree.hidden} key={normalizeWorkspacePath(workspacePath)} workspacePath={normalizeWorkspacePath(workspacePath)} entries={tree.children} filter={deferredFilter} openFile={openFile} onOpenFile={(entry) => { void browseEntry(entry) }} onContextMenu={handleContextMenu} />
          </>
        ) : (
          <div className="workspace-tree-empty">Select a project to show workspace files.</div>
        )}

      </div>
      {menu && createPortal(
        <div ref={menuRef} className="workspace-file-menu" role="menu" aria-label={`Actions for ${menu.entry.name}`} style={{ left: menu.x, top: menu.y }} onContextMenu={(event) => event.preventDefault()}>
          <WorkspacePreviewActions
            entry={menu.entry}
            pending={mutationPending}
            onOpenHtml={onOpenHtml ? () => { void openHtml('external') } : undefined}
            onPreview={onOpenPreview ? () => { void openPreview() } : undefined}
          />
          <button type="button" role="menuitem" onClick={() => openMoveDialog('rename')}>Rename…</button>
          <button type="button" role="menuitem" onClick={() => openMoveDialog('move')}>Move…</button>
          <button type="button" role="menuitem" className="is-danger" onClick={handleMoveToTrash}>Move to Trash</button>
        </div>,
        document.body,
      )}
      {editTarget && createPortal(
        <div className="workspace-file-dialog-backdrop" onMouseDown={(event) => { if (event.target === event.currentTarget && !mutationPending) setEditTarget(null) }}>
          <form className="workspace-file-dialog" role="dialog" aria-modal="true" aria-labelledby="workspace-file-dialog-title" onSubmit={handleMove} onKeyDown={(event) => { if (event.key === 'Escape' && !mutationPending) setEditTarget(null) }}>
            <h3 id="workspace-file-dialog-title">{editTarget.mode === 'rename' ? 'Rename' : 'Move'} {editTarget.entry.name}</h3>
            <label>{editTarget.mode === 'rename' ? 'New name' : 'Destination path relative to workspace'}
              <input autoFocus value={editTarget.value} disabled={mutationPending} onChange={(event) => setEditTarget({ ...editTarget, value: event.target.value })} />
            </label>
            {error && <p role="alert">{error}</p>}
            <div><button type="button" disabled={mutationPending} onClick={() => setEditTarget(null)}>Cancel</button><button type="submit" disabled={mutationPending}>{mutationPending ? 'Saving…' : editTarget.mode === 'rename' ? 'Rename' : 'Move'}</button></div>
          </form>
        </div>, document.body,
      )}
    </section>
  )
}
