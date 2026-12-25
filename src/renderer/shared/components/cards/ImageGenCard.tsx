import React, { useContext, useState } from 'react'
import { Sparkles } from 'lucide-react'
import ImageDialog from '../ui/ImageDialog'
import { mediaPlatform } from '../../platform'
import { OpenArtifactContext } from './openArtifactContext'

export interface ImageGenHit {
  url: string
}

export interface ImageGenData {
  prompt: string
  model?: string
  provider?: string
  images: ImageGenHit[]
}

// Local, self-contained variant of shared/utils/markdown.tsx's resolveMediaUrl —
// duplicated instead of imported to avoid a circular import (markdown.tsx renders this card).
function resolveUrl(url: string): string {
  if (!url) return ''
  if (url.startsWith('data:') || url.startsWith('http://') || url.startsWith('https://')) {
    return url
  }
  if (url.startsWith('/api/')) {
    const origin = typeof window !== 'undefined' && window.location.port === '9000'
      ? 'http://localhost:3000'
      : (typeof window !== 'undefined' ? window.location.origin : '')
    return `${origin}${url}`
  }
  return url
}

function GeneratedImageTile({ url, single }: { url: string; single: boolean }) {
  const [broken, setBroken] = useState(false)
  const [expanded, setExpanded] = useState(false)
  const openArtifact = useContext(OpenArtifactContext)
  const src = resolveUrl(url)
  const name = url.startsWith('data:') ? 'generated-image.png' : url.split('?')[0].split('/').pop() || 'generated-image.png'

  // The Tools panel where there is one, a dialog everywhere else.
  const open = async () => {
    if (!openArtifact) {
      setExpanded(true)
      return
    }
    // The card only knows the picture's URL; Library knows where the file is.
    const saved = await mediaPlatform.listSavedPictures()
      .then(pictures => pictures.find(picture => picture.filename === name))
      .catch(() => undefined)
    openArtifact({ path: saved?.filePath || saved?.path || name, url: src, type: 'image' })
  }

  if (broken || !src) {
    return null
  }

  return (
    <div
      style={{
        position: 'relative',
        display: 'block',
        borderRadius: 'var(--radius-md, 10px)',
        overflow: 'hidden',
        aspectRatio: single ? undefined : '1 / 1',
        background: 'var(--surface-strong)',
        border: '1px solid var(--border)',
      }}
    >
      <button
        type="button"
        aria-label={`View full image ${name}`}
        title={openArtifact ? 'Open full image in Tools' : 'View full image'}
        onClick={open}
        style={{ display: 'block', width: '100%', height: '100%', padding: 0, border: 0, background: 'none', cursor: 'zoom-in' }}
      >
        <img
          src={src}
          alt="Generated"
          loading="lazy"
          onError={() => setBroken(true)}
          style={{
            width: '100%',
            height: single ? 'auto' : '100%',
            maxHeight: single ? '420px' : undefined,
            // A single image shows whole; grid tiles stay square.
            objectFit: single ? 'contain' : 'cover',
            display: 'block',
          }}
        />
      </button>
      {expanded && <ImageDialog src={src} name={name} onClose={() => setExpanded(false)} />}
    </div>
  )
}

export default function ImageGenCard({ data }: { data: ImageGenData }) {
  const images = (data?.images ?? []).filter((img) => img?.url)

  const cardBg = 'var(--bg-surface-soft)'
  const cardBorder = 'var(--border-subtle)'
  const cardText = 'var(--text-primary)'
  const labelColor = 'var(--text-muted)'
  const metaColor = 'var(--text-muted)'
  const promptColor = 'var(--text-secondary)'
  const emptyColor = 'var(--text-muted)'

  return (
    <div
      style={{
        background: cardBg,
        color: cardText,
        borderRadius: 'var(--radius-xl, 18px)',
        padding: '16px 20px',
        margin: '12px 0',
        boxShadow: 'var(--shadow-md)',
        border: `1px solid ${cardBorder}`,
        fontFamily: 'system-ui, -apple-system, sans-serif',
      }}
    >
      {/* Header */}
      <div style={{ display: 'flex', alignItems: 'center', gap: '8px', marginBottom: '12px' }}>
        <Sparkles size={16} strokeWidth={2} style={{ opacity: 0.9, color: labelColor }} />
        <span
          style={{
            fontSize: '11px',
            fontWeight: 700,
            letterSpacing: '0.8px',
            color: labelColor,
          }}
        >
          IMAGE GENERATED
        </span>
        {data?.model && (
          <span style={{ fontSize: '11px', color: metaColor }}>
            {data.model}{data.provider ? ` · ${data.provider}` : ''}
          </span>
        )}
      </div>

      {images.length === 0 ? (
        <div style={{ fontSize: '13px', color: emptyColor }}>
          No image returned.
        </div>
      ) : images.length === 1 ? (
        <GeneratedImageTile url={images[0].url} single />
      ) : (
        <div
          style={{
            display: 'grid',
            gridTemplateColumns: 'repeat(auto-fill, minmax(140px, 1fr))',
            gap: '8px',
          }}
        >
          {images.map((image, idx) => (
            <GeneratedImageTile key={`${image.url}-${idx}`} url={image.url} single={false} />
          ))}
        </div>
      )}

      {data?.prompt && (
        <div
          style={{
            marginTop: '10px',
            fontSize: '13px',
            lineHeight: 1.4,
            color: promptColor,
          }}
        >
          &ldquo;{data.prompt}&rdquo;
        </div>
      )}
    </div>
  )
}
