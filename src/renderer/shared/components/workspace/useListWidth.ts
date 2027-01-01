import { useRef, useState, type HTMLAttributes, type RefObject } from 'react'

const WIDTH_KEY = 'mint:files-list-width'
const DEFAULT_WIDTH = 240
const MIN_WIDTH = 170
const VIEWER_MIN = 280

export const readChoice = (key: string) => { try { return window.localStorage.getItem(key) } catch { return null } }
export const saveChoice = (key: string, value: string) => { try { window.localStorage.setItem(key, value) } catch { /* Storage may be disabled. */ } }

/** The width of the file list on the right of a tool. Files and Review share it, so it stays put between them. */
export function useListWidth(root: RefObject<HTMLElement | null>) {
  const [width, setWidth] = useState(() => Math.max(MIN_WIDTH, Number(readChoice(WIDTH_KEY)) || DEFAULT_WIDTH))
  const drag = useRef<{ x: number; width: number } | null>(null)

  const clamp = (next: number) => {
    const available = root.current?.clientWidth || 720
    return Math.round(Math.max(MIN_WIDTH, Math.min(available - VIEWER_MIN, next)))
  }
  const resize = (next: number) => { const value = clamp(next); setWidth(value); return value }
  const finish = () => { if (drag.current) { drag.current = null; saveChoice(WIDTH_KEY, String(width)) } }

  const resizer: HTMLAttributes<HTMLDivElement> = {
    className: 'files-surface-resizer',
    role: 'separator',
    'aria-orientation': 'vertical',
    'aria-label': 'Resize file list',
    'aria-valuenow': width,
    'aria-valuemin': MIN_WIDTH,
    tabIndex: 0,
    title: 'Drag to resize. Double-click to reset.',
    onPointerDown: event => {
      if (event.button !== 0) return
      event.preventDefault()
      event.currentTarget.setPointerCapture(event.pointerId)
      drag.current = { x: event.clientX, width: clamp(width) }
    },
    onPointerMove: event => { if (drag.current) resize(drag.current.width + drag.current.x - event.clientX) },
    onPointerUp: finish,
    onLostPointerCapture: finish,
    onDoubleClick: () => saveChoice(WIDTH_KEY, String(resize(DEFAULT_WIDTH))),
    onKeyDown: event => {
      const step = event.key === 'ArrowLeft' ? 24 : event.key === 'ArrowRight' ? -24 : 0
      if (!step) return
      event.preventDefault()
      saveChoice(WIDTH_KEY, String(resize(width + step)))
    },
  }
  return { width, resizer }
}
