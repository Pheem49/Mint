import React, { useEffect, useLayoutEffect, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import { MoreHorizontal } from 'lucide-react'

export interface CoopActionMenuItem {
  id: string
  label: string
  /** If provided, first click arms inline confirmation with this label; second click executes `onSelect`. */
  confirmLabel?: string
  icon?: React.ReactNode
  danger?: boolean
  disabled?: boolean
  onSelect: () => void | Promise<void>
}

interface CoopActionMenuProps {
  items: CoopActionMenuItem[]
  ariaLabel: string
  className?: string
  alwaysVisible?: boolean
}

export default function CoopActionMenu({
  items,
  ariaLabel,
  className = '',
  alwaysVisible = false,
}: CoopActionMenuProps) {
  const [open, setOpen] = useState(false)
  const [armedId, setArmedId] = useState<string | null>(null)
  const [menuStyle, setMenuStyle] = useState<React.CSSProperties | undefined>(undefined)
  const triggerRef = useRef<HTMLButtonElement>(null)
  const menuRef = useRef<HTMLDivElement>(null)

  useEffect(() => {
    if (!open) {
      setArmedId(null)
      return
    }
    const handlePointerDown = (e: MouseEvent) => {
      const target = e.target as Node
      if (
        menuRef.current &&
        !menuRef.current.contains(target) &&
        triggerRef.current &&
        !triggerRef.current.contains(target)
      ) {
        setOpen(false)
      }
    }
    const handleKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        e.stopPropagation()
        setOpen(false)
        triggerRef.current?.focus()
        return
      }
      if (!menuRef.current) return
      const menuItems = Array.from(
        menuRef.current.querySelectorAll<HTMLButtonElement>('[role="menuitem"]:not(:disabled)'),
      )
      if (menuItems.length === 0) return
      const currentIdx = menuItems.findIndex((el) => el === document.activeElement)
      if (e.key === 'ArrowDown') {
        e.preventDefault()
        menuItems[(currentIdx + 1 + menuItems.length) % menuItems.length]?.focus()
      } else if (e.key === 'ArrowUp') {
        e.preventDefault()
        menuItems[(currentIdx - 1 + menuItems.length) % menuItems.length]?.focus()
      } else if (e.key === 'Home') {
        e.preventDefault()
        menuItems[0]?.focus()
      } else if (e.key === 'End') {
        e.preventDefault()
        menuItems[menuItems.length - 1]?.focus()
      }
    }
    const raf = requestAnimationFrame(() => {
      menuRef.current
        ?.querySelector<HTMLButtonElement>('[role="menuitem"]:not(:disabled)')
        ?.focus()
    })
    window.addEventListener('mousedown', handlePointerDown)
    window.addEventListener('keydown', handleKeyDown)
    return () => {
      cancelAnimationFrame(raf)
      window.removeEventListener('mousedown', handlePointerDown)
      window.removeEventListener('keydown', handleKeyDown)
    }
  }, [open])

  useLayoutEffect(() => {
    if (!open) {
      setMenuStyle(undefined)
      return
    }
    const updatePosition = () => {
      const trigger = triggerRef.current
      if (!trigger) return
      const rect = trigger.getBoundingClientRect()
      const vw = window.innerWidth
      const vh = window.innerHeight
      const menuWidth = 188
      const estHeight = Math.max(44, items.length * 34 + 12)
      const margin = 10

      let left = rect.right - menuWidth
      if (left < margin) left = rect.left
      left = Math.max(margin, Math.min(left, vw - menuWidth - margin))

      let top = rect.bottom + 6
      if (top + estHeight > vh - margin) {
        const above = rect.top - estHeight - 6
        top = above >= margin ? above : Math.max(margin, vh - estHeight - margin)
      }

      setMenuStyle({
        position: 'fixed',
        top: `${Math.round(top)}px`,
        left: `${Math.round(left)}px`,
        minWidth: `${menuWidth}px`,
        zIndex: 1450,
      })
    }

    updatePosition()
    window.addEventListener('resize', updatePosition)
    window.addEventListener('scroll', updatePosition, true)
    return () => {
      window.removeEventListener('resize', updatePosition)
      window.removeEventListener('scroll', updatePosition, true)
    }
  }, [open, items.length])

  if (items.length === 0) return null

  return (
    <>
      <button
        ref={triggerRef}
        type="button"
        className={`coop-dots-btn ${alwaysVisible ? 'is-always-visible' : ''} ${open ? 'is-open' : ''} ${className}`}
        aria-label={ariaLabel}
        aria-haspopup="menu"
        aria-expanded={open}
        title={ariaLabel}
        onMouseDown={(e) => e.stopPropagation()}
        onClick={(e) => {
          e.stopPropagation()
          setOpen((v) => !v)
        }}
      >
        <MoreHorizontal size={14} />
      </button>

      {open &&
        typeof document !== 'undefined' &&
        createPortal(
          <div
            ref={menuRef}
            className="coop-action-menu"
            style={menuStyle}
            role="menu"
            aria-label={ariaLabel}
            onMouseDown={(e) => e.stopPropagation()}
            onClick={(e) => e.stopPropagation()}
          >
            {items.map((item) => {
              const isArmed = Boolean(item.confirmLabel) && armedId === item.id
              return (
                <button
                  key={item.id}
                  type="button"
                  role="menuitem"
                  disabled={item.disabled}
                  className={`coop-action-menu-item ${item.danger ? 'is-danger' : ''} ${isArmed ? 'is-armed' : ''}`}
                  onClick={() => {
                    if (item.disabled) return
                    if (item.confirmLabel && !isArmed) {
                      setArmedId(item.id)
                      return
                    }
                    setOpen(false)
                    void item.onSelect()
                  }}
                >
                  {item.icon && <span className="coop-action-menu-icon">{item.icon}</span>}
                  <span>{isArmed ? item.confirmLabel : item.label}</span>
                </button>
              )
            })}
          </div>,
          document.body,
        )}
    </>
  )
}
