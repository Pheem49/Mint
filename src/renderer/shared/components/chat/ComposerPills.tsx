import { useLayoutEffect, useRef, type ReactNode } from 'react'

/**
 * The model and mode buttons under the message box. Side panels narrow the
 * composer at any window size, so what is shown follows this row's own width.
 * Measured here because a CSS container would trap the menus opened inside it.
 */
export default function ComposerPills({ children }: { children: ReactNode }) {
  const ref = useRef<HTMLDivElement>(null)

  useLayoutEffect(() => {
    const row = ref.current
    if (!row || typeof ResizeObserver === 'undefined') return
    const fit = () => {
      const width = row.clientWidth
      row.dataset.fit = width < 230 ? 'icons' : width < 300 ? 'tight' : width < 470 ? 'compact' : 'full'
    }
    fit()
    const observer = new ResizeObserver(fit)
    observer.observe(row)
    return () => observer.disconnect()
  }, [])

  return <div className="chat-composer-pills" ref={ref}>{children}</div>
}
