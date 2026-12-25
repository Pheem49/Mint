import { useEffect, useRef } from 'react'
import { X } from 'lucide-react'
import '../../css/viewed-images.css'

/** Full-size image over the page. Mounted while open; Esc, the X or the backdrop closes it. */
export default function ImageDialog({ src, name, title, onClose }: {
  src: string
  name: string
  title?: string
  onClose: () => void
}) {
  const dialog = useRef<HTMLDialogElement>(null)

  useEffect(() => {
    dialog.current?.showModal()
  }, [])

  return (
    <dialog
      ref={dialog}
      className="viewed-image-dialog"
      aria-label={`Image preview: ${name}`}
      onClose={onClose}
      onClick={event => { if (event.target === event.currentTarget) dialog.current?.close() }}
    >
      <header>
        <span title={title}>{name}</span>
        <button type="button" aria-label="Close image preview" onClick={() => dialog.current?.close()}>
          <X size={18} />
        </button>
      </header>
      <img src={src} alt={name} />
    </dialog>
  )
}
