import React, { useEffect, useRef, useState } from 'react'
import { Crown, MessageSquare, Pencil, Trash2, AtSign, UserMinus, CheckCircle2, Clock, XCircle, Loader2, FolderOpen } from 'lucide-react'
import type { CoopAgent, CoopAgentDraft, CoopDelegationTask, CoopRoom, CoopRoomDraft, CoopRoutingMode } from '../../coop/types'
import { providerIdentity, resolveAgentModelDisplay } from '../../utils/providers'
import ModelSelectorPopover from '../chat/ModelSelectorPopover'
import ProviderBrandIcon from '../ui/ProviderBrandIcon'
import CoopActionMenu, { type CoopActionMenuItem } from './CoopActionMenu'
import { CoopAgentAvatar } from './CoopRoomList'

export interface CoopTeamTasksPaneProps {
  room: CoopRoom
  agents: CoopAgent[]
  delegations: CoopDelegationTask[]
  settingsConfig: any
  activeProvider?: string
  availableProviders: string[]
  onUpdateSettings?: (config: any) => void
  onMentionAgent: (handle: string) => void
  onOpenDm: (agentId: string) => void
  onEditAgent: (agent: CoopAgent) => void
  onDeleteAgent: (agentId: string) => Promise<void>
  onSaveAgent: (draft: CoopAgentDraft) => Promise<void>
  onSaveRoom: (draft: CoopRoomDraft) => Promise<void>
}

export function CoopTeamTasksPane({
  room,
  agents,
  delegations,
  settingsConfig,
  activeProvider,
  availableProviders,
  onUpdateSettings,
  onMentionAgent,
  onOpenDm,
  onEditAgent,
  onDeleteAgent,
  onSaveAgent,
  onSaveRoom,
}: CoopTeamTasksPaneProps) {
  const members = room.memberAgentIds
    .map((id) => agents.find((a) => a.id === id))
    .filter(Boolean) as CoopAgent[]

  return (
    <div className="coop-inspector-body">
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
        <div className="coop-inspector-title">Members ({members.length})</div>
        <div className="coop-member-list">
          {members.map((agent) => {
            const isLead = room.kind === 'channel' && room.leadAgentId === agent.id
            const resolved = resolveAgentModelDisplay(agent, settingsConfig, activeProvider)
            return (
              <div key={agent.id} className="coop-member-card">
                <div className="coop-member-header">
                  <CoopAgentAvatar
                    provider={agent.provider}
                    model={agent.model}
                    settingsConfig={settingsConfig}
                    activeProvider={activeProvider}
                    size="sm"
                  />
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
                    <CoopActionMenu
                      ariaLabel={`Actions for ${agent.name}`}
                      alwaysVisible
                      items={[
                        {
                          id: 'edit',
                          label: 'Edit Agent',
                          icon: <Pencil size={13} />,
                          onSelect: () => onEditAgent(agent),
                        },
                        ...(room.kind === 'channel'
                          ? [
                              {
                                id: 'dm',
                                label: 'Direct Message',
                                icon: <MessageSquare size={13} />,
                                onSelect: () => onOpenDm(agent.id),
                              } as CoopActionMenuItem,
                            ]
                          : []),
                        ...(room.kind === 'channel' && room.memberAgentIds.length > 1
                          ? [
                              {
                                id: 'remove-member',
                                label: `Remove from #${room.name}`,
                                icon: <UserMinus size={13} />,
                                onSelect: async () => {
                                  const nextMembers = room.memberAgentIds.filter((id) => id !== agent.id)
                                  if (nextMembers.length === 0) return
                                  await onSaveRoom({
                                    id: room.id,
                                    name: room.name,
                                    topic: room.topic,
                                    workspacePath: room.workspacePath,
                                    routingMode: room.routingMode,
                                    leadAgentId:
                                      room.leadAgentId && nextMembers.includes(room.leadAgentId)
                                        ? room.leadAgentId
                                        : nextMembers[0],
                                    memberAgentIds: nextMembers,
                                    folderName: room.folderName,
                                  })
                                },
                              } as CoopActionMenuItem,
                            ]
                          : []),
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
                </div>
                <div className="coop-member-model-picker">
                  <ModelSelectorPopover
                    activeProvider={resolved.provider}
                    activeModel={resolved.model}
                    availableProviders={availableProviders}
                    settingsConfig={settingsConfig}
                    onUpdateSettings={onUpdateSettings}
                    portal
                    lazyFetch
                    syncGlobalThinking={false}
                    triggerVariant="coop-card"
                    onSelect={(nextProvider, nextModel) => {
                      const nextIdentity = providerIdentity(nextProvider, settingsConfig)
                      const providerChanged =
                        resolved.provider.toLowerCase() !== nextProvider.toLowerCase()
                      void onSaveAgent({
                        id: agent.id,
                        handle: providerChanged ? nextIdentity.handle : agent.handle,
                        name: providerChanged ? nextIdentity.name : agent.name,
                        role: agent.role,
                        color: nextIdentity.color,
                        avatar: nextProvider,
                        provider: nextProvider,
                        model: nextModel,
                        systemPrompt: agent.systemPrompt,
                        tools: agent.tools ?? null,
                        sourceSubagent: agent.sourceSubagent ?? null,
                      })
                    }}
                  />
                </div>
              </div>
            )
          })}
        </div>
      </div>
    </div>
  )
}

export interface CoopRoomSettingsPaneProps {
  room: CoopRoom
  agents: CoopAgent[]
  settingsConfig: any
  activeProvider?: string
  recentWorkspacePaths?: string[]
  onBrowseWorkspace?: () => Promise<string | null>
  onSaveRoom: (draft: CoopRoomDraft) => Promise<void>
  onDeleteRoom: (roomId: string) => Promise<void>
  onSaved?: () => void
}

export function CoopRoomSettingsPane({
  room,
  agents,
  settingsConfig,
  activeProvider,
  recentWorkspacePaths = [],
  onBrowseWorkspace,
  onSaveRoom,
  onDeleteRoom,
  onSaved,
}: CoopRoomSettingsPaneProps) {
  const [name, setName] = useState(room.name)
  const [topic, setTopic] = useState(room.topic)
  const [workspacePath, setWorkspacePath] = useState(room.workspacePath || '')
  const [routingMode, setRoutingMode] = useState<CoopRoutingMode>(room.routingMode)
  const [leadAgentId, setLeadAgentId] = useState<string>(room.leadAgentId || '')
  const [memberIds, setMemberIds] = useState<string[]>(room.memberAgentIds)
  const [saving, setSaving] = useState(false)

  useEffect(() => {
    setName(room.name)
    setTopic(room.topic)
    setWorkspacePath(room.workspacePath || '')
    setRoutingMode(room.routingMode)
    setLeadAgentId(room.leadAgentId || '')
    setMemberIds(room.memberAgentIds)
  }, [room])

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
      onSaved?.()
    } finally {
      setSaving(false)
    }
  }

  return (
    <div className="coop-inspector-body">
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
          <textarea
            rows={2}
            value={topic}
            onChange={(e) => setTopic(e.target.value)}
            placeholder="What is this team working on?"
          />
        </label>

        <label className="coop-field">
          <span>Workspace Folder</span>
          <div className="coop-workspace-input-row">
            <input
              type="text"
              list="coop-room-recent-workspaces"
              value={workspacePath}
              title={workspacePath || 'Default active workspace'}
              onChange={(e) => setWorkspacePath(e.target.value)}
              placeholder="Default active workspace"
            />
            {onBrowseWorkspace && (
              <button
                type="button"
                className="coop-browse-btn"
                title="Browse workspace folder"
                aria-label="Browse workspace folder"
                onClick={async () => {
                  const picked = await onBrowseWorkspace()
                  if (picked) setWorkspacePath(picked)
                }}
              >
                <FolderOpen size={14} />
                <span>Browse</span>
              </button>
            )}
          </div>
          {recentWorkspacePaths.length > 0 && (
            <datalist id="coop-room-recent-workspaces">
              {recentWorkspacePaths.map((p) => (
                <option key={p} value={p} />
              ))}
            </datalist>
          )}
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
            {agents.map((a) => {
              const resolved = resolveAgentModelDisplay(a, settingsConfig, activeProvider)
              return (
                <label key={a.id} className="coop-check-row">
                  <input
                    type="checkbox"
                    checked={memberIds.includes(a.id)}
                    onChange={() => toggleMember(a.id)}
                  />
                  <ProviderBrandIcon
                    provider={resolved.provider}
                    model={resolved.model}
                    customProviders={settingsConfig?.customProviders}
                    size={14}
                  />
                  <span>{a.name}</span>
                  <span className="coop-role-pill">{a.role}</span>
                </label>
              )
            })}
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
    </div>
  )
}

interface CoopInspectorProps {
  room: CoopRoom | null
  agents: CoopAgent[]
  delegations: CoopDelegationTask[]
  settingsConfig: any
  availableProviders: string[]
  activeProvider?: string
  tabRequest?: { roomId: string; tab: 'team' | 'settings'; seq: number } | null
  onUpdateSettings?: (config: any) => void
  onMentionAgent: (handle: string) => void
  onOpenDm: (agentId: string) => void
  onEditAgent: (agent: CoopAgent) => void
  onDeleteAgent: (agentId: string) => Promise<void>
  onSaveAgent: (draft: CoopAgentDraft) => Promise<void>
  onSaveRoom: (draft: CoopRoomDraft) => Promise<void>
  onDeleteRoom: (roomId: string) => Promise<void>
}

export default function CoopInspector({
  room,
  agents,
  delegations,
  settingsConfig,
  availableProviders,
  activeProvider,
  tabRequest,
  onUpdateSettings,
  onMentionAgent,
  onOpenDm,
  onEditAgent,
  onDeleteAgent,
  onSaveAgent,
  onSaveRoom,
  onDeleteRoom,
}: CoopInspectorProps) {
  const [tab, setTab] = useState<'team' | 'settings'>('team')
  const lastConsumedTabSeqRef = useRef<number>(0)

  useEffect(() => {
    setTab('team')
  }, [room?.id])

  useEffect(() => {
    if (!tabRequest || tabRequest.seq === lastConsumedTabSeqRef.current) return
    if (room && tabRequest.roomId === room.id) {
      lastConsumedTabSeqRef.current = tabRequest.seq
      setTab(tabRequest.tab === 'settings' && room.kind === 'channel' ? 'settings' : 'team')
    }
  }, [tabRequest, room?.id, room?.kind])

  if (!room) return null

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

      {tab === 'team' || room.kind !== 'channel' ? (
        <CoopTeamTasksPane
          room={room}
          agents={agents}
          delegations={delegations}
          settingsConfig={settingsConfig}
          activeProvider={activeProvider}
          availableProviders={availableProviders}
          onUpdateSettings={onUpdateSettings}
          onMentionAgent={onMentionAgent}
          onOpenDm={onOpenDm}
          onEditAgent={onEditAgent}
          onDeleteAgent={onDeleteAgent}
          onSaveAgent={onSaveAgent}
          onSaveRoom={onSaveRoom}
        />
      ) : (
        <CoopRoomSettingsPane
          room={room}
          agents={agents}
          settingsConfig={settingsConfig}
          activeProvider={activeProvider}
          onSaveRoom={onSaveRoom}
          onDeleteRoom={onDeleteRoom}
          onSaved={() => setTab('team')}
        />
      )}
    </aside>
  )
}
