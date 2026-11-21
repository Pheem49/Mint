import { useEffect, useRef, useState } from 'react'
import WorkspaceFileInfo from './WorkspaceFileInfo'
import '../../css/workspace-media-preview.css'

export default function WorkspaceMediaPreview({ kind, url, fallbackUrl, path, root, mimeType }: { kind: 'audio' | 'video'; url: string; fallbackUrl?: string; path: string; root?: string; mimeType?: string }) {
  const player = useRef<HTMLMediaElement>(null)
  const [useFallback, setUseFallback] = useState(false)
  const [failed, setFailed] = useState(false)
  const activeUrl = useFallback && fallbackUrl ? fallbackUrl : url
  const handleError = () => {
    if (!useFallback && fallbackUrl && fallbackUrl !== url) {
      setUseFallback(true)
      return
    }
    setFailed(true)
  }
  useEffect(() => {
    const media = player.current
    return () => { if (media) { media.pause(); media.removeAttribute('src'); media.querySelector('source')?.removeAttribute('src'); media.load() } }
  }, [activeUrl])
  return <section className={`workspace-media-preview is-${kind}`} aria-label={`${kind === 'audio' ? 'Audio' : 'Video'} preview`}>
    {failed ? <><p role="alert" className="workspace-media-error">This file could not be played in Mint. Open it with an external app instead.</p><WorkspaceFileInfo path={path} root={root} /></> : kind === 'audio'
      ? <audio key={activeUrl} ref={player as React.RefObject<HTMLAudioElement>} controls preload="metadata" aria-label={path} onError={handleError}><source src={activeUrl} type={mimeType} onError={handleError} /></audio>
      : <video key={activeUrl} ref={player as React.RefObject<HTMLVideoElement>} controls preload="metadata" playsInline aria-label={path} onError={handleError}><source src={activeUrl} type={mimeType} onError={handleError} /></video>}
  </section>
}
