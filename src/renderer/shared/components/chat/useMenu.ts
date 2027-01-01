import { useEffect, useRef, useState } from 'react'

/** Open state of a small menu that closes on Escape or a press outside it. */
export function useMenu<T extends HTMLElement>() {
  const [isOpen, setIsOpen] = useState(false)
  const rootRef = useRef<T>(null)

  useEffect(() => {
    if (!isOpen) return
    const onMouseDown = (event: MouseEvent) => {
      if (!rootRef.current?.contains(event.target as Node)) setIsOpen(false)
    }
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === 'Escape') setIsOpen(false)
    }
    window.addEventListener('mousedown', onMouseDown)
    window.addEventListener('keydown', onKeyDown)
    return () => {
      window.removeEventListener('mousedown', onMouseDown)
      window.removeEventListener('keydown', onKeyDown)
    }
  }, [isOpen])

  return { isOpen, setIsOpen, rootRef }
}
