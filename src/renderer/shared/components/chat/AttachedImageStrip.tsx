import { memo, useEffect, useRef, useState } from 'react'
import { X } from 'lucide-react'
import type { ArtifactFile } from '../../utils/artifacts'
import { libraryPlatform } from '../../platform'
import '../../css/viewed-images.css'
import '../../css/attached-images.css'

export interface AttachedImageItem {
  id: string
  name: string
  src: string
  fullSrc?: string
  libraryItemId?: string
}

/**
 * Remove `[Image #1]`, `[Image #2]`, etc. placeholders from user message text
 * when actual image thumbnails are rendered alongside the message on Desktop/Web.
 */
export function stripImagePlaceholders(text: string): string {
  return text
    .replace(/(?:^|\s)\[Image #\d+\](?=\s|$)/g, ' ')
    .replace(/[ \t]{2,}/g, ' ')
    .trim()
}

export const AttachedImageStrip = memo(function AttachedImageStrip({
  images,
  onOpenArtifact,
}: {
  images: AttachedImageItem[]
  onOpenArtifact?: (artifact: ArtifactFile) => void
}) {
  const [expanded, setExpanded] = useState<AttachedImageItem | null>(null)
  const [openingId, setOpeningId] = useState<string | null>(null)
  const dialogRef = useRef<HTMLDialogElement>(null)

  useEffect(() => {
    if (expanded) {
      dialogRef.current?.showModal()
    }
  }, [expanded])

  if (!images.length) return null

  const isSingle = images.length === 1

  const handleOpen = async (image: AttachedImageItem) => {
    if (onOpenArtifact) {
      if (openingId) return
      setOpeningId(image.id)
      try {
        let imageUrl = ''
        let isObjectUrl = false

        if (image.libraryItemId) {
          try {
            const blob = await libraryPlatform.readLibraryFile(image.libraryItemId, false)
            imageUrl = URL.createObjectURL(blob)
            isObjectUrl = true
          } catch {
            // Fall back to inline fullSrc or thumbnail src
          }
        }

        if (!imageUrl) {
          imageUrl = image.fullSrc || image.src
        }

        if (imageUrl) {
          onOpenArtifact({
            path: `sources/${image.id}/${image.name}`,
            url: imageUrl,
            type: 'image',
            objectUrl: isObjectUrl,
          })
          return
        }
      } finally {
        setOpeningId(null)
      }
    }
    setExpanded(image)
  }

  return (
    <div className="chat-attached-images" data-attached-images={images.length}>
      {images.map((image) => (
        <button
          key={image.id}
          type="button"
          className={`chat-attached-image-btn${isSingle ? ' is-single' : ''}`}
          data-attached-image={image.id}
          aria-label={`View attached image: ${image.name}`}
          title={onOpenArtifact ? `${image.name} — Open in Tools` : `${image.name} — Click to expand`}
          onClick={() => { void handleOpen(image) }}
        >
          <img
            src={image.src}
            alt={image.name}
            loading="lazy"
          />
        </button>
      ))}
      <dialog
        ref={dialogRef}
        className="viewed-image-dialog"
        aria-label={expanded ? `Image preview: ${expanded.name}` : 'Image preview'}
        onClose={() => setExpanded(null)}
        onClick={(event) => {
          if (event.target === event.currentTarget) {
            dialogRef.current?.close()
          }
        }}
      >
        {expanded && (
          <>
            <header>
              <span title={expanded.name}>{expanded.name}</span>
              <button
                type="button"
                aria-label="Close image preview"
                onClick={() => dialogRef.current?.close()}
              >
                <X size={18} />
              </button>
            </header>
            <img src={expanded.fullSrc || expanded.src} alt={expanded.name} />
          </>
        )}
      </dialog>
    </div>
  )
})
