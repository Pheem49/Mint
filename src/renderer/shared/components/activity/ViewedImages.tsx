import type { ArtifactFile } from '../../utils/artifacts'
import { memo, useEffect, useMemo, useState, type DragEvent as ReactDragEvent } from 'react'
import ImageDialog from '../ui/ImageDialog'
import type { AgentProgress } from '../../types'
import { isUserAttachmentMirrorPath, viewedImagesFrom, type ViewedImageItem } from '../../utils/viewedImages'
import { resolveWorkspaceRelativePath, setWorkspaceDragData } from '../../utils/workspaceDrag'
import { mediaPlatform } from '../../platform'
import '../../css/viewed-images.css'

/** File name (a download link once loaded), then whatever is known about the image. */
function ImageCaption({ image, src }: { image: ViewedImageItem; src: string }) {
  const { size, metadata } = image.artifact || {}
  const details = [
    size ? `${(size / 1024).toFixed(1)} KB` : '',
    metadata?.width && metadata.height ? `${metadata.width} × ${metadata.height}` : '',
  ].filter(Boolean).join(' · ')
  return <figcaption>
    <span className="viewed-image-file">
      {src
        ? <a href={src} download={image.name} title={`Download ${image.path}`}>{image.name}</a>
        : <span title={image.path}>{image.name}</span>}
      {details && <span className="viewed-image-details">{details}</span>}
    </span>
    {metadata?.url && <span className="viewed-image-origin" title={metadata.url}>{metadata.url}</span>}
    {metadata?.capturedAt && <time className="viewed-image-origin" dateTime={metadata.capturedAt}>{metadata.capturedAt}</time>}
  </figcaption>
}

export function ViewedImage({
  image,
  chatId,
  workspacePath,
  variant = 'card',
  onOpenArtifact,
}: {
  image: ViewedImageItem
  chatId?: string
  workspacePath?: string
  variant?: 'card' | 'inline'
  onOpenArtifact?: (artifact: ArtifactFile) => void
}) {
  const [src, setSrc] = useState(image.src || '')
  const [broken, setBroken] = useState(false)
  const [expanded, setExpanded] = useState(false)

  useEffect(() => {
    if (image.src) {
      setSrc(image.src)
      setBroken(false)
      return
    }
    if (image.artifactId) {
      let active = true
      let loaded = ''
      mediaPlatform.readMcpArtifact(image.artifactId, chatId).then(url => {
        if (!active) { if (url.startsWith('blob:')) URL.revokeObjectURL(url); return }
        loaded = url
        setSrc(url)
        setBroken(false)
      }).catch(() => {
        if (active) setBroken(true)
      })
      return () => {
        active = false
        if (loaded.startsWith('blob:')) URL.revokeObjectURL(loaded)
      }
    }
  }, [image.src, image.artifactId, chatId])

  const handleOpen = () => {
    if (onOpenArtifact && src) {
      onOpenArtifact({
        path: image.path || image.name,
        workspacePath: workspacePath || undefined,
        url: src,
        type: 'image',
      })
      return
    }
    setExpanded(true)
  }

  const handleDragStart = (event: ReactDragEvent) => {
    event.stopPropagation()
    const rawPath = image.path || image.name
    setWorkspaceDragData(event.dataTransfer, {
      path: resolveWorkspaceRelativePath(rawPath, workspacePath),
      root: workspacePath,
      url: src,
    })
  }

  if (variant === 'inline') {
    return (
      <figure className="viewed-image-inline" data-activity-image={image.id}>
        {broken || !src ? (
          <p className="viewed-image-inline-status" role="status">
            {broken ? 'Image preview unavailable' : 'Loading image…'}
          </p>
        ) : (
          <button
            type="button"
            className="viewed-image-inline-btn"
            aria-label={`Expand ${image.name}`}
            title={onOpenArtifact ? 'Open full image in Tools Surface' : `Expand ${image.name}`}
            onClick={handleOpen}
            draggable
            onDragStart={handleDragStart}
          >
            <img
              src={src}
              alt={`Viewed image: ${image.name}`}
              loading="lazy"
              onError={() => setBroken(true)}
              draggable
              onDragStart={handleDragStart}
            />
            <span className="viewed-image-inline-overlay">
              <span className="viewed-image-inline-badge">{onOpenArtifact ? 'Open in Tools' : 'Click to zoom'}</span>
            </span>
          </button>
        )}
        {expanded && src && <ImageDialog src={src} name={image.name} title={image.path} onClose={() => setExpanded(false)} />}
      </figure>
    )
  }

  return <figure className="viewed-image" data-viewed-image={image.id}>
    {broken || !src ? <p className="viewed-image-error" role="status">{broken ? 'Image preview unavailable' : 'Loading image…'}</p> :
      <button
        type="button"
        className="viewed-image-button"
        aria-label={`Expand ${image.name}`}
        title={onOpenArtifact ? 'Open full image in Tools Surface' : `Expand ${image.name}`}
        onClick={handleOpen}
        draggable
        onDragStart={handleDragStart}
      >
        <img
          src={src}
          alt={`Viewed image: ${image.name}`}
          loading="lazy"
          onError={() => setBroken(true)}
          draggable
          onDragStart={handleDragStart}
        />
      </button>}
    <ImageCaption image={image} src={broken ? '' : src} />
    {expanded && src && <ImageDialog src={src} name={image.name} title={image.path} onClose={() => setExpanded(false)} />}
  </figure>
}

export default memo(function ViewedImages({
  progress,
  chatId,
  workspacePath,
  onOpenArtifact,
}: {
  progress: AgentProgress[]
  chatId?: string
  workspacePath?: string
  onOpenArtifact?: (artifact: ArtifactFile) => void
}) {
  const images = useMemo(
    () => viewedImagesFrom(progress).filter(img => !isUserAttachmentMirrorPath(img.path || img.name)),
    [progress],
  )
  if (!images.length) return null
  return <section className="viewed-images" aria-label="Images from Mint">
    {images.map(image => <ViewedImage key={image.id} image={image} chatId={chatId} workspacePath={workspacePath} onOpenArtifact={onOpenArtifact} />)}
  </section>
})

