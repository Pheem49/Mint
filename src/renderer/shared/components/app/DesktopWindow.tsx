import { useEffect, useState } from 'react'

/** Window handling shared by the main title bar and the sign-in screen. The
 * desktop window has no system frame, so every screen has to draw its own. */
type ResizeDirection = 'East' | 'North' | 'NorthEast' | 'NorthWest' | 'South' | 'SouthEast' | 'SouthWest' | 'West'

const RESIZE_DIRECTIONS: ResizeDirection[] = ['NorthWest', 'North', 'NorthEast', 'West', 'East', 'SouthWest', 'South', 'SouthEast']

const minimizeWindow = () => {
  void import('@tauri-apps/api/window')
    .then(({ getCurrentWindow }) => getCurrentWindow().minimize())
    .catch((error) => console.error('Failed to minimize Mint window:', error))
}

const startResize = (direction: ResizeDirection) => {
  void import('@tauri-apps/api/window')
    .then(({ getCurrentWindow }) => getCurrentWindow().startResizeDragging(direction))
    .catch((error) => console.error('Failed to start Mint window resize:', error))
}

export function useDesktopWindow() {
  const [isMaximized, setIsMaximized] = useState(false)
  const [isFullscreen, setIsFullscreen] = useState(false)

  useEffect(() => {
    let mounted = true
    let unlistenResize: (() => void) | undefined
    void import('@tauri-apps/api/window')
      .then(async ({ getCurrentWindow }) => {
        const currentWindow = getCurrentWindow()
        const syncWindowState = async () => {
          const [maximized, fullscreen] = await Promise.all([currentWindow.isMaximized(), currentWindow.isFullscreen()])
          if (mounted) {
            setIsMaximized(maximized)
            setIsFullscreen(fullscreen)
          }
        }
        await syncWindowState()
        const unlisten = await currentWindow.onResized(() => {
          void syncWindowState()
        })
        if (mounted) {
          unlistenResize = unlisten
        } else {
          unlisten()
        }
      })
      .catch(() => {})
    return () => {
      mounted = false
      unlistenResize?.()
    }
  }, [])

  useEffect(() => {
    document.documentElement.dataset.windowMaximized = String(isMaximized || isFullscreen)
    return () => {
      delete document.documentElement.dataset.windowMaximized
    }
  }, [isMaximized, isFullscreen])

  const toggleMaximize = () => {
    void import('@tauri-apps/api/window')
      .then(async ({ getCurrentWindow }) => {
        const currentWindow = getCurrentWindow()
        await currentWindow.toggleMaximize()
        setIsMaximized(await currentWindow.isMaximized())
      })
      .catch((error) => console.error('Failed to toggle Mint window size:', error))
  }

  return { isMaximized, isFullscreen, setIsFullscreen, toggleMaximize }
}

export function WindowControls({ isMaximized, onToggleMaximize }: { isMaximized: boolean; onToggleMaximize: () => void }) {
  return (
    <div className="mint-titlebar-window-controls">
      <button type="button" className="mint-window-control" aria-label="Minimize window" title="Minimize" onClick={minimizeWindow}>
        <svg viewBox="0 0 12 12" aria-hidden="true"><path d="M2 6h8"/></svg>
      </button>
      <button type="button" className="mint-window-control" aria-label={isMaximized ? 'Restore window' : 'Maximize window'} title={isMaximized ? 'Restore' : 'Maximize'} onClick={onToggleMaximize}>
        <svg viewBox="0 0 12 12" aria-hidden="true">
          {isMaximized ? <><path d="M4 2.5h5.5V8"/><path d="M8 4H2.5v5.5H8z"/></> : <rect x="2.5" y="2.5" width="7" height="7" rx="0.7"/>}
        </svg>
      </button>
      <button type="button" className="mint-window-control is-close" aria-label="Close window" title="Close" onClick={() => window.api.closeWindow()}>
        <svg viewBox="0 0 12 12" aria-hidden="true"><path d="m3 3 6 6m0-6L3 9"/></svg>
      </button>
    </div>
  )
}

export function WindowResizeHandles() {
  return (
    <div className="mint-window-resize-handles" aria-hidden="true">
      {RESIZE_DIRECTIONS.map((direction) => (
        <span
          key={direction}
          className={`mint-window-resize-handle is-${direction.toLowerCase()}`}
          onMouseDown={(event) => {
            event.preventDefault()
            event.stopPropagation()
            startResize(direction)
          }}
        />
      ))}
    </div>
  )
}

/** Title bar for screens shown before the dashboard: no menus or tools. */
export function PlainTitlebar() {
  const { isMaximized, toggleMaximize } = useDesktopWindow()
  return (
    <>
      <header className="mint-titlebar is-plain" aria-label="Mint Agent window controls">
        <div className="mint-titlebar-drag-region" data-tauri-drag-region aria-hidden="true" onDoubleClick={toggleMaximize} />
        <WindowControls isMaximized={isMaximized} onToggleMaximize={toggleMaximize} />
      </header>
      <WindowResizeHandles />
    </>
  )
}
