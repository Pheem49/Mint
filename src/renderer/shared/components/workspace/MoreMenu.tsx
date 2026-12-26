import { useEffect, useRef, useState, type ReactNode } from 'react'
import { createPortal } from 'react-dom'
import { Ellipsis } from 'lucide-react'

export interface MoreMenuItem {
  label: string
  title?: string
  icon?: ReactNode
  disabled?: boolean
  /** Set on choices, where one of a group is on. */
  checked?: boolean
  onSelect: () => void
}

/** The "…" button at the end of a tool header, for what is not needed all the time. */
export default function MoreMenu({ label, items }: { label: string; items: MoreMenuItem[] }) {
  const [position, setPosition] = useState<{ top: number; right: number } | null>(null)
  const button = useRef<HTMLButtonElement>(null)
  const menu = useRef<HTMLDivElement>(null)
  const open = position !== null

  useEffect(() => {
    if (!open) return
    menu.current?.querySelector<HTMLButtonElement>('button:not(:disabled)')?.focus()
    const close = () => setPosition(null)
    const outside = (event: PointerEvent) => {
      if (!menu.current?.contains(event.target as Node) && !button.current?.contains(event.target as Node)) close()
    }
    document.addEventListener('pointerdown', outside)
    window.addEventListener('resize', close)
    window.addEventListener('blur', close)
    return () => {
      document.removeEventListener('pointerdown', outside)
      window.removeEventListener('resize', close)
      window.removeEventListener('blur', close)
    }
  }, [open])

  const toggle = () => {
    const bounds = button.current!.getBoundingClientRect()
    setPosition(open ? null : { top: bounds.bottom + 4, right: Math.max(8, window.innerWidth - bounds.right) })
  }
  const handleKeys = (event: React.KeyboardEvent) => {
    if (event.key === 'Escape' || event.key === 'Tab') {
      event.preventDefault()
      event.stopPropagation()
      setPosition(null)
      button.current?.focus()
      return
    }
    const step = event.key === 'ArrowDown' ? 1 : event.key === 'ArrowUp' ? -1 : 0
    if (!step) return
    event.preventDefault()
    const choices = [...menu.current!.querySelectorAll<HTMLButtonElement>('button:not(:disabled)')]
    choices[(choices.indexOf(document.activeElement as HTMLButtonElement) + step + choices.length) % choices.length]?.focus()
  }

  return <>
    <button ref={button} type="button" className="tool-header-btn" aria-label={label} title={label} aria-haspopup="menu" aria-expanded={open} onClick={toggle}>
      <Ellipsis size={16} aria-hidden="true" />
    </button>
    {position && createPortal(
      <div ref={menu} className="more-menu" role="menu" aria-label={label} style={position} onKeyDown={handleKeys}>
        {items.map(item => (
          <button key={item.label} type="button" role={item.checked === undefined ? 'menuitem' : 'menuitemradio'} aria-checked={item.checked}
            title={item.title} disabled={item.disabled} onClick={() => { setPosition(null); item.onSelect() }}>
            <span className="more-menu-icon" aria-hidden="true">{item.icon}</span>
            <span>{item.label}</span>
          </button>
        ))}
      </div>, document.body)}
  </>
}
