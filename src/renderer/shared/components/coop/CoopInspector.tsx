import React, { useEffect, useState } from 'react'
import { Crown, MessageSquare, Pencil, Trash2, AtSign, CheckCircle2, Clock, XCircle, Loader2 } from 'lucide-react'
import type { CoopAgent, CoopDelegationTask, CoopRoom, CoopRoomDraft, CoopRoutingMode } from '../../coop/types'

interface CoopInspectorProps {
  room: CoopRoom | null
  agents: CoopAgent[]
  delegations: CoopDelegationTask[]
  onMentionAgent: (handle: string) => void
  onOpenDm: (agentId: string) => void
  onEditAgent: (agent: CoopAgent) => void
  onSaveRoom: (draft: CoopRoomDraft) => Promise<void>
  onDeleteRoom: (roomId: string) => Promise<void>
}

export default function CoopInspector({
  room,
  agents,
  delegations,
  onMentionAgent,
  onOpenDm,
  onEditAgent,
  onSaveRoom,
  onDeleteRoom,
}: CoopInspectorProps) {
  const [tab, setTab] = useState<'team' | 'settings'>('team')
  const [name, setName] = useState('')
  const [topic, setTopic] = useState('')
  const [workspacePath, setWorkspacePath] = useState('')
  const [routingMode, setRoutingMode] = useState<CoopRoutingMode>('lead')
  const [leadAgentId, setLeadAgentId] = useState<string>('')
  const [memberIds, setMemberIds] = useState<string[]>([])
  const [saving, setSaving] = useState(false)

  useEffect(() => {
    if (!room) return
    setName(room.name)
    setTopic(room.topic)
    setWorkspacePath(room.workspacePath || '')
    setRoutingMode(room.routingMode)
    setLeadAgentId(room.leadAgentId || '')
    setMemberIds(room.memberAgentIds)
  }, [room])

  useEffect(() => {
    setTab('team')
  }, [room?.id])

  if (!room) return null

  const members = room.memberAgentIds
    .map((id) => agents.find((a) => a.id === id))
    .filter(Boolean) as CoopAgent[]

  const toggleMember = (id: string) => {
    setMemberIds((prev) =>
      prev.includes(id) ? prev.filter((m) => m !== id) : [...prev, id],
    )
  }

  const handleSaveSettings = async (e: React.FormEvent) => {
    e.preventDefault()
    if (!name.trim() || memberIds.length === 0) return
    setSaving(true)
    try {
      await onSaveRoom({
        id: room.id,
        name: name.trim(),
        topic: topic.trim(),
        workspacePath: workspacePath.trim() || null,
        routingMode,
        leadAgentId: leadAgentId || memberIds[0],
        memberAgentIds: memberIds,
        folderName: room.folderName,
      })
      setTab('team')
    } finally {
      setSaving(false)
    }
  }

  return (
    <aside className="coop-inspector-pane" aria-label="Co-op room inspector">
      <div className="coop-inspector-tabs">
        <button
          type="button"
          className={`coop-inspector-tab ${tab === 'team' ? 'is-active' : ''}`}
          onClick={() => setTab('team')}
        >
          Team &amp; Tasks
        </button>
        {room.kind === 'channel' && (
          <button
            type="button"
            className={`coop-inspector-tab ${tab === 'settings' ? 'is-active' : ''}`}
            onClick={() => setTab('settings')}
          >
            Room Settings
          </button>
        )}
      </div>

      <div className="coop-inspector-body">
        {tab === 'team' || room.kind !== 'channel' ? (
          <>
            {delegations.length > 0 && (
              <div className="coop-inspector-section">
                <div className="coop-inspector-title">Delegated Tasks</div>
                <div className="coop-task-list">
                  {delegations.map((task) => (
                    <div key={task.id} className={`coop-task-card status-${task.status}`}>
                      <div className="coop-task-head">
                        <span className="coop-task-status-icon">
                          {task.status === 'completed' ? (
                            <CheckCircle2 size={13} />
                          ) : task.status === 'failed' || task.status === 'cancelled' ? (
                            <XCircle size={13} />
                          ) : task.status === 'running' ? (
                            <Loader2 size={13} className="coop-spin" />
                          ) : (
                            <Clock size={13} />
                          )}
                        </span>
                        <strong>{task.agentName}</strong>
                        <span className="coop-task-handle">@{task.agentHandle}</span>
                      </div>
                      <p className="coop-task-instruction">{task.instruction}</p>
                    </div>
                  ))}
                </div>
              </div>
            )}

            <div className="coop-inspector-section">
              <div className="coop-inspector-title">
                Members ({members.length})
              </div>
              <div className="coop-member-list">
                {members.map((agent) => {
                  const isLead = room.kind === 'channel' && room.leadAgentId === agent.id
                  return (
                    <div key={agent.id} className="coop-member-card">
                      <span
                        className="coop-avatar coop-avatar-sm"
                        style={{ background: agent.color }}
                      >
                        {agent.avatar || agent.name.slice(0, 1)}
                      </span>
                      <div className="coop-member-info">
                        <div className="coop-member-name-row">
                          <span className="coop-member-name">{agent.name}</span>
                          {isLead && (
                            <span className="coop-lead-badge" title="Room Team Lead">
                              <Crown size={10} /> Lead
                            </span>
                          )}
                        </div>
                        <div className="coop-member-sub">
                          @{agent.handle} · {agent.role}
                        </div>
                        <div className="coop-member-model">
                          {agent.provider || 'Default'} / {agent.model || 'Active model'}
                        </div>
                      </div>
                      <div className="coop-member-actions">
                        {room.kind === 'channel' && (
                          <button
                            type="button"
                            className="coop-mini-btn"
                            title={`Mention @${agent.handle}`}
                            onClick={() => onMentionAgent(`@${agent.handle}`)}
                          >
                            <AtSign size={12} />
                          </button>
                        )}
                        <button
                          type="button"
                          className="coop-mini-btn"
                          title={`DM ${agent.name}`}
                          onClick={() => onOpenDm(agent.id)}
                        >
                          <MessageSquare size={12} />
                        </button>
                        <button
                          type="button"
                          className="coop-mini-btn"
                          title={`Edit ${agent.name}`}
                          onClick={() => onEditAgent(agent)}
                        >
                          <Pencil size={12} />
                        </button>
                      </div>
                    </div>
                  )
                })}
              </div>
            </div>
          </>
        ) : (
          <form className="coop-settings-form" onSubmit={handleSaveSettings}>
            <label className="coop-field">
              <span>Channel Name</span>
              <input
                type="text"
                value={name}
                onChange={(e) => setName(e.target.value)}
                required
              />
            </label>

            <label className="coop-field">
              <span>Topic</span>
              <input
                type="text"
                value={topic}
                onChange={(e) => setTopic(e.target.value)}
                placeholder="What is this team working on?"
              />
            </label>

            <label className="coop-field">
              <span>Workspace Folder</span>
              <input
                type="text"
                value={workspacePath}
                onChange={(e) => setWorkspacePath(e.target.value)}
                placeholder="Default active workspace"
              />
            </label>

            <label className="coop-field">
              <span>Routing Mode</span>
              <select
                value={routingMode}
                onChange={(e) => setRoutingMode(e.target.value as CoopRoutingMode)}
              >
                <option value="lead">Lead-led (Lead splits work &amp; delegates)</option>
                <option value="broadcast">Broadcast (Auto-pick relevant teammates)</option>
              </select>
            </label>

            {routingMode === 'lead' && (
              <label className="coop-field">
                <span>Team Lead</span>
                <select
                  value={leadAgentId}
                  onChange={(e) => setLeadAgentId(e.target.value)}
                >
                  {agents
                    .filter((a) => memberIds.includes(a.id))
                    .map((a) => (
                      <option key={a.id} value={a.id}>
                        {a.name} (@{a.handle})
                      </option>
                    ))}
                </select>
              </label>
            )}

            <div className="coop-field">
              <span>Teammates in Channel</span>
              <div className="coop-checklist">
                {agents.map((a) => (
                  <label key={a.id} className="coop-check-row">
                    <input
                      type="checkbox"
                      checked={memberIds.includes(a.id)}
                      onChange={() => toggleMember(a.id)}
                    />
                    <span className="coop-dot" style={{ background: a.color }} />
                    <span>{a.name}</span>
                    <span className="coop-role-pill">{a.role}</span>
                  </label>
                ))}
              </div>
            </div>

            <div className="coop-form-actions">
              <button
                type="submit"
                className="coop-primary-btn"
                disabled={saving || !name.trim() || memberIds.length === 0}
              >
                {saving ? 'Saving…' : 'Save Room'}
              </button>
              <button
                type="button"
                className="coop-danger-btn"
                onClick={() => void onDeleteRoom(room.id)}
              >
                <Trash2 size={13} />
                <span>Delete</span>
              </button>
            </div>
          </form>
        )}
      </div>
    </aside>
  )
}
