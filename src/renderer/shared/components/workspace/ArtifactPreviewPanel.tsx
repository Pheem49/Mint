import React, { lazy, Suspense, useState, useEffect, useCallback, useMemo, useRef } from 'react'
import {
  Image as ImageIcon,
  FileCode,
  FileText,
  Globe,
  Music,
  Video,
  File,
  Eye,
  Pencil,
  Undo2,
  Redo2,
  Wrench,
  Code,
  Copy,
  Check,
  Download,
  ExternalLink,
  Link,
  RefreshCw,
  Monitor,
  Tablet,
  Smartphone,
  X,
} from 'lucide-react'
import { flushSync } from 'react-dom'
import { openArtifactInBrowser } from '../../utils/artifactBrowser'
import { runtimePlatform, workspacePlatform } from '../../platform'
import { announceWorkspaceEdit, onWorkspaceSnapshot } from '../../workspaceUndo'
import { draftKey, getFileDraft, sameText, setFileDraft, useFileDrafts } from '../../utils/fileDrafts'
import { renderFormattedMessage } from '../../utils/markdown'
import { ChatCodeBlock } from '../chat/ChatCodeBlock'
import FileEditor from './FileEditor'
import MoreMenu, { type MoreMenuItem } from './MoreMenu'
import WorkspaceFileInfo from './WorkspaceFileInfo'
import WorkspaceMediaPreview from './WorkspaceMediaPreview'
import { CanvasSelectionBar } from './CanvasSelectionBar'
import ZoomableImage from './ZoomableImage'
import { CanvasDiffView } from './CanvasDiffView'
import {
  applyLineRangeEdit,
  injectIframeErrorBridge,
  useCanvasHistory,
  type CanvasEditProposal,
  type CanvasEditRequest,
} from '../../utils/canvasState'
import '../../css/canvas.css'

const WorkspacePdfPreview = lazy(() => import('./WorkspacePdfPreview'))

import {
  type ArtifactFile,
  type ArtifactType,
  type ViewportMode,
  detectArtifactType,
  getFileLanguage,
} from '../../utils/artifacts'
import { setWorkspaceDragData } from '../../utils/workspaceDrag'

export type { ArtifactFile, ArtifactType, ViewportMode }
export { detectArtifactType, getFileLanguage }

function renderArtifactTypeIcon(type: ArtifactType) {
  switch (type) {
    case 'image':
      return <ImageIcon size={13} strokeWidth={2.2} aria-hidden="true" />
    case 'html':
      return <Globe size={13} strokeWidth={2.2} aria-hidden="true" />
    case 'svg':
    case 'code':
      return <FileCode size={13} strokeWidth={2.2} aria-hidden="true" />
    case 'markdown':
    case 'pdf':
      return <FileText size={13} strokeWidth={2.2} aria-hidden="true" />
    case 'audio':
      return <Music size={13} strokeWidth={2.2} aria-hidden="true" />
    case 'video':
      return <Video size={13} strokeWidth={2.2} aria-hidden="true" />
    default:
      return <File size={13} strokeWidth={2.2} aria-hidden="true" />
  }
}

interface Props {
  artifact: ArtifactFile | null
  onClose: () => void
  workspacePath?: string
  onRequestCanvasEdit?: (req: CanvasEditRequest) => void
  onFixRuntimeError?: (artifact: ArtifactFile, errorMessage: string) => void
  pendingProposal?: CanvasEditProposal | null
  onAcceptProposal?: () => void
  onRejectProposal?: () => void
  /** Shown under a Tools tab, which already names the file and closes it. */
  inToolsTab?: boolean
  /** Extra buttons at the end of the header. */
  headerActions?: React.ReactNode
}

export function ArtifactPreviewPanel({
  artifact,
  onClose,
  workspacePath,
  onRequestCanvasEdit,
  onFixRuntimeError,
  pendingProposal,
  onAcceptProposal,
  onRejectProposal,
  inToolsTab = false,
  headerActions,
}: Props) {
  const filePath = artifact?.path || ''
  const fileName = useMemo(() => {
    if (!filePath) return ''
    const parts = filePath.replace(/\\/g, '/').split('/')
    return parts[parts.length - 1] || filePath
  }, [filePath])

  const artifactType: ArtifactType = useMemo(() => {
    if (artifact?.type) return artifact.type
    return detectArtifactType(filePath)
  }, [artifact, filePath])

  const isDualMode = artifactType === 'html' || artifactType === 'svg' || artifactType === 'markdown'
  const isEditable =
    artifactType === 'code' ||
    artifactType === 'markdown' ||
    artifactType === 'html' ||
    artifactType === 'svg'

  const [activeTab, setActiveTab] = useState<'preview' | 'code' | 'edit'>(
    artifactType === 'code' ? 'code' : 'preview',
  )
  const [viewport, setViewport] = useState<ViewportMode>('desktop')
  const sourceWorkspace = artifact?.workspacePath ?? workspacePath
  // What the file holds, as last loaded. Unsaved edits live in the draft store.
  const [loadedContent, setContent] = useState<string>(artifact?.content || '')
  const [diskText, setDiskText] = useState<string | null>(null)
  const editKey = draftKey(sourceWorkspace, filePath)
  const editKeyRef = useRef(editKey)
  editKeyRef.current = editKey
  const draft = useFileDrafts().get(editKey)
  const content = draft?.content ?? loadedContent
  const baseline = draft ? draft.baseline : diskText
  const [saving, setSaving] = useState(false)
  const [saved, setSaved] = useState(false)
  const [saveError, setSaveError] = useState('')
  const [selectionRange, setSelectionRange] = useState<{
    startLine: number
    endLine: number
    text: string
  } | null>(null)
  const [runtimeError, setRuntimeError] = useState<string | null>(null)
  const history = useCanvasHistory(diskText ?? artifact?.content ?? '', `${editKey}::${diskText ?? artifact?.content ?? ''}`)
  const [imageUrl, setImageUrl] = useState(artifact?.url || '')
  const [mediaUrl, setMediaUrl] = useState<string>(artifact?.url || '')
  const [mediaFallbackUrl, setMediaFallbackUrl] = useState<string | undefined>(artifact?.fallbackUrl)
  const [mediaByteLength, setMediaByteLength] = useState<number | undefined>(artifact?.byteLength)
  const [loading, setLoading] = useState<boolean>(false)
  const [error, setError] = useState<string | null>(null)
  const [openingBrowser, setOpeningBrowser] = useState(false)
  const [browserError, setBrowserError] = useState<string | null>(null)
  const browserInFlight = useRef(false)
  const currentArtifact = useRef(artifact)
  currentArtifact.current = artifact
  const [copied, setCopied] = useState<boolean>(false)
  const [textCopied, setTextCopied] = useState(false)
  const [imageDimensions, setImageDimensions] = useState<{ width: number; height: number } | null>(null)

  const [reloadRevision, setReloadRevision] = useState(0)
  const requestRevision = useRef(0)
  const language = useMemo(() => getFileLanguage(filePath), [filePath])
  const mediaPreview = artifactType === 'pdf' || artifactType === 'audio' || artifactType === 'video'

  useEffect(() => {
    setRuntimeError(null)
  }, [content, reloadRevision, filePath])

  useEffect(() => {
    const onMessage = (event: MessageEvent) => {
      const data = event.data
      if (data && data.source === 'mint-artifact' && data.type === 'runtime-error') {
        const lineSuffix = data.line ? ` (line ${data.line})` : ''
        setRuntimeError(`${data.message || 'Runtime error'}${lineSuffix}`)
      }
    }
    window.addEventListener('message', onMessage)
    return () => window.removeEventListener('message', onMessage)
  }, [])

  const imageFormatLabel = useMemo(() => {
    if (artifactType !== 'image') return 'Image'
    const ext = filePath.split('.').pop()?.toUpperCase() || ''
    if (ext === 'JPG') return 'JPEG'
    if (['PNG', 'JPEG', 'WEBP', 'GIF', 'SVG', 'ICO', 'AVIF', 'BMP', 'TIFF'].includes(ext)) {
      return ext
    }
    return 'IMAGE'
  }, [artifactType, filePath])

  const codeLabel = useMemo(() => {
    if (!language || language === 'plaintext') return 'Code'
    const customNames: Record<string, string> = {
      javascript: 'JavaScript',
      typescript: 'TypeScript',
      python: 'Python',
      rust: 'Rust',
      json: 'JSON',
      html: 'HTML',
      css: 'CSS',
      cpp: 'C++',
      csharp: 'C#',
      php: 'PHP',
      ruby: 'Ruby',
      shell: 'Shell',
      bash: 'Bash',
      sql: 'SQL',
      yaml: 'YAML',
      xml: 'XML',
      toml: 'TOML',
      markdown: 'Markdown',
    }
    return customNames[language.toLowerCase()] || (language.charAt(0).toUpperCase() + language.slice(1))
  }, [language])

  const fetchContent = useCallback(async (refreshImage = false) => {
    const revision = ++requestRevision.current
    setError(null)
    setImageDimensions(null)
    setReloadRevision((value) => value + 1)
    if (!filePath) return
    const shouldLoadImage =
      activeTab === 'preview' &&
      Boolean(sourceWorkspace) &&
      ((artifactType === 'image' && (!artifact?.url || (refreshImage && artifact.url.startsWith('data:image/')))) ||
        (refreshImage && artifactType === 'svg' && Boolean(artifact?.url?.startsWith('data:image/'))))
    if (shouldLoadImage && sourceWorkspace) {
      setLoading(true)
      try {
        const url = await runtimePlatform.readWorkspaceImage(filePath, sourceWorkspace)
        if (requestRevision.current === revision) setImageUrl(url)
      } catch (reason) {
        if (requestRevision.current === revision) setError(reason instanceof Error ? reason.message : String(reason))
      } finally { if (requestRevision.current === revision) setLoading(false) }
      return
    }
    // Served previews load directly. Text is only needed when their Code tab is selected.
    if (mediaPreview) {
      if (artifact?.url) {
        setMediaUrl(artifact.url)
        setMediaFallbackUrl(artifact.fallbackUrl)
        setLoading(false)
        return
      }
      setLoading(true)
      try {
        const media = await runtimePlatform.readWorkspaceMedia(filePath, sourceWorkspace)
        if (requestRevision.current === revision) {
          setMediaUrl(media.url)
          setMediaFallbackUrl(media.fallbackUrl)
          setMediaByteLength(media.byteLength)
        }
      } catch (reason) {
        if (requestRevision.current === revision) setError(reason instanceof Error ? reason.message : String(reason))
      } finally {
        if (requestRevision.current === revision) setLoading(false)
      }
      return
    }
    if (artifactType === 'file' || artifactType === 'image' || (artifact?.url && activeTab === 'preview')) {
      setLoading(false)
      if (artifactType === 'image' && !artifact?.url) setError('No image preview URL is available')
      return
    }
    setLoading(true)
    try {
      const text = await runtimePlatform.readWorkspaceFile(filePath, sourceWorkspace)
      if (requestRevision.current === revision) { setContent(text); setDiskText(text) }
    } catch (err: unknown) {
      if (requestRevision.current !== revision) return
      if (artifact?.content !== undefined) setContent(artifact.content)
      else setError(err instanceof Error ? err.message : 'Unable to read file content')
    } finally {
      if (requestRevision.current === revision) setLoading(false)
    }
  }, [filePath, sourceWorkspace, artifact, artifactType, activeTab, mediaPreview])

  useEffect(() => {
    setActiveTab(artifactType === 'code' ? 'code' : 'preview')
    setBrowserError(null)
    setContent(artifact?.content ?? '')
    setDiskText(null)
    setSaveError('')
    setSaved(false)
    setImageUrl(artifact?.url ?? '')
    setMediaUrl(artifact?.url ?? '')
    setMediaFallbackUrl(artifact?.fallbackUrl)
    setMediaByteLength(artifact?.byteLength)
    setImageDimensions(null)
    setError(null)
  }, [artifact, artifactType])

  useEffect(() => {
    // A Tools tab outlives the text it was opened with, so it reads the file again.
    const readAgain = inToolsTab && Boolean(sourceWorkspace)
    if (artifact?.content !== undefined && (!filePath || (activeTab === 'preview' && !readAgain))) {
      setLoading(false)
      setError(null)
    } else {
      void fetchContent(inToolsTab && artifactType === 'svg')
    }
    return () => { requestRevision.current += 1 }
  }, [artifact, artifactType, activeTab, filePath, fetchContent, inToolsTab, sourceWorkspace])

  // Undo, move and other workspace actions may have changed this file.
  useEffect(() => sourceWorkspace ? onWorkspaceSnapshot(sourceWorkspace, () => { void fetchContent(true) }) : undefined, [sourceWorkspace, fetchContent])

  const dirty = Boolean(draft) && baseline !== null && !sameText(content, baseline)
  const canSave = isEditable && dirty && Boolean(sourceWorkspace)
  const changedOnDisk = dirty && diskText !== null && !sameText(diskText, baseline ?? '')
  const edit = (next: string) => {
    setSaved(false)
    setFileDraft(editKey, { content: next, baseline })
  }
  const handleSave = async () => {
    if (!canSave || saving || changedOnDisk || baseline === null || !sourceWorkspace) return
    const key = editKey
    const text = content
    setSaving(true)
    setSaveError('')
    try {
      const result = await workspacePlatform.saveWorkspaceFile(sourceWorkspace, filePath, text, baseline)
      // One render for both, or the old text would show for a moment and move the caret.
      flushSync(() => {
        if (result.status === 'saved') {
          // Keep anything typed while the save was running.
          const latest = getFileDraft(key)
          setFileDraft(key, latest && latest.content !== text ? { content: latest.content, baseline: result.content } : null)
        }
        if (editKeyRef.current !== key) return
        setContent(result.content)
        setDiskText(result.content)
        if (result.status === 'saved') {
          setSaved(true)
          setReloadRevision(value => value + 1)
        }
      })
      if (result.status === 'saved') announceWorkspaceEdit(sourceWorkspace)
    } catch (reason) {
      if (editKeyRef.current === key) setSaveError(reason instanceof Error ? reason.message : String(reason))
    } finally {
      setSaving(false)
    }
  }
  useEffect(() => {
    if (!saved) return
    const timer = setTimeout(() => setSaved(false), 1800)
    return () => clearTimeout(timer)
  }, [saved])

  const handleCopyPath = async () => {
    if (!filePath) return
    try {
      await navigator.clipboard.writeText(filePath)
      setCopied(true)
      setTimeout(() => setCopied(false), 1800)
    } catch {
      // ignore
    }
  }

  const handleOpenInMintBrowser = async () => {
    if (!artifact || browserInFlight.current) return
    browserInFlight.current = true
    setOpeningBrowser(true)
    setBrowserError(null)
    try {
      await openArtifactInBrowser(artifact, sourceWorkspace)
    } catch (reason: unknown) {
      if (currentArtifact.current === artifact) {
        setBrowserError(reason instanceof Error ? reason.message : String(reason))
      }
    } finally {
      browserInFlight.current = false
      setOpeningBrowser(false)
    }
  }

  const handleDownload = () => {
    const downloadUrl = artifact?.url || mediaUrl || (content ? `data:text/plain;charset=utf-8,${encodeURIComponent(content)}` : '')
    if (!downloadUrl) return
    const a = document.createElement('a')
    a.href = downloadUrl
    a.download = fileName || 'download'
    document.body.appendChild(a)
    a.click()
    document.body.removeChild(a)
  }

  const stepBack = () => {
    history.undo()
    const previous = history.versions[history.activeVersion - 2]
    if (previous) edit(previous.content)
  }
  const stepForward = () => {
    history.redo()
    const next = history.versions[history.activeVersion]
    if (next) edit(next.content)
  }

  const versionControls = isEditable && history.versions.length > 1 && (
                <div className="canvas-toolbar-group">
                  <select
                    className="canvas-version-select"
                    aria-label="Canvas version"
                    value={history.activeVersion}
                    onChange={(e) => {
                      const v = Number(e.target.value)
                      history.selectVersion(v)
                      const target = history.versions.find((item) => item.version === v)
                      if (target) edit(target.content)
                    }}
                  >
                    {history.versions.map((v) => (
                      <option key={v.version} value={v.version}>
                        v{v.version} · {v.label}
                      </option>
                    ))}
                  </select>
                  <button
                    type="button"
                    aria-label="Undo canvas version"
                    disabled={!history.canUndo}
                    onClick={stepBack}
                  >
                    <Undo2 size={13} aria-hidden="true" />
                  </button>
                  <button
                    type="button"
                    aria-label="Redo canvas version"
                    disabled={!history.canRedo}
                    onClick={stepForward}
                  >
                    <Redo2 size={13} aria-hidden="true" />
                  </button>
                </div>
              )

  const canCopyText = isEditable && !(artifactType === 'svg' && artifact?.url && !content)
  const handleCopyText = async () => {
    try {
      await navigator.clipboard.writeText(content)
      setTextCopied(true)
      setTimeout(() => setTextCopied(false), 1800)
    } catch { /* The clipboard may be unavailable. */ }
  }

  const modes = [
    ...(isDualMode ? [{ id: 'preview' as const, label: 'Preview', icon: <Eye size={15} aria-hidden="true" /> }] : []),
    ...(isEditable ? [
      { id: 'code' as const, label: 'Code', icon: <Code size={15} aria-hidden="true" /> },
      { id: 'edit' as const, label: 'Edit', icon: <Pencil size={14} aria-hidden="true" /> },
    ] : []),
  ]
  const fileUrl = artifact?.url || mediaUrl
  const moreItems: MoreMenuItem[] = [
    { label: copied ? 'Path copied' : 'Copy path', icon: <Link size={14} />, onSelect: () => { void handleCopyPath() } },
    ...(activeTab === 'edit' && history.versions.length > 1 ? [
      { label: 'Undo edit', icon: <Undo2 size={14} />, disabled: !history.canUndo, onSelect: stepBack },
      { label: 'Redo edit', icon: <Redo2 size={14} />, disabled: !history.canRedo, onSelect: stepForward },
    ] : []),
    ...(dirty ? [{ label: 'Discard changes', title: 'Go back to the saved file', icon: <X size={14} />, onSelect: () => setFileDraft(editKey, null) }] : []),
    ...(!mediaPreview ? [{ label: 'Reload', title: 'Reload content from file', icon: <RefreshCw size={14} />, disabled: loading, onSelect: () => { void fetchContent(true) } }] : []),
    ...(fileUrl || content ? [{ label: 'Download', title: `Download ${fileName}`, icon: <Download size={14} />, onSelect: handleDownload }] : []),
    ...(artifactType === 'html'
      ? [{ label: 'Open in browser', icon: <ExternalLink size={14} />, disabled: openingBrowser, onSelect: () => { void handleOpenInMintBrowser() } }]
      : fileUrl ? [{ label: 'Open in new window', icon: <ExternalLink size={14} />, onSelect: () => { window.open(fileUrl, '_blank', 'noopener,noreferrer') } }] : []),
    ...(artifactType === 'html' && activeTab === 'preview' ? ([
      ['desktop', 'Desktop width', <Monitor size={14} />], ['tablet', 'Tablet width', <Tablet size={14} />], ['mobile', 'Mobile width', <Smartphone size={14} />],
    ] as const).map(([id, label, icon]) => ({ label, icon, checked: viewport === id, onSelect: () => setViewport(id) })) : []),
  ]
  const folder = filePath.replace(/\\/g, '/').slice(0, -fileName.length)

  if (!artifact) return null

  const saveControls = (canSave || saved) && (
    <span className="file-save" role="status">
      {canSave
        ? <button type="button" className="file-save-btn" disabled={saving || changedOnDisk} onClick={() => { void handleSave() }} title="Save (Ctrl+S)">{saving ? 'Saving…' : 'Save'}</button>
        : 'Saved'}
    </span>
  )

  // Under a Tools tab: one quiet row, with the path on the left and actions on the right.
  const tabHeader = (
    <header className="tool-header file-header">
      <button
        type="button"
        className="file-header-path artifact-preview-header-drag"
        onClick={() => { void handleCopyPath() }}
        draggable={Boolean(filePath)}
        onDragStart={event => setWorkspaceDragData(event.dataTransfer, { path: filePath, root: sourceWorkspace, url: imageUrl || artifact.url })}
        aria-label={copied ? 'Path copied' : 'Copy path'}
        title={`${filePath}\nClick to copy path, or drag to chat`}
      >
        {copied ? 'Path copied' : <bdi><span className="file-header-folder">{folder}</span>{fileName}</bdi>}
      </button>
      {artifactType === 'image' && imageDimensions && <span className="file-header-note" title="Image dimensions (width × height)">{imageDimensions.width} × {imageDimensions.height}</span>}
      {saveControls}
      {modes.length > 0 && (
        <div className="file-header-modes" role="group" aria-label="View">
          {modes.map(mode => (
            <button key={mode.id} type="button" className="tool-header-btn" aria-label={mode.label} title={mode.label} aria-pressed={activeTab === mode.id} onClick={() => setActiveTab(mode.id)}>{mode.icon}</button>
          ))}
        </div>
      )}
      {canCopyText && (
        <button type="button" className="tool-header-btn" onClick={() => { void handleCopyText() }} aria-label={textCopied ? 'Copied' : 'Copy content'} title={textCopied ? 'Copied' : 'Copy content'}>
          {textCopied ? <Check size={15} aria-hidden="true" /> : <Copy size={14} aria-hidden="true" />}
        </button>
      )}
      {headerActions}
      <MoreMenu label="More file actions" items={moreItems} />
    </header>
  )

  return (
    <aside
      className="artifact-preview-panel"
      onKeyDown={event => {
        if (!isEditable || !(event.ctrlKey || event.metaKey) || event.altKey || event.shiftKey || event.key.toLowerCase() !== 's') return
        event.preventDefault()
        void handleSave()
      }}
      style={{
        display: 'flex',
        flexDirection: 'column',
        width: 'var(--preview-width, 50%)',
        minWidth: '280px',
        maxWidth: 'none',
        height: '100%',
        background: 'var(--panel-bg, #1e1e20)',
        color: 'var(--text-main, #e8e8ea)',
        position: 'relative',
        zIndex: 10,
        overflow: 'hidden',
      }}
    >
      {inToolsTab ? tabHeader : <header
        style={{
          display: 'flex',
          alignItems: 'center',
          justifyContent: 'space-between',
          padding: '10px 14px',
          borderBottom: '1px solid var(--border)',
          background: 'var(--surface-bg, #252527)',
          gap: '8px',
          flexShrink: 0,
        }}
      >
        <div
          className="artifact-preview-header-drag"
          draggable={Boolean(filePath)}
          onDragStart={filePath ? (event) => {
            setWorkspaceDragData(event.dataTransfer, {
              path: filePath,
              root: sourceWorkspace,
              url: imageUrl || artifact?.url,
            })
          } : undefined}
          style={{
            display: 'flex',
            alignItems: 'center',
            gap: '8px',
            minWidth: 0,
            cursor: filePath ? 'grab' : undefined,
          }}
          title={filePath ? `${filePath} (Drag to chat)` : undefined}
        >
          <span
            style={{
              display: 'inline-flex',
              alignItems: 'center',
              justifyContent: 'center',
              width: '24px',
              height: '24px',
              borderRadius: 'var(--radius-xs, 4px)',
              background: 'color-mix(in srgb, var(--accent) 15%, transparent)',
              color: 'var(--interactive-fg)',
              flexShrink: 0,
            }}
            title={artifactType.toUpperCase()}
            aria-label={`${artifactType} artifact`}
          >
            {renderArtifactTypeIcon(artifactType)}
          </span>
          <div style={{ minWidth: 0, display: 'flex', flexDirection: 'column' }}>
            <span
              style={{
                fontWeight: 600,
                fontSize: '0.86rem',
                color: 'var(--text-main)',
                overflow: 'hidden',
                textOverflow: 'ellipsis',
                whiteSpace: 'nowrap',
              }}
              title={filePath}
            >
              {fileName}
            </span>
            <button
              type="button"
              onClick={handleCopyPath}
              style={{
                background: 'none',
                border: 'none',
                color: copied ? 'var(--accent)' : 'var(--text-muted)',
                fontSize: '0.7rem',
                padding: 0,
                cursor: 'pointer',
                textAlign: 'left',
                display: 'inline-flex',
                alignItems: 'center',
                gap: '4px',
              }}
            >
              {copied ? 'Path Copied' : 'Copy path'}
            </button>
          </div>
        </div>

        {/* Center: Tabs & Viewport */}
        <div style={{ display: 'flex', alignItems: 'center', gap: '6px' }}>
          {saveControls}
          {/* Dual-mode (Preview vs Code): Only for HTML, SVG, and Markdown */}
          {isDualMode ? (
            <div
              style={{
                display: 'inline-flex',
                padding: '2px',
                background: 'color-mix(in srgb, var(--text-main) 6%, transparent)',
                borderRadius: 'var(--radius-sm, 6px)',
                border: '1px solid var(--border)',
              }}
            >
              <button
                type="button"
                onClick={() => setActiveTab('preview')}
                style={{
                  background: activeTab === 'preview' ? 'var(--accent)' : 'transparent',
                  color: activeTab === 'preview' ? 'var(--text-on-accent)' : 'var(--text-muted)',
                  border: 'none',
                  borderRadius: 'var(--radius-xs, 4px)',
                  padding: '3px 9px',
                  fontSize: '0.75rem',
                  fontWeight: 500,
                  cursor: 'pointer',
                  transition: 'all 0.15s ease',
                }}
              >
                Preview
              </button>
              <button
                type="button"
                onClick={() => setActiveTab('code')}
                style={{
                  background: activeTab === 'code' ? 'var(--accent)' : 'transparent',
                  color: activeTab === 'code' ? 'var(--text-on-accent)' : 'var(--text-muted)',
                  border: 'none',
                  borderRadius: 'var(--radius-xs, 4px)',
                  padding: '3px 9px',
                  fontSize: '0.75rem',
                  fontWeight: 500,
                  cursor: 'pointer',
                  transition: 'all 0.15s ease',
                }}
              >
                Code
              </button>
              {isEditable && (
                <button
                  type="button"
                  onClick={() => setActiveTab('edit')}
                  style={{
                    background: activeTab === 'edit' ? 'var(--accent)' : 'transparent',
                    color: activeTab === 'edit' ? 'var(--text-on-accent)' : 'var(--text-muted)',
                    border: 'none',
                    borderRadius: 'var(--radius-xs, 4px)',
                    padding: '3px 9px',
                    fontSize: '0.75rem',
                    fontWeight: 500,
                    cursor: 'pointer',
                    transition: 'all 0.15s ease',
                  }}
                >
                  Edit
                </button>
              )}
            </div>
          ) : (
            <div style={{ display: 'inline-flex', alignItems: 'center', gap: '6px' }}>
              {isEditable && (
                <button
                  type="button"
                  onClick={() => setActiveTab(activeTab === 'edit' ? 'code' : 'edit')}
                  style={{
                    display: 'inline-flex',
                    alignItems: 'center',
                    gap: '4px',
                    padding: '3px 9px',
                    borderRadius: '6px',
                    border: '1px solid var(--border)',
                    background: activeTab === 'edit' ? 'var(--accent)' : 'transparent',
                    color: activeTab === 'edit' ? 'var(--text-on-accent)' : 'var(--text-main)',
                    fontSize: '0.72rem',
                    fontWeight: 500,
                    cursor: 'pointer',
                  }}
                >
                  <Pencil size={11} aria-hidden="true" />
                  {activeTab === 'edit' ? 'View' : 'Edit'}
                </button>
              )}
              <div
                style={{
                  display: 'inline-flex',
                  alignItems: 'center',
                  gap: '5px',
                  padding: '3px 10px',
                  background:
                    artifactType === 'image' || artifactType === 'code'
                      ? 'color-mix(in srgb, var(--accent) 10%, transparent)'
                      : 'color-mix(in srgb, var(--text-main) 6%, transparent)',
                  borderRadius: '9999px',
                  border:
                    artifactType === 'image' || artifactType === 'code'
                      ? '1px solid color-mix(in srgb, var(--accent) 25%, transparent)'
                      : '1px solid var(--border)',
                  color: artifactType === 'image' || artifactType === 'code' ? 'var(--accent)' : 'var(--text-muted)',
                  fontSize: '0.72rem',
                  fontWeight: 500,
                  letterSpacing: '0.01em',
                }}
              >
                {artifactType === 'code' ? (
                  <FileCode size={12} strokeWidth={2.2} aria-hidden="true" />
                ) : artifactType === 'image' ? (
                  <ImageIcon size={12} strokeWidth={2.2} aria-hidden="true" />
                ) : (
                  <Eye size={12} strokeWidth={2.2} aria-hidden="true" />
                )}
                <span>
                  {artifactType === 'code'
                    ? codeLabel
                    : artifactType === 'image'
                      ? imageFormatLabel
                      : artifactType === 'file'
                        ? 'Details'
                        : 'Preview'}
                </span>
              </div>
              {versionControls}
              {artifactType === 'image' && imageDimensions && (
                <div
                  style={{
                    display: 'inline-flex',
                    alignItems: 'center',
                    padding: '3px 9px',
                    borderRadius: '9999px',
                    background: 'color-mix(in srgb, var(--text-main) 6%, transparent)',
                    border: '1px solid var(--border)',
                    fontSize: '0.7rem',
                    color: 'var(--text-muted)',
                    fontFamily: 'var(--font-mono, monospace)',
                    letterSpacing: '0.01em',
                    whiteSpace: 'nowrap',
                  }}
                  title="Image dimensions (width × height)"
                >
                  {imageDimensions.width} × {imageDimensions.height} px
                </div>
              )}
            </div>
          )}

          {/* Viewport switcher for HTML */}
          {activeTab === 'preview' && artifactType === 'html' && (
            <div
              style={{
                display: 'inline-flex',
                padding: '2px',
                background: 'color-mix(in srgb, var(--text-main) 6%, transparent)',
                borderRadius: 'var(--radius-sm, 6px)',
                border: '1px solid var(--border)',
              }}
            >
              <button
                type="button"
                onClick={() => setViewport('desktop')}
                title="Desktop 100%"
                style={{
                  background: viewport === 'desktop' ? 'color-mix(in srgb, var(--text-main) 12%, transparent)' : 'transparent',
                  color: viewport === 'desktop' ? 'var(--text-main)' : 'var(--text-muted)',
                  border: 'none',
                  borderRadius: 'var(--radius-xs, 4px)',
                  padding: '3px 7px',
                  cursor: 'pointer',
                  fontSize: '0.72rem',
                }}
              >
                Desktop
              </button>
              <button
                type="button"
                onClick={() => setViewport('tablet')}
                title="Tablet (768px)"
                style={{
                  background: viewport === 'tablet' ? 'color-mix(in srgb, var(--text-main) 12%, transparent)' : 'transparent',
                  color: viewport === 'tablet' ? 'var(--text-main)' : 'var(--text-muted)',
                  border: 'none',
                  borderRadius: 'var(--radius-xs, 4px)',
                  padding: '3px 7px',
                  cursor: 'pointer',
                  fontSize: '0.72rem',
                }}
              >
                Tablet
              </button>
              <button
                type="button"
                onClick={() => setViewport('mobile')}
                title="Mobile (375px)"
                style={{
                  background: viewport === 'mobile' ? 'color-mix(in srgb, var(--text-main) 12%, transparent)' : 'transparent',
                  color: viewport === 'mobile' ? 'var(--text-main)' : 'var(--text-muted)',
                  border: 'none',
                  borderRadius: 'var(--radius-xs, 4px)',
                  padding: '3px 7px',
                  cursor: 'pointer',
                  fontSize: '0.72rem',
                }}
              >
                Mobile
              </button>
            </div>
          )}
        </div>

        {/* Right actions */}
        <div style={{ display: 'flex', alignItems: 'center', gap: '4px' }}>
          {!mediaPreview && <button
            type="button"
            onClick={() => { void fetchContent(true) }}
            disabled={loading}
            title="Reload content from file"
            style={{
              background: 'none',
              border: 'none',
              color: 'var(--text-muted)',
              padding: '5px',
              borderRadius: 'var(--radius-xs, 4px)',
              cursor: 'pointer',
              display: 'inline-flex',
              alignItems: 'center',
            }}
          >
            <svg
              width="14"
              height="14"
              viewBox="0 0 24 24"
              fill="none"
              stroke="currentColor"
              strokeWidth="2"
              strokeLinecap="round"
              strokeLinejoin="round"
              style={{ animation: loading ? 'spin 1s linear infinite' : 'none' }}
            >
              <polyline points="23 4 23 10 17 10" />
              <polyline points="1 20 1 14 7 14" />
              <path d="M3.51 9a9 9 0 0 1 14.85-3.36L23 10M1 14l4.64 4.36A9 9 0 0 0 20.49 15" />
            </svg>
          </button>}

          {artifactType === 'html' && <button
            type="button"
            onClick={() => { void handleOpenInMintBrowser() }}
            disabled={openingBrowser}
            aria-label="Open preview"
            aria-busy={openingBrowser}
            title={openingBrowser ? 'Opening preview…' : 'Open preview'}
            style={{
              background: 'none',
              border: 'none',
              color: 'var(--text-muted)',
              padding: '5px',
              borderRadius: 'var(--radius-xs, 4px)',
              cursor: 'pointer',
              display: 'inline-flex',
              alignItems: 'center',
            }}
          >
            <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
              <path d="M18 13v6a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2h6" />
              <polyline points="15 3 21 3 21 9" />
              <line x1="10" y1="14" x2="21" y2="3" />
            </svg>
          </button>}

          {(artifact?.url || mediaUrl || content) && (
            <button
              type="button"
              onClick={handleDownload}
              title={`Download ${fileName}`}
              aria-label={`Download ${fileName}`}
              style={{
                background: 'none',
                border: 'none',
                color: 'var(--text-muted)',
                padding: '5px',
                borderRadius: 'var(--radius-xs, 4px)',
                cursor: 'pointer',
                display: 'inline-flex',
                alignItems: 'center',
              }}
            >
              <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
                <path d="M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4" />
                <polyline points="7 10 12 15 17 10" />
                <line x1="12" y1="15" x2="12" y2="3" />
              </svg>
            </button>
          )}

          {(artifact?.url || mediaUrl) && (
            <button
              type="button"
              onClick={() => {
                const target = artifact?.url || mediaUrl
                if (target) window.open(target, '_blank', 'noopener,noreferrer')
              }}
              title="Open in new window"
              aria-label="Open in new window"
              style={{
                background: 'none',
                border: 'none',
                color: 'var(--text-muted)',
                padding: '5px',
                borderRadius: 'var(--radius-xs, 4px)',
                cursor: 'pointer',
                display: 'inline-flex',
                alignItems: 'center',
              }}
            >
              <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
                <path d="M18 13v6a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2h6" />
                <polyline points="15 3 21 3 21 9" />
                <line x1="10" y1="14" x2="21" y2="3" />
              </svg>
            </button>
          )}

          <button
              type="button"
              onClick={onClose}
              title="Close preview Panel"
              style={{
                background: 'none',
                border: 'none',
                color: 'var(--text-muted)',
                padding: '5px',
                borderRadius: 'var(--radius-xs, 4px)',
                cursor: 'pointer',
                display: 'inline-flex',
                alignItems: 'center',
              }}
            >
              <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
                <line x1="18" y1="6" x2="6" y2="18" />
                <line x1="6" y1="6" x2="18" y2="18" />
              </svg>
            </button>
        </div>
      </header>}

      {browserError && (
        <div role="alert" style={{ padding: '8px 14px', fontSize: '0.8rem', color: 'var(--status-error, #f87171)', flexShrink: 0 }}>
          Could not open preview: {browserError}
        </div>
      )}

      {saveError && <div className="file-notice is-error" role="alert"><span>Could not save: {saveError}</span></div>}
      {changedOnDisk && (
        <div className="file-notice" role="alert">
          <span>The file changed on disk.</span>
          <button type="button" onClick={() => setFileDraft(editKey, { content, baseline: diskText })}>Keep mine</button>
          <button type="button" onClick={() => setFileDraft(editKey, null)}>Use disk version</button>
        </div>
      )}
      {dirty && activeTab === 'preview' && artifactType === 'html' && artifact.url && (
        <div className="file-notice"><span>The preview shows the saved file.</span></div>
      )}

      {/* Main Content Area */}
      <div
        style={{
          flex: 1,
          overflow: 'auto',
          display: 'flex',
          flexDirection: 'column',
          alignItems: 'center',
          justifyContent: 'flex-start',
          background: activeTab === 'preview' && artifactType === 'html' ? 'var(--input-bg, #0a0a0b)' : 'transparent',
          padding: activeTab === 'preview' && artifactType === 'html' ? '16px' : '0',
        }}
      >
        {error ? (
          <div style={{ padding: '24px', textAlign: 'center', color: 'var(--status-error, #f87171)' }}>
            <p style={{ fontWeight: 600, marginBottom: '8px' }}>Error loading preview</p>
            <p style={{ fontSize: '0.8rem', opacity: 0.8 }}>{error}</p>
            <button
              type="button"
              onClick={() => { void fetchContent(true) }}
              style={{
                marginTop: '12px',
                padding: '4px 12px',
                borderRadius: 'var(--radius-xs, 4px)',
                background: 'var(--hover-delete-bg, rgba(239, 68, 68, 0.15))',
                color: 'var(--status-error, #f87171)',
                border: '1px solid color-mix(in srgb, var(--status-error, #ef4444) 30%, transparent)',
                cursor: 'pointer',
                fontSize: '0.78rem',
              }}
            >
              Retry
            </button>
          </div>
        ) : artifactType === 'file' ? (
          <WorkspaceFileInfo key={`${sourceWorkspace}:${filePath}`} path={filePath} root={sourceWorkspace} />
        ) : artifactType === 'pdf' && (artifact.url || mediaUrl) ? (
          <Suspense fallback={<p role="status">Loading PDF viewer…</p>}><WorkspacePdfPreview key={artifact.url || mediaUrl} url={artifact.url || mediaUrl} path={filePath} root={sourceWorkspace} byteLength={artifact.byteLength || mediaByteLength} range={artifact.range} /></Suspense>
        ) : (artifactType === 'audio' || artifactType === 'video') && (artifact.url || mediaUrl) ? (
          <WorkspaceMediaPreview key={artifact.url || mediaUrl} kind={artifactType} url={artifact.url || mediaUrl} fallbackUrl={artifact.fallbackUrl || mediaFallbackUrl} path={filePath} root={sourceWorkspace} mimeType={artifact.mimeType} />
        ) : activeTab === 'code' ? (
          <div style={{ width: '100%', height: '100%', overflow: 'auto', padding: inToolsTab ? 0 : '12px' }}>
            <ChatCodeBlock code={content} language={language} defaultShowLineNumbers bare={inToolsTab} />
          </div>
        ) : artifactType === 'html' && activeTab === 'preview' ? (
          <div
            style={{
              width: viewport === 'mobile' ? '375px' : viewport === 'tablet' ? '768px' : '100%',
              maxWidth: '100%',
              height: '100%',
              background: '#ffffff',
              borderRadius: viewport === 'desktop' ? '0px' : 'var(--radius-md, 8px)',
              overflow: 'hidden',
              boxShadow: viewport === 'desktop' ? 'none' : 'var(--shadow-md, 0 10px 25px rgba(0,0,0,0.5))',
              border: viewport === 'desktop' ? 'none' : '1px solid var(--border)',
              transition: 'width 0.25s cubic-bezier(0.4, 0, 0.2, 1)',
            }}
          >
            {/* Served documents use their own loopback origin so relative assets can load. */}
            <iframe
              title={fileName}
              key={reloadRevision}
              src={artifact.url}
              srcDoc={artifact.url ? undefined : injectIframeErrorBridge(content)}
              sandbox={artifact.url ? 'allow-scripts allow-forms allow-modals allow-same-origin' : 'allow-scripts allow-forms allow-modals'}
              style={{
                width: '100%',
                height: '100%',
                border: 'none',
                background: '#ffffff',
              }}
            />
          </div>
        ) : artifactType === 'image' || (artifactType === 'svg' && artifact.url && activeTab === 'preview') ? (
          <div style={{ width: '100%', height: '100%', padding: '24px', display: 'flex', alignItems: 'center', justifyContent: 'center', overflow: 'hidden' }}>
            <ZoomableImage
              key={reloadRevision}
              src={dirty ? `data:image/svg+xml;charset=utf-8,${encodeURIComponent(content)}` : imageUrl || artifact.url || ''}
              alt={fileName}
              onDimensions={(width, height) => setImageDimensions((prev) =>
                prev?.width === width && prev?.height === height ? prev : { width, height })}
              onDragStart={(event) => {
                setWorkspaceDragData(event.dataTransfer, {
                  path: filePath,
                  root: sourceWorkspace,
                  url: imageUrl || artifact?.url,
                })
              }}
            />
          </div>
        ) : artifactType === 'svg' && activeTab === 'preview' ? (
          <div
            style={{
              width: '100%',
              height: '100%',
              display: 'flex',
              alignItems: 'center',
              justifyContent: 'center',
              padding: '24px',
              backgroundImage:
                'linear-gradient(45deg, color-mix(in srgb, var(--text-main) 4%, transparent) 25%, transparent 25%), linear-gradient(-45deg, color-mix(in srgb, var(--text-main) 4%, transparent) 25%, transparent 25%), linear-gradient(45deg, transparent 75%, color-mix(in srgb, var(--text-main) 4%, transparent) 75%), linear-gradient(-45deg, transparent 75%, color-mix(in srgb, var(--text-main) 4%, transparent) 75%)',
              backgroundSize: '20px 20px',
              backgroundPosition: '0 0, 0 10px, 10px -10px, -10px 0px',
              overflow: 'auto',
            }}
          >
            <div
              style={{ maxWidth: '90%', maxHeight: '90%', display: 'flex', alignItems: 'center', justifyContent: 'center' }}
              dangerouslySetInnerHTML={{ __html: content }}
            />
          </div>
        ) : activeTab === 'edit' && isEditable ? (
          <div className="canvas-editor-container">
            {pendingProposal && (
              <CanvasDiffView
                proposal={pendingProposal}
                onAccept={() => {
                  const nextContent = applyLineRangeEdit(
                    content,
                    pendingProposal.startLine,
                    pendingProposal.endLine,
                    pendingProposal.proposedText,
                  )
                  edit(nextContent)
                  history.pushVersion(nextContent, pendingProposal.instruction.slice(0, 18))
                  onAcceptProposal?.()
                }}
                onReject={() => onRejectProposal?.()}
              />
            )}
            {selectionRange && onRequestCanvasEdit && (
              <CanvasSelectionBar
                startLine={selectionRange.startLine}
                endLine={selectionRange.endLine}
                selectedText={selectionRange.text}
                onRunInstruction={(instruction) => {
                  onRequestCanvasEdit({
                    path: filePath,
                    fullContent: content,
                    startLine: selectionRange.startLine,
                    endLine: selectionRange.endLine,
                    selectedText: selectionRange.text,
                    instruction,
                  })
                  setSelectionRange(null)
                }}
                onDismiss={() => setSelectionRange(null)}
              />
            )}
            <FileEditor
              name={fileName}
              value={content.replace(/\r\n/g, '\n')}
              language={language}
              readOnly={loading && baseline === null}
              onChange={edit}
              onBlur={() => history.pushVersion(content, 'Manual edit')}
              onSelectLines={setSelectionRange}
            />
          </div>
        ) : artifactType === 'markdown' ? (
          <div
            style={{
              width: '100%',
              height: '100%',
              overflow: 'auto',
              padding: '20px 24px',
              lineHeight: 1.6,
              color: 'var(--text-chat, var(--text-main))',
            }}
          >
            {renderFormattedMessage(content)}
          </div>
        ) : (
          <div style={{ width: '100%', height: '100%', overflow: 'auto', padding: inToolsTab ? 0 : '12px' }}>
            <ChatCodeBlock code={content} language={language} defaultShowLineNumbers bare={inToolsTab} />
          </div>
        )}
      </div>
      {runtimeError && (
        <div className="canvas-runtime-error-banner" role="alert">
          <span>Preview error: {runtimeError}</span>
          {artifact && onFixRuntimeError && (
            <button
              type="button"
              className="canvas-fix-ai-btn"
              onClick={() => onFixRuntimeError(artifact, runtimeError)}
            >
              <Wrench size={12} aria-hidden="true" />
              Fix with AI
            </button>
          )}
        </div>
      )}
    </aside>
  )
}
