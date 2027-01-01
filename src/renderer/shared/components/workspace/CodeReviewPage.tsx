import SelectField from '../ui/SelectField'
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type CSSProperties } from 'react'
import { ChevronDown, ChevronLeft, ChevronRight, CircleCheck, PanelRight, RefreshCw, Search, Undo2, X } from 'lucide-react'
import '../../../src/css/tool-surfaces.css'
import type { FileChange, WorkspaceHistoryEntry } from '../../types'
import { gitOpsPlatform, workspacePlatform } from '../../platform'
import '../../css/canvas.css'
import { useWorkspaceUndo } from '../../workspaceUndo'
import GitBranchSelector from './GitBranchSelector'
import {
  materialFolderIcon,
  materialFileIcon,
  getExtension,
  folderOpenIcon,
  folderIcon,
  documentIcon,
} from '../../utils/fileIcons'
import { linesBetween, reviewLines } from '../../utils/reviewDiff'
import { tokenizeLine } from '../../utils/syntaxHighlight'
import { setWorkspaceDragData } from '../../utils/workspaceDrag'
import { readChoice, saveChoice, useListWidth } from './useListWidth'
import '../../css/code-review.css'

const LIST_OPEN_KEY = 'mint:review-list-open'
/** Below this width the list opens over the code instead of beside it. */
const TWO_COLUMNS_MIN = 560
const SIGNS = { add: '+', remove: '−', context: '' }

export function undoDescription(entry: WorkspaceHistoryEntry) {
  switch (entry.kind) {
    case 'edit': return entry.backup ? 'Restore the saved content from before this edit.' : 'Move the file created by this edit to Trash.'
    case 'create': return 'Move this created file or folder to Trash.'
    case 'trash': return 'Restore this file or folder to its original location.'
    case 'move': return `Move ${entry.destination || entry.path} back to ${entry.path}.`
    default: return entry.label
  }
}

export function HistoryDetails({ entry }: { entry: WorkspaceHistoryEntry }) {
  return <dl className="review-history-details">
    <dt>File</dt><dd>{entry.path}</dd>
    <dt>Action</dt><dd>{entry.label.replace(/^Undo /, '')}</dd>
    {entry.destination && <><dt>Destination</dt><dd>{entry.destination}</dd></>}
    <dt>Undo will</dt><dd>{undoDescription(entry)}</dd>
  </dl>
}

export function UndoConfirmation({ entry, busy, error, onCancel, onConfirm }: {
  entry: WorkspaceHistoryEntry; busy: boolean; error: string; onCancel: () => void; onConfirm: () => void
}) {
  const dialog = useRef<HTMLDialogElement>(null)
  useEffect(() => {
    const element = dialog.current
    element?.showModal()
    return () => element?.close()
  }, [])
  return <dialog ref={dialog} className="review-undo-dialog" aria-labelledby="review-undo-title" onCancel={event => { event.preventDefault(); if (!busy) onCancel() }}>
    <h3 id="review-undo-title">Confirm Undo</h3>
    <HistoryDetails entry={entry} />
    <p>Undo is refused if the file has changed since this action or the destination is occupied.</p>
    {error && <p role="alert">{error}</p>}
    <div className="review-undo-actions">
      <button type="button" autoFocus disabled={busy} onClick={onCancel}>Cancel</button>
      <button type="button" disabled={busy} onClick={onConfirm}>{busy ? 'Undoing…' : 'Confirm Undo'}</button>
    </div>
  </dialog>
}

interface Props {
  title: string
  changes?: FileChange[]
  workspacePath?: string | null
  /** Set where the page has no tab of its own to close it. */
  onBack?: () => void
}

/** Display paths inside the selected workspace, with a boundary-safe prefix. */
function workspaceRelativePath(path: string, workspace?: string | null): string | null {
  const normalized = path.replace(/\\/g, '/')
  const root = workspace?.replace(/\\/g, '/').replace(/\/+$/, '')
  const isAbsolute = /^(\/|[a-z]:\/)/i.test(normalized)
  let relative = normalized
  if (root && isAbsolute) {
    const windows = /^[a-z]:\//i.test(root) || root.startsWith('//')
    const prefix = `${root}/`
    if (!(windows ? normalized.toLowerCase().startsWith(prefix.toLowerCase()) : normalized.startsWith(prefix))) return null
    relative = normalized.slice(prefix.length)
  } else if (!root && isAbsolute) {
    return normalized
  }
  const parts: string[] = []
  for (const part of relative.split('/')) {
    if (!part || part === '.') continue
    if (part === '..') {
      if (!parts.length) return null
      parts.pop()
    } else parts.push(part)
  }
  return parts.length ? parts.join('/') : null
}

interface TreeNode {
  name: string
  path: string
  isDir: boolean
  children?: TreeNode[]
  change?: FileChange
}

function buildTree(changesList: FileChange[]): TreeNode[] {
  const root: { [key: string]: any } = {}

  for (const change of changesList) {
    const parts = change.path.split('/').filter(Boolean)
    let current = root
    let accumulatedPath = ''

    for (let i = 0; i < parts.length; i++) {
      const part = parts[i]
      accumulatedPath = accumulatedPath ? `${accumulatedPath}/${part}` : part
      const isFile = i === parts.length - 1

      if (!current[part]) {
        current[part] = {
          name: part,
          path: accumulatedPath,
          isDir: !isFile,
          children: isFile ? undefined : {},
          change: isFile ? change : undefined,
        }
      }

      if (!isFile) {
        current = current[part].children
      }
    }
  }

  function convert(obj: { [key: string]: any }): TreeNode[] {
    return Object.values(obj).map((node) => {
      if (node.isDir && node.children) {
        return {
          ...node,
          children: convert(node.children),
        }
      }
      return node
    })
  }

  return convert(root)
}

export default function CodeReviewPage({
  changes,
  workspacePath,
  onBack,
}: Props) {
  const workspaceRef = useRef(workspacePath)
  workspaceRef.current = workspacePath
  const diffRequest = useRef(0)
  const [tab, setTab] = useState<'changes' | 'history'>('changes')
  const [commitMenuOpen, setCommitMenuOpen] = useState(false)
  const [commitModalOpen, setCommitModalOpen] = useState(false)
  const [commitPushAfter, setCommitPushAfter] = useState(false)
  const [commitMessage, setCommitMessage] = useState('')
  const [commitBranch, setCommitBranch] = useState('')
  const [commitBusy, setCommitBusy] = useState(false)
  const [commitNotice, setCommitNotice] = useState('')
  const [historyRevision, setHistoryRevision] = useState(0)
  const [historySelection, setHistorySelection] = useState('')
  const [confirmation, setConfirmation] = useState<{ root: string; entry: WorkspaceHistoryEntry } | null>(null)
  const [undoNotice, setUndoNotice] = useState('')
  const [undonePaths, setUndonePaths] = useState<Set<string>>(new Set())
  const [workspaceDiffs, setWorkspaceDiffs] = useState<FileChange[]>([])
  const [isLoadingDiff, setIsLoadingDiff] = useState(false)
  const agentChanges = useMemo(() => (changes || []).flatMap(change => {
    const path = workspaceRelativePath(change.path, workspacePath)
    return path ? [{ ...change, path }] : []
  }), [changes, workspacePath])
  const hasAgentChanges = agentChanges.length > 0

  const [diffScope, setDiffScope] = useState<'workspace' | 'agent'>(
    hasAgentChanges ? 'agent' : 'workspace'
  )
  const [filterQuery, setFilterQuery] = useState('')
  const [collapsedFolders, setCollapsedFolders] = useState<Record<string, boolean>>({})

  const loadWorkspaceDiff = useCallback(async () => {
    if (!workspacePath) return
    const request = ++diffRequest.current
    setHistoryRevision(value => value + 1)
    setIsLoadingDiff(true)
    try {
      const diffs = await workspacePlatform.getWorkspaceGitDiff(workspacePath)
      if (workspaceRef.current !== workspacePath || request !== diffRequest.current) return
      setWorkspaceDiffs((diffs || []).flatMap(change => {
        const path = workspaceRelativePath(change.path, workspacePath)
        return path ? [{ ...change, path }] : []
      }))
    } catch (e) {
      console.error('Failed to load workspace git diff:', e)
    } finally {
      if (workspaceRef.current === workspacePath && request === diffRequest.current) setIsLoadingDiff(false)
    }
  }, [workspacePath])

  useEffect(() => {
    loadWorkspaceDiff()
  }, [loadWorkspaceDiff])

  const history = useWorkspaceUndo(workspacePath || '', historyRevision, () => { void loadWorkspaceDiff() })
  useEffect(() => {
    setConfirmation(null)
    setHistorySelection('')
    setUndoNotice('')
    setUndonePaths(new Set())
    setWorkspaceDiffs([])
  }, [workspacePath])
  const undoConfirmed = async () => {
    if (!confirmation || confirmation.root !== workspacePath) return
    if (await history.undo(confirmation.entry.id)) {
      if (workspaceRef.current !== confirmation.root) return
      setUndonePaths(previous => new Set([...previous,
        workspaceRelativePath(confirmation.entry.path, confirmation.root) || '',
        workspaceRelativePath(confirmation.entry.destination || '', confirmation.root) || '',
      ]))
      setDiffScope('workspace')
      setUndoNotice(`Undone: ${confirmation.entry.label.replace(/^Undo /, '')}`)
      setConfirmation(null)
      void loadWorkspaceDiff()
    }
  }

  const activeChanges = useMemo(() => {
    if (diffScope === 'agent' && hasAgentChanges) {
      return agentChanges.filter(change => !undonePaths.has(change.path))
    }
    if (workspaceDiffs.length > 0) {
      return workspaceDiffs
    }
    if (hasAgentChanges) {
      return agentChanges.filter(change => !undonePaths.has(change.path))
    }
    return []
  }, [diffScope, hasAgentChanges, agentChanges, workspaceDiffs, undonePaths])

  const filteredChanges = useMemo(() => {
    if (!filterQuery.trim()) return activeChanges
    const q = filterQuery.toLowerCase()
    return activeChanges.filter((c) => c.path.toLowerCase().includes(q))
  }, [activeChanges, filterQuery])

  const [selectedPath, setSelectedPath] = useState(filteredChanges[0]?.path ?? '')

  useEffect(() => {
    if (filteredChanges.length > 0 && !filteredChanges.some((c) => c.path === selectedPath)) {
      setSelectedPath(filteredChanges[0].path)
    }
  }, [filteredChanges, selectedPath])

  const currentIndex = Math.max(0, filteredChanges.findIndex((c) => c.path === selectedPath))
  const selectedChange = filteredChanges[currentIndex] || activeChanges.find(change => change.path === selectedPath) || activeChanges[0]

  const selectedHistory = history.entries.find(entry => entry.id === historySelection) || history.entries[0]
  const selectedFileHistory = selectedChange && history.entries.find(entry =>
    workspaceRelativePath(entry.path, workspacePath) === selectedChange.path ||
    workspaceRelativePath(entry.destination || '', workspacePath) === selectedChange.path)
  const canUndoFile = Boolean(selectedFileHistory && selectedFileHistory.id === history.entries[0]?.id)
  const requestUndo = (entry: WorkspaceHistoryEntry) => {
    if (workspacePath) setConfirmation({ root: workspacePath, entry })
  }

  // Both lists get a tab only when there are both.
  const twoScopes = hasAgentChanges && workspaceDiffs.length > 0
  const view = tab === 'history' ? 'history' : twoScopes && diffScope === 'agent' ? 'agent' : 'changes'
  const tabs = [
    { id: 'changes', label: 'Changes', count: twoScopes ? workspaceDiffs.length : activeChanges.length },
    ...(twoScopes ? [{ id: 'agent', label: 'AI edits', count: agentChanges.length }] : []),
    { id: 'history', label: 'History', count: history.entries.length },
  ]
  const selectTab = (id: string) => {
    setTab(id === 'history' ? 'history' : 'changes')
    if (twoScopes && id !== 'history') setDiffScope(id === 'agent' ? 'agent' : 'workspace')
  }

  const totalAdditions = activeChanges.reduce((sum, change) => sum + change.additions, 0)
  const totalDeletions = activeChanges.reduce((sum, change) => sum + change.deletions, 0)

  const tree = useMemo(() => buildTree(filteredChanges), [filteredChanges])

  const page = useRef<HTMLElement>(null)
  const split = useRef<HTMLDivElement>(null)
  const { width: listWidth, resizer } = useListWidth(split)
  const [narrow, setNarrow] = useState(false)
  const [listOpen, setListOpen] = useState(() => readChoice(LIST_OPEN_KEY) !== 'false')
  const [listOver, setListOver] = useState(false)
  useLayoutEffect(() => {
    const element = page.current
    if (!element || typeof ResizeObserver === 'undefined') return
    const measure = () => setNarrow(element.clientWidth > 0 && element.clientWidth < TWO_COLUMNS_MIN)
    measure()
    const observer = new ResizeObserver(measure)
    observer.observe(element)
    return () => observer.disconnect()
  }, [])
  const listShown = narrow ? listOver : listOpen
  const toggleList = () => {
    if (narrow) return setListOver(!listOver)
    saveChoice(LIST_OPEN_KEY, String(!listOpen))
    setListOpen(!listOpen)
  }
  const selectFile = (path: string) => { setSelectedPath(path); setListOver(false) }

  const lines = useMemo(() => selectedChange?.hunks?.map(hunk => reviewLines(hunk, selectedChange.created)) ?? [], [selectedChange])
  const extension = selectedChange ? getExtension(selectedChange.path) : ''

  const openCommit = (push: boolean) => {
    if (!workspacePath) return
    setCommitMenuOpen(false)
    setCommitPushAfter(push)
    setCommitModalOpen(true)
    setCommitNotice('')
    void gitOpsPlatform.suggestCommitMessage(workspacePath)
      .then(res => { setCommitMessage(previous => previous || res.message); setCommitBranch(res.branch) })
      .catch(() => {})
  }
  const pushOnly = () => {
    if (!workspacePath) return
    setCommitMenuOpen(false)
    setCommitBusy(true)
    setCommitNotice('')
    void gitOpsPlatform.push(workspacePath)
      .then(res => setCommitNotice(`Pushed to ${res.branch} (${res.commitHash.slice(0, 7)})`))
      .catch(err => setCommitNotice(`Push failed: ${String(err)}`))
      .finally(() => setCommitBusy(false))
  }

  const toggleFolder = (path: string) => {
    setCollapsedFolders((prev) => ({ ...prev, [path]: !prev[path] }))
  }

  const step = (by: number) => {
    const next = filteredChanges[currentIndex + by]
    if (next) setSelectedPath(next.path)
  }

  // Files line up with the names of folders beside them.
  const hasFolders = tree.some(node => node.isDir)
  const renderTreeNodes = (nodes: TreeNode[], depth = 0) => {
    return nodes.map((node) => {
      if (node.isDir) {
        const isCollapsed = Boolean(collapsedFolders[node.path])
        const folderIconSrc = materialFolderIcon(node.name, !isCollapsed) || (isCollapsed ? folderIcon : folderOpenIcon)
        return (
          <div className="code-review-tree-folder" key={node.path}>
            <button
              type="button"
              className="code-review-tree-folder-btn"
              style={{ paddingLeft: `${depth * 16 + 8}px` }}
              onClick={() => toggleFolder(node.path)}
              aria-expanded={!isCollapsed}
              draggable="true"
              onDragStart={(event) => {
                event.stopPropagation()
                setWorkspaceDragData(event.dataTransfer, {
                  path: node.path,
                  root: workspacePath,
                  kind: 'directory',
                })
              }}
              title={`${node.path} (Drag to chat)`}
            >
              <ChevronRight className="code-review-chevron" data-open={!isCollapsed} size={13} aria-hidden="true" />
              <span className="code-review-tree-icon material-icon folder" aria-hidden="true">
                {folderIconSrc && <img src={folderIconSrc} alt="" draggable={false} />}
              </span>
              <span className="code-review-folder-name">{node.name}</span>
              <span className="code-review-mod-dot" title="Modified in this folder" aria-hidden="true">•</span>
            </button>
            {!isCollapsed && node.children && (
              <div className="code-review-tree-sub">
                {renderTreeNodes(node.children, depth + 1)}
              </div>
            )}
          </div>
        )
      }

      const isSelected = node.path === selectedPath
      const ext = getExtension(node.name)
      const fileIconSrc = materialFileIcon(node.name, ext) || documentIcon
      const isCreated = Boolean(node.change?.created)
      const targetPath = node.change?.path || node.path

      return (
        <button
          type="button"
          key={node.path}
          className={`code-review-tree-file${isSelected ? ' is-selected' : ''}`}
          aria-current={isSelected || undefined}
          style={{ paddingLeft: `${depth * 16 + (hasFolders ? 27 : 8)}px` }}
          onClick={() => selectFile(node.path)}
          title={`${node.path} (Drag to chat)`}
          draggable="true"
          onDragStart={(event) => {
            event.stopPropagation()
            setWorkspaceDragData(event.dataTransfer, {
              path: targetPath,
              root: workspacePath,
              kind: 'file',
            })
          }}
        >
          <span className="code-review-tree-icon material-icon file" aria-hidden="true">
            {fileIconSrc && <img src={fileIconSrc} alt="" draggable={false} />}
          </span>
          <span className="code-review-tree-file-name">{node.name}</span>
          <span className={`code-review-file-status-icon ${isCreated ? 'is-created' : 'is-modified'}`} aria-hidden="true">
            {isCreated ? 'A' : 'M'}
          </span>
        </button>
      )
    })
  }

  return (
    <main className="code-review-page" ref={page}>
      <header className="tool-header code-review-header">
        <div className="review-tabs" role="tablist" aria-label="Review views">
          {tabs.map(item => (
            <button key={item.id} type="button" role="tab" id={`review-${item.id}-tab`} aria-selected={item.id === view}
              aria-controls={item.id === 'history' ? 'review-history' : 'review-changes'} onClick={() => selectTab(item.id)}>
              {item.label} <span>{item.count}</span>
            </button>
          ))}
        </div>
        {workspacePath && <div className="code-review-branch-group"><GitBranchSelector workspacePath={workspacePath} onBranchChanged={loadWorkspaceDiff} /></div>}
        <span className="code-review-totals" title={`${activeChanges.length} changed ${activeChanges.length === 1 ? 'file' : 'files'}`}>
          <span className="code-review-added">+{totalAdditions.toLocaleString()}</span>
          <span className="code-review-removed">−{totalDeletions.toLocaleString()}</span>
        </span>
        <button type="button" className="tool-header-btn" onClick={loadWorkspaceDiff} disabled={isLoadingDiff} aria-label="Refresh changes" title="Refresh changes">
          <RefreshCw size={14} className={isLoadingDiff ? 'code-review-spin' : ''} aria-hidden="true" />
        </button>
        {workspacePath && (
          <div className="review-commit-split">
            <button type="button" className="review-commit-main" disabled={commitBusy || !activeChanges.length}
              title={activeChanges.length ? 'Stage and commit changes' : 'Working tree is clean'} onClick={() => openCommit(false)}>Commit</button>
            <button type="button" className="review-commit-caret" aria-label="Commit and push options" aria-haspopup="menu" aria-expanded={commitMenuOpen}
              disabled={commitBusy} onClick={() => setCommitMenuOpen(open => !open)}><ChevronDown size={13} aria-hidden="true" /></button>
            {commitMenuOpen && (
              <div className="review-commit-menu" role="menu">
                <button type="button" role="menuitem" disabled={!activeChanges.length} onClick={() => openCommit(false)}>Commit</button>
                <button type="button" role="menuitem" disabled={!activeChanges.length} onClick={() => openCommit(true)}>Commit &amp; Push</button>
                <button type="button" role="menuitem" onClick={pushOnly}>Push</button>
              </div>
            )}
          </div>
        )}
        {tab === 'changes' && activeChanges.length > 0 && (
          <button type="button" className="tool-header-btn" aria-pressed={listShown} onClick={toggleList}
            aria-label={listShown ? 'Hide file list' : 'Show file list'} title={listShown ? 'Hide file list' : 'Show file list'}>
            <PanelRight size={15} aria-hidden="true" />
          </button>
        )}
        {onBack && <button type="button" className="tool-header-btn" onClick={onBack} aria-label="Close review" title="Close review"><X size={15} aria-hidden="true" /></button>}
      </header>
      {history.error && <p className="review-feedback" role="alert">{history.error}</p>}
      {undoNotice && <p className="review-feedback" role="status">{undoNotice}</p>}
      {commitNotice && <p className="review-feedback" role="status">{commitNotice}</p>}
      {commitModalOpen && workspacePath && (
        <form
          className="review-commit-bar"
          onSubmit={(e) => {
            e.preventDefault()
            const msg = commitMessage.trim()
            if (!msg || commitBusy) return
            setCommitBusy(true)
            setCommitNotice('')
            void gitOpsPlatform.commit(workspacePath, msg, commitPushAfter)
              .then((res) => {
                setCommitModalOpen(false)
                setCommitMessage('')
                setCommitNotice(
                  `${res.pushed ? 'Committed & pushed' : 'Committed'} on ${res.branch} (${res.commitHash.slice(0, 7)})`,
                )
                void loadWorkspaceDiff()
              })
              .catch((err) => setCommitNotice(`Commit failed: ${String(err)}`))
              .finally(() => setCommitBusy(false))
          }}
        >
          {commitBranch && <span className="review-commit-branch">→ {commitBranch}</span>}
          <input
            type="text"
            value={commitMessage}
            onChange={(e) => setCommitMessage(e.target.value)}
            placeholder="Commit message…"
            aria-label="Commit message"
            disabled={commitBusy}
          />
          <button type="submit" className="review-commit-submit" disabled={commitBusy || !commitMessage.trim()}>
            {commitBusy ? 'Working…' : commitPushAfter ? 'Commit & Push' : 'Commit'}
          </button>
          <button type="button" className="review-commit-cancel" onClick={() => setCommitModalOpen(false)} disabled={commitBusy}>
            Cancel
          </button>
        </form>
      )}
      {tab === 'history' && <section id="review-history" role="tabpanel" aria-labelledby="review-history-tab" className="review-history-panel">
        {!workspacePath ? <p>Select a workspace to view file history.</p> : history.loading && history.entries.length === 0 ? <p>Loading file history…</p> : history.entries.length === 0 ? <p>No saved file history in this workspace.</p> : <>
          <label className="review-history-picker">Saved action
            <SelectField aria-label="Saved action" value={selectedHistory?.id || ''} onValueChange={(nextValue) => setHistorySelection(nextValue)}>
              {history.entries.map((entry, index) => <option key={entry.id} value={entry.id}>{index === 0 ? 'Latest · ' : ''}{entry.label.replace(/^Undo /, '')}</option>)}
            </SelectField>
          </label>
          {selectedHistory && <>
            <HistoryDetails entry={selectedHistory} />
            <button type="button" className="review-undo-button" disabled={history.busy || selectedHistory.id !== history.entries[0]?.id} onClick={() => requestUndo(selectedHistory)}>Undo action…</button>
            {selectedHistory.id !== history.entries[0]?.id && <p>Undo newer actions first. History is restored in reverse order.</p>}
          </>}
        </>}
      </section>}
      {tab === 'changes' && (
        <div id="review-changes" role="tabpanel" aria-labelledby={`review-${view}-tab`} className="code-review-split" ref={split}
          style={{ '--files-list-width': `${listWidth}px` } as CSSProperties}>
          <section className="code-review-diff-pane" aria-label="Diff viewer">
            {selectedChange ? <>
              <div className="tool-header code-review-file-bar">
                <span className="code-review-tree-icon material-icon file" aria-hidden="true">
                  <img src={materialFileIcon(selectedChange.path.split('/').pop() || '', extension) || documentIcon} alt="" draggable={false} />
                </span>
                <span
                  className="code-review-file-bar-path"
                  title={`${selectedChange.path} (Drag to chat)`}
                  draggable="true"
                  onDragStart={(event) => {
                    event.stopPropagation()
                    setWorkspaceDragData(event.dataTransfer, { path: selectedChange.path, root: workspacePath, kind: 'file' })
                  }}
                >
                  <bdi><span className="file-header-folder">{selectedChange.path.slice(0, selectedChange.path.lastIndexOf('/') + 1)}</span>{selectedChange.path.split('/').pop()}</bdi>
                </span>
                {selectedChange.created && <span className="code-review-file-status-icon is-created" title="New file">A</span>}
                <span className="code-review-added">+{selectedChange.additions}</span>
                <span className="code-review-removed">−{selectedChange.deletions}</span>
                <span className="code-review-file-actions">
                  <button type="button" className="tool-header-btn" disabled={!canUndoFile || history.busy} aria-label="Undo edit…"
                    title={canUndoFile ? selectedFileHistory?.label : selectedFileHistory ? 'Undo newer workspace actions first in History.' : 'No saved undo action for this file.'}
                    onClick={() => selectedFileHistory && requestUndo(selectedFileHistory)}><Undo2 size={15} aria-hidden="true" /></button>
                  {filteredChanges.length > 1 && <>
                    <button type="button" className="tool-header-btn" onClick={() => step(-1)} disabled={currentIndex <= 0} aria-label="Previous file" title="Previous file"><ChevronLeft size={16} aria-hidden="true" /></button>
                    <button type="button" className="tool-header-btn" onClick={() => step(1)} disabled={currentIndex >= filteredChanges.length - 1} aria-label="Next file" title="Next file"><ChevronRight size={16} aria-hidden="true" /></button>
                  </>}
                </span>
              </div>
              <div className="code-review-code-container" key={selectedChange.path}>
                <div className="code-review-rows">
                  {lines.length ? lines.map((hunkLines, index) => {
                    const hidden = linesBetween(selectedChange.hunks[index - 1], selectedChange.hunks[index])
                    return (
                      <div className="code-review-hunk-block" key={index}>
                        {(hidden > 0 || index > 0) && <div className="code-review-gap"><span>{hidden > 0 ? `${hidden.toLocaleString()} unchanged ${hidden === 1 ? 'line' : 'lines'}` : '⋯'}</span></div>}
                        {hunkLines.map((line, row) => (
                          <div className={`code-review-line is-${line.type}`} key={row}>
                            <span className="code-review-gutter">{line.number}</span>
                            <span className="code-review-sign">{SIGNS[line.type]}</span>
                            <code className="code-review-code-text">
                              {line.text ? tokenizeLine(line.text, extension).map((token, i) => <span key={i} className={token.type}>{token.text}</span>) : ' '}
                            </code>
                          </div>
                        ))}
                      </div>
                    )
                  }) : <div className="code-review-empty-diff">No text changes to show for this file.</div>}
                </div>
              </div>
            </> : isLoadingDiff ? <div className="files-surface-empty" role="status">Checking for changes…</div> : (
              <div className="files-surface-empty">
                <CircleCheck size={26} strokeWidth={1.5} aria-hidden="true" />
                <strong>No uncommitted changes</strong>
                <span>Edits in this workspace appear here</span>
              </div>
            )}
          </section>
          {activeChanges.length > 0 && listShown && <>
            {narrow ? <div className="code-review-list-backdrop" onClick={() => setListOver(false)} /> : <div {...resizer} />}
            <aside className={`code-review-tree-pane ${narrow ? 'is-over' : ''}`} aria-label="Changed files"
              onKeyDown={event => { if (narrow && event.key === 'Escape') { event.stopPropagation(); setListOver(false) } }}>
              <div className="tool-header code-review-list-header">
                <div className="code-review-filter">
                  <Search size={14} aria-hidden="true" />
                  <input type="text" placeholder="Filter files" aria-label="Filter files" value={filterQuery} onChange={event => setFilterQuery(event.target.value)} spellCheck={false} />
                  {filterQuery && <button type="button" aria-label="Clear filter" title="Clear filter" onClick={() => setFilterQuery('')}><X size={13} aria-hidden="true" /></button>}
                </div>
              </div>
              <div className="code-review-tree-list">
                {filteredChanges.length ? renderTreeNodes(tree) : <div className="code-review-empty-diff" role="status">No files match “{filterQuery.trim()}”.</div>}
              </div>
            </aside>
          </>}
        </div>
      )}
      {confirmation && confirmation.root === workspacePath && <UndoConfirmation entry={confirmation.entry} busy={history.busy} error={history.error} onCancel={() => setConfirmation(null)} onConfirm={() => { void undoConfirmed() }} />}
    </main>
  )
}
