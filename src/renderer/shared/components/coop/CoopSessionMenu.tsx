import React, { useEffect, useRef, useState } from 'react'
import { Check, ChevronDown, MessageSquare, Pencil, Plus, Trash2 } from 'lucide-react'
import type { CoopSession } from '../../coop/types'

interface CoopSessionMenuProps {
  sessions: CoopSession[]
  activeSessionId: string | null
  disabled?: boolean
  onSelectSession: (sessionId: string) => void
  onCreateSession: () => void
  onRenameSession: (sessionId: string, title: string) => void
  onDeleteSession: (sessionId: string) => void
}

export default function CoopSessionMenu({
  sessions,
  activeSessionId,
  disabled = false,
  onSelectSession,
  onCreateSession,
  onRenameSession,
  onDeleteSession,
}: CoopSessionMenuProps) {
  const [open, setOpen] = useState(false)
  const [editingId, setEditingId] = useState<string | null>(null)
  const [editValue, setEditValue] = useState('')
  const [confirmDeleteId, setConfirmDeleteId] = useState<string | null>(null)
  const rootRef = useRef<HTMLDivElement | null>(null)
  const inputRef = useRef<HTMLInputElement | null>(null)

  const activeSession =
    sessions.find((s) => s.id === activeSessionId) ?? sessions[0] ?? null

  useEffect(() => {
    if (!open) {
      setEditingId(null)
      setConfirmDeleteId(null)
      return
    }
    const onPointerDown = (e: MouseEvent) => {
      if (rootRef.current && !rootRef.current.contains(e.target as Node)) {
        setOpen(false)
      }
    }
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        if (editingId) {
          setEditingId(null)
        } else {
          setOpen(false)
        }
      }
    }
    window.addEventListener('mousedown', onPointerDown)
    window.addEventListener('keydown', onKeyDown)
    return () => {
      window.removeEventListener('mousedown', onPointerDown)
      window.removeEventListener('keydown', onKeyDown)
    }
  }, [open, editingId])

  useEffect(() => {
    if (editingId) {
      inputRef.current?.focus()
      inputRef.current?.select()
    }
  }, [editingId])

  const commitRename = (sessionId: string) => {
    const trimmed = editValue.trim()
    setEditingId(null)
    if (trimmed) {
      onRenameSession(sessionId, trimmed)
    }
  }

  return (
    <div className="coop-session-controls" ref={rootRef}>
      <button
        type="button"
        className={`coop-session-trigger ${open ? 'is-open' : ''}`}
        onClick={() => setOpen((v) => !v)}
        disabled={disabled}
        title="Switch or manage sessions in this room"
        aria-haspopup="listbox"
        aria-expanded={open}
      >
        <MessageSquare size={12} />
        <span className="coop-session-trigger-title">
          {activeSession?.title || 'New session'}
        </span>
        {sessions.length > 1 && (
          <span className="coop-session-count-badge">{sessions.length}</span>
        )}
        <ChevronDown size={12} className="coop-session-chevron" />
      </button>

      <button
        type="button"
        className="coop-session-new-btn"
        onClick={() => {
          setOpen(false)
          onCreateSession()
        }}
        disabled={disabled}
        title="Start a fresh session in this room (clean context)"
        aria-label="New session"
      >
        <Plus size={13} />
        <span>New</span>
      </button>

      {open && (
        <div className="coop-session-popover" role="listbox" aria-label="Room sessions">
          <div className="coop-session-popover-head">
            <span>Room Sessions</span>
            <button
              type="button"
              className="coop-session-popover-new"
              disabled={disabled}
              onClick={() => {
                setOpen(false)
                onCreateSession()
              }}
            >
              <Plus size={12} />
              <span>New Session</span>
            </button>
          </div>

          <div className="coop-session-list">
            {sessions.map((session) => {
              const isActive = session.id === activeSession?.id
              const isEditing = editingId === session.id
              const isConfirmingDelete = confirmDeleteId === session.id

              return (
                <div
                  key={session.id}
                  className={`coop-session-item ${isActive ? 'is-active' : ''}`}
                >
                  {isEditing ? (
                    <form
                      className="coop-session-rename-form"
                      onSubmit={(e) => {
                        e.preventDefault()
                        commitRename(session.id)
                      }}
                    >
                      <input
                        ref={inputRef}
                        type="text"
                        className="coop-session-rename-input"
                        value={editValue}
                        onChange={(e) => setEditValue(e.target.value)}
                        onBlur={() => commitRename(session.id)}
                        maxLength={80}
                      />
                    </form>
                  ) : (
                    <>
                      <button
                        type="button"
                        className="coop-session-item-main"
                        onClick={() => {
                          setOpen(false)
                          if (!isActive) onSelectSession(session.id)
                        }}
                      >
                        <span className="coop-session-item-check">
                          {isActive ? <Check size={12} /> : null}
                        </span>
                        <span className="coop-session-item-copy">
                          <span className="coop-session-item-title">{session.title}</span>
                          <span className="coop-session-item-meta">
                            {session.messageCount === 0
                              ? 'Fresh context'
                              : `${session.messageCount} ${session.messageCount === 1 ? 'msg' : 'msgs'}${session.lastMessagePreview ? ` · ${session.lastMessagePreview}` : ''}`}
                          </span>
                        </span>
                      </button>

                      <div className="coop-session-item-actions">
                        <button
                          type="button"
                          className="coop-session-item-icon-btn"
                          title="Rename session"
                          aria-label={`Rename ${session.title}`}
                          onClick={(e) => {
                            e.stopPropagation()
                            setConfirmDeleteId(null)
                            setEditingId(session.id)
                            setEditValue(session.title)
                          }}
                        >
                          <Pencil size={12} />
                        </button>
                        <button
                          type="button"
                          className={`coop-session-item-icon-btn is-danger ${isConfirmingDelete ? 'is-confirming' : ''}`}
                          title={isConfirmingDelete ? 'Click again to delete' : 'Delete session'}
                          aria-label={`Delete ${session.title}`}
                          onClick={(e) => {
                            e.stopPropagation()
                            if (isConfirmingDelete) {
                              setConfirmDeleteId(null)
                              onDeleteSession(session.id)
                              if (sessions.length <= 1) setOpen(false)
                            } else {
                              setConfirmDeleteId(session.id)
                            }
                          }}
                        >
                          {isConfirmingDelete ? (
                            <span className="coop-session-confirm-txt">Delete?</span>
                          ) : (
                            <Trash2 size={12} />
                          )}
                        </button>
                      </div>
                    </>
                  )}
                </div>
              )
            })}
          </div>
        </div>
      )}
    </div>
  )
}
