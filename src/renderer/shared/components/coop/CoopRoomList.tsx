import React, { useMemo, useState } from 'react'
import { Plus, Search, Hash, MessageSquare, Download, Sparkles, Users } from 'lucide-react'
import type { CoopAgent, CoopRoom } from '../../coop/types'

interface CoopRoomListProps {
  rooms: CoopRoom[]
  agents: CoopAgent[]
  activeRoomId: string | null
  runningByRoom: Record<string, boolean>
  onSelectRoom: (roomId: string) => void
  onOpenDm: (agentId: string) => void
  onCreateRoom: () => void
  onCreateAgent: () => void
  onImportSubagent: () => void
}

function formatShortTime(iso?: string | null): string {
  if (!iso) return ''
  const d = new Date(iso)
  if (Number.isNaN(d.getTime())) return ''
  return d.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit', hour12: false })
}

export function CoopRoomAvatar({ room, agents }: { room: CoopRoom; agents: CoopAgent[] }) {
  const members = useMemo(
    () => room.memberAgentIds.map((id) => agents.find((a) => a.id === id)).filter(Boolean) as CoopAgent[],
    [room.memberAgentIds, agents],
  )

  if (room.kind === 'dm') {
    const target = members[0]
    return (
      <span
        className="coop-avatar coop-avatar-single"
        style={{ background: target?.color || '#10b981' }}
        aria-hidden="true"
      >
        {target?.avatar || target?.name?.slice(0, 1) || '✦'}
      </span>
    )
  }

  const tiles = members.slice(0, 4)
  if (tiles.length <= 1) {
    return (
      <span
        className="coop-avatar coop-avatar-single"
        style={{ background: tiles[0]?.color || 'var(--accent-default)' }}
        aria-hidden="true"
      >
        <Hash size={15} />
      </span>
    )
  }

  return (
    <span className="coop-avatar coop-avatar-grid" aria-hidden="true">
      {tiles.map((a) => (
        <span key={a.id} className="coop-avatar-tile" style={{ background: a.color }}>
          {a.avatar || a.name.slice(0, 1)}
        </span>
      ))}
    </span>
  )
}

export default function CoopRoomList({
  rooms,
  agents,
  activeRoomId,
  runningByRoom,
  onSelectRoom,
  onOpenDm,
  onCreateRoom,
  onCreateAgent,
  onImportSubagent,
}: CoopRoomListProps) {
  const [search, setSearch] = useState('')
  const [menuOpen, setMenuOpen] = useState(false)

  const q = search.trim().toLowerCase()
  const channels = useMemo(
    () =>
      rooms.filter(
        (r) =>
          r.kind === 'channel' &&
          (!q || r.name.toLowerCase().includes(q) || r.topic.toLowerCase().includes(q)),
      ),
    [rooms, q],
  )

  const filteredAgents = useMemo(
    () =>
      agents.filter(
        (a) =>
          !q ||
          a.name.toLowerCase().includes(q) ||
          a.handle.toLowerCase().includes(q) ||
          a.role.toLowerCase().includes(q),
      ),
    [agents, q],
  )

  const dmByAgentId = useMemo(() => {
    const map = new Map<string, CoopRoom>()
    for (const r of rooms) {
      if (r.kind === 'dm' && r.memberAgentIds[0]) {
        map.set(r.memberAgentIds[0], r)
      }
    }
    return map
  }, [rooms])

  return (
    <aside className="coop-list-pane" aria-label="Co-op channels and agents">
      <div className="coop-list-header">
        <div className="coop-search-box">
          <Search size={13} className="coop-search-icon" />
          <input
            type="text"
            className="coop-search-input"
            placeholder="Search rooms or agents..."
            aria-label="Search Co-op rooms or agents"
            value={search}
            onChange={(e) => setSearch(e.target.value)}
          />
        </div>

        <div className="coop-create-wrap">
          <button
            type="button"
            className="coop-icon-btn coop-create-btn"
            onClick={() => setMenuOpen((v) => !v)}
            title="New channel or agent"
            aria-label="New channel or agent"
          >
            <Plus size={15} />
          </button>
          {menuOpen && (
            <div className="coop-create-menu" role="menu">
              <button
                type="button"
                role="menuitem"
                onClick={() => {
                  setMenuOpen(false)
                  onCreateRoom()
                }}
              >
                <Users size={13} />
                <span>New Team Channel</span>
              </button>
              <button
                type="button"
                role="menuitem"
                onClick={() => {
                  setMenuOpen(false)
                  onCreateAgent()
                }}
              >
                <Sparkles size={13} />
                <span>New AI Agent</span>
              </button>
              <button
                type="button"
                role="menuitem"
                onClick={() => {
                  setMenuOpen(false)
                  onImportSubagent()
                }}
              >
                <Download size={13} />
                <span>Import Subagent</span>
              </button>
            </div>
          )}
        </div>
      </div>

      <div className="coop-list-scroll">
        <div className="coop-section-label">
          <span>Channels</span>
          <span className="coop-section-count">{channels.length}</span>
        </div>

        {channels.length === 0 ? (
          <div className="coop-empty-hint">No channels yet</div>
        ) : (
          channels.map((room) => {
            const isActive = room.id === activeRoomId
            const isRunning = Boolean(runningByRoom[room.id])
            return (
              <button
                key={room.id}
                type="button"
                className={`coop-list-item ${isActive ? 'is-active' : ''}`}
                onClick={() => onSelectRoom(room.id)}
              >
                <CoopRoomAvatar room={room} agents={agents} />
                <div className="coop-item-body">
                  <div className="coop-item-top">
                    <span className="coop-item-name">
                      <span className="coop-hash">#</span>
                      {room.name}
                    </span>
                    <span className="coop-role-pill">
                      {room.routingMode === 'lead' ? 'Lead' : 'Broadcast'}
                    </span>
                    <span className="coop-item-time">
                      {isRunning ? '●' : formatShortTime(room.lastMessageAt)}
                    </span>
                  </div>
                  <div className="coop-item-preview">
                    {room.lastMessagePreview || room.topic || `${room.memberAgentIds.length} teammates`}
                  </div>
                </div>
              </button>
            )
          })
        )}

        <div className="coop-section-label" style={{ marginTop: 14 }}>
          <span>Direct Messages</span>
          <span className="coop-section-count">{filteredAgents.length}</span>
        </div>

        {filteredAgents.map((agent) => {
          const dm = dmByAgentId.get(agent.id)
          const isActive = dm ? dm.id === activeRoomId : false
          const isRunning = dm ? Boolean(runningByRoom[dm.id]) : false
          return (
            <button
              key={agent.id}
              type="button"
              className={`coop-list-item ${isActive ? 'is-active' : ''}`}
              onClick={() => (dm ? onSelectRoom(dm.id) : onOpenDm(agent.id))}
            >
              <span
                className="coop-avatar coop-avatar-single"
                style={{ background: agent.color }}
                aria-hidden="true"
              >
                {agent.avatar || agent.name.slice(0, 1)}
              </span>
              <div className="coop-item-body">
                <div className="coop-item-top">
                  <span className="coop-item-name">{agent.name}</span>
                  <span className="coop-role-pill">{agent.role}</span>
                  <span className="coop-item-time">
                    {isRunning ? '●' : formatShortTime(dm?.lastMessageAt)}
                  </span>
                </div>
                <div className="coop-item-preview">
                  {dm?.lastMessagePreview || `@${agent.handle} · ${agent.model || 'Default model'}`}
                </div>
              </div>
              {!dm && <MessageSquare size={12} className="coop-dm-hint-icon" />}
            </button>
          )
        })}
      </div>
    </aside>
  )
}
