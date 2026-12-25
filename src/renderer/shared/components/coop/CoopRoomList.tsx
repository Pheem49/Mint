import React, { useMemo, useState } from 'react'
import { Plus, Search, Hash, MessageSquare, Download, Sparkles, Users, Pencil, Trash2, SlidersHorizontal } from 'lucide-react'
import type { CoopAgent, CoopRoom } from '../../coop/types'
import { resolveAgentModelDisplay } from '../../utils/providers'
import ProviderBrandIcon from '../ui/ProviderBrandIcon'
import CoopActionMenu from './CoopActionMenu'

interface CoopRoomListProps {
  rooms: CoopRoom[]
  agents: CoopAgent[]
  activeRoomId: string | null
  runningByRoom: Record<string, boolean>
  settingsConfig: any
  activeProvider?: string
  onSelectRoom: (roomId: string) => void
  onOpenDm: (agentId: string) => void
  onEditAgent: (agent: CoopAgent) => void
  onDeleteAgent: (agentId: string) => void
  onOpenRoomSettings: (roomId: string) => void
  onDeleteRoom: (roomId: string) => void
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

export function CoopAgentAvatar({
  provider,
  model,
  settingsConfig,
  activeProvider,
  size = 'md',
  className = '',
}: {
  provider?: string | null
  model?: string | null
  settingsConfig?: any
  activeProvider?: string
  size?: 'sm' | 'md' | 'lg'
  className?: string
}) {
  const resolved = resolveAgentModelDisplay({ provider, model }, settingsConfig, activeProvider)
  const iconSize = size === 'sm' ? 15 : size === 'lg' ? 22 : 18
  return (
    <span
      className={`coop-avatar coop-avatar-brand coop-avatar-${size} ${className}`}
      style={{ '--coop-brand-accent': resolved.identity.color } as React.CSSProperties}
      aria-hidden="true"
    >
      <ProviderBrandIcon
        provider={resolved.provider}
        model={resolved.model}
        customProviders={settingsConfig?.customProviders}
        size={iconSize}
      />
    </span>
  )
}

export function CoopRoomAvatar({
  room,
  agents,
  settingsConfig,
  activeProvider,
}: {
  room: CoopRoom
  agents: CoopAgent[]
  settingsConfig?: any
  activeProvider?: string
}) {
  const members = useMemo(
    () => room.memberAgentIds.map((id) => agents.find((a) => a.id === id)).filter(Boolean) as CoopAgent[],
    [room.memberAgentIds, agents],
  )

  if (room.kind === 'dm') {
    const target = members[0]
    return (
      <CoopAgentAvatar
        provider={target?.provider}
        model={target?.model}
        settingsConfig={settingsConfig}
        activeProvider={activeProvider}
      />
    )
  }

  const tiles = members.slice(0, 4)
  if (tiles.length === 0) {
    return (
      <span className="coop-avatar coop-avatar-brand coop-avatar-md" aria-hidden="true">
        <Hash size={15} />
      </span>
    )
  }
  if (tiles.length === 1) {
    return (
      <CoopAgentAvatar
        provider={tiles[0].provider}
        model={tiles[0].model}
        settingsConfig={settingsConfig}
        activeProvider={activeProvider}
      />
    )
  }

  return (
    <span className="coop-avatar coop-avatar-grid" aria-hidden="true">
      {tiles.map((a) => {
        const resolved = resolveAgentModelDisplay(a, settingsConfig, activeProvider)
        return (
          <span key={a.id} className="coop-avatar-tile coop-avatar-tile-brand">
            <ProviderBrandIcon
              provider={resolved.provider}
              model={resolved.model}
              customProviders={settingsConfig?.customProviders}
              size={11}
            />
          </span>
        )
      })}
    </span>
  )
}

export default function CoopRoomList({
  rooms,
  agents,
  activeRoomId,
  runningByRoom,
  settingsConfig,
  activeProvider,
  onSelectRoom,
  onOpenDm,
  onEditAgent,
  onDeleteAgent,
  onOpenRoomSettings,
  onDeleteRoom,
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
              <div key={room.id} className={`coop-list-row ${isActive ? 'is-active' : ''}`}>
                <button
                  type="button"
                  className="coop-list-item"
                  onClick={() => onSelectRoom(room.id)}
                >
                  <CoopRoomAvatar
                    room={room}
                    agents={agents}
                    settingsConfig={settingsConfig}
                    activeProvider={activeProvider}
                  />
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
                <CoopActionMenu
                  ariaLabel={`Actions for #${room.name}`}
                  className="coop-row-dots"
                  items={[
                    {
                      id: 'settings',
                      label: 'Room Settings',
                      icon: <SlidersHorizontal size={13} />,
                      onSelect: () => onOpenRoomSettings(room.id),
                    },
                    {
                      id: 'delete',
                      label: 'Delete Channel',
                      confirmLabel: `Confirm delete #${room.name}`,
                      icon: <Trash2 size={13} />,
                      danger: true,
                      onSelect: () => onDeleteRoom(room.id),
                    },
                  ]}
                />
              </div>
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
          const resolved = resolveAgentModelDisplay(agent, settingsConfig, activeProvider)
          const modelTooltip = `${resolved.providerWithAuth} · ${resolved.model || resolved.displayModel}${resolved.thinkingEnabled ? ` · ${resolved.effortLabel}` : ''}`
          return (
            <div key={agent.id} className={`coop-list-row ${isActive ? 'is-active' : ''}`}>
              <button
                type="button"
                className="coop-list-item"
                onClick={() => (dm ? onSelectRoom(dm.id) : onOpenDm(agent.id))}
                title={`${agent.name} (@${agent.handle}) — ${modelTooltip}`}
              >
                <CoopAgentAvatar
                  provider={agent.provider}
                  model={agent.model}
                  settingsConfig={settingsConfig}
                  activeProvider={activeProvider}
                />
                <div className="coop-item-body">
                  <div className="coop-item-top">
                    <span className="coop-item-name">{agent.name}</span>
                    <span className="coop-role-pill">{agent.role}</span>
                    <span className="coop-item-time">
                      {isRunning ? '●' : formatShortTime(dm?.lastMessageAt)}
                    </span>
                  </div>
                  <div className="coop-item-preview">
                    {dm?.lastMessagePreview ? (
                      dm.lastMessagePreview
                    ) : (
                      <span className="coop-item-model-preview">
                        <span className="coop-item-handle">@{agent.handle}</span>
                        <span className="coop-item-sep">·</span>
                        <ProviderBrandIcon
                          provider={resolved.provider}
                          model={resolved.model}
                          customProviders={settingsConfig?.customProviders}
                          size={12}
                          className="coop-inline-brand-icon"
                        />
                        <span className="coop-item-model-name">{resolved.displayModel}</span>
                        {resolved.thinkingEnabled && (
                          <span className="coop-effort-chip">{resolved.effortLabel}</span>
                        )}
                      </span>
                    )}
                  </div>
                </div>
              </button>
              <CoopActionMenu
                ariaLabel={`Actions for ${agent.name}`}
                className="coop-row-dots"
                items={[
                  {
                    id: 'edit',
                    label: 'Edit Agent',
                    icon: <Pencil size={13} />,
                    onSelect: () => onEditAgent(agent),
                  },
                  {
                    id: 'dm',
                    label: 'Direct Message',
                    icon: <MessageSquare size={13} />,
                    onSelect: () => (dm ? onSelectRoom(dm.id) : onOpenDm(agent.id)),
                  },
                  {
                    id: 'delete',
                    label: 'Delete Agent',
                    confirmLabel: `Confirm delete @${agent.handle}`,
                    icon: <Trash2 size={13} />,
                    danger: true,
                    onSelect: () => onDeleteAgent(agent.id),
                  },
                ]}
              />
            </div>
          )
        })}
      </div>
    </aside>
  )
}
