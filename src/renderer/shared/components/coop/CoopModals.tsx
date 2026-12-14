import React, { useEffect, useState } from 'react'
import { X, Trash2, RotateCcw } from 'lucide-react'
import type { CoopAgent, CoopAgentDraft, CoopRoomDraft, CoopRoutingMode } from '../../coop/types'
import type { SubagentDefinition } from '../../types'
import { catalogPlatform } from '../../platform'
import { providerIdentity, resolveAgentModelDisplay } from '../../utils/providers'
import ModelSelectorPopover from '../chat/ModelSelectorPopover'
import ProviderBrandIcon from '../ui/ProviderBrandIcon'
import { CoopAgentAvatar } from './CoopRoomList'

// Mirrors `crate::swarm::READ_ONLY_ACTIONS` (excluding `finish`) so UI read-only
// agents stay off the per-workspace write semaphore.
const READ_ONLY_TOOLS = [
  'list_files',
  'read_file',
  'search_code',
  'symbols',
  'find_definition',
  'find_references',
  'repo_map',
  'semantic_search',
  'knowledge_search',
  'web_search',
  'memory_recall',
  'git_status',
  'git_diff',
  'git_log',
  'git_branch',
  'detect_project',
  'list_tests',
  'read_diagnostics',
  'view_image',
  'mcp_list_tools',
]
const READ_ONLY_SET = new Set(READ_ONLY_TOOLS)

function detectInitialToolProfile(tools?: string[] | null): 'full' | 'readonly' | 'custom' {
  if (!tools || tools.length === 0) return 'full'
  if (tools.every((t) => READ_ONLY_SET.has(t))) return 'readonly'
  return 'custom'
}

export function CoopAgentModal({
  agent,
  settingsConfig,
  availableProviders,
  activeProvider,
  onUpdateSettings,
  onSave,
  onDelete,
  onClose,
}: {
  agent: CoopAgent | null
  settingsConfig: any
  availableProviders: string[]
  activeProvider?: string
  onUpdateSettings?: (config: any) => void
  onSave: (draft: CoopAgentDraft) => Promise<void>
  onDelete?: (agentId: string) => Promise<void>
  onClose: () => void
}) {
  const initialResolved = resolveAgentModelDisplay(
    { provider: agent?.provider ?? null, model: agent?.model ?? null },
    settingsConfig,
    activeProvider,
  )
  const [provider, setProvider] = useState(agent?.provider || '')
  const [model, setModel] = useState(agent?.model || '')
  const [name, setName] = useState(agent?.name || initialResolved.identity.name)
  const [handle, setHandle] = useState(agent?.handle || initialResolved.identity.handle)
  const [role, setRole] = useState(agent?.role || 'Specialist')
  const [toolProfile, setToolProfile] = useState<'full' | 'readonly' | 'custom'>(() =>
    detectInitialToolProfile(agent?.tools),
  )
  const [customToolsText, setCustomToolsText] = useState(
    () => (agent?.tools ?? []).join(', '),
  )
  const [systemPrompt, setSystemPrompt] = useState(agent?.systemPrompt || '')
  const [saving, setSaving] = useState(false)

  const resolvedModel = resolveAgentModelDisplay(
    { provider: provider || null, model: model || null },
    settingsConfig,
    activeProvider,
  )

  const submit = async (e: React.FormEvent) => {
    e.preventDefault()
    const finalName = name.trim() || resolvedModel.identity.name
    const finalHandle = (handle.trim() || resolvedModel.identity.handle || finalName).replace(/^@/, '')
    setSaving(true)
    try {
      const resolvedTools =
        toolProfile === 'readonly'
          ? READ_ONLY_TOOLS
          : toolProfile === 'custom'
          ? customToolsText
              .split(',')
              .map((t) => t.trim())
              .filter(Boolean)
          : null
      await onSave({
        id: agent?.id ?? null,
        name: finalName,
        handle: finalHandle,
        role: role.trim() || 'Agent',
        color: resolvedModel.identity.color,
        avatar: resolvedModel.provider || resolvedModel.identity.handle,
        provider: provider || null,
        model: model.trim() || null,
        systemPrompt: systemPrompt.trim(),
        tools: resolvedTools && resolvedTools.length > 0 ? resolvedTools : null,
        sourceSubagent: agent?.sourceSubagent ?? null,
      })
      onClose()
    } finally {
      setSaving(false)
    }
  }

  return (
    <div className="coop-modal-backdrop" onMouseDown={onClose}>
      <div className="coop-modal" onMouseDown={(e) => e.stopPropagation()} role="dialog" aria-label="Configure Co-op Agent">
        <div className="coop-modal-header">
          <div className="coop-modal-title-with-logo">
            <CoopAgentAvatar
              provider={resolvedModel.provider}
              model={resolvedModel.model}
              settingsConfig={settingsConfig}
              activeProvider={activeProvider}
              size="sm"
            />
            <h3>{agent ? `Edit ${name || agent.name}` : 'New AI Teammate'}</h3>
          </div>
          <button type="button" className="coop-icon-btn" onClick={onClose} aria-label="Close">
            <X size={15} />
          </button>
        </div>

        <form className="coop-modal-form" onSubmit={submit}>
          <div className="coop-field">
            <div className="coop-field-head">
              <span>Provider &amp; Model</span>
              {!resolvedModel.isInherited ? (
                <button
                  type="button"
                  className="coop-reset-model-btn"
                  onClick={() => {
                    const defaultResolved = resolveAgentModelDisplay(
                      { provider: null, model: null },
                      settingsConfig,
                      activeProvider,
                    )
                    setProvider('')
                    setModel('')
                    setName(defaultResolved.identity.name)
                    setHandle(defaultResolved.identity.handle)
                  }}
                  title="Reset to follow Mint's active chat model"
                >
                  <RotateCcw size={11} />
                  <span>Follow Mint active model</span>
                </button>
              ) : (
                <span className="coop-inherited-hint">Following Mint active model</span>
              )}
            </div>
            <ModelSelectorPopover
              activeProvider={resolvedModel.provider}
              activeModel={resolvedModel.model}
              availableProviders={availableProviders}
              settingsConfig={settingsConfig}
              onUpdateSettings={onUpdateSettings}
              portal
              syncGlobalThinking={false}
              triggerVariant="coop-modal"
              onSelect={(nextProvider, nextModel) => {
                const nextIdentity = providerIdentity(nextProvider, settingsConfig)
                const providerChanged =
                  resolvedModel.provider.toLowerCase() !== nextProvider.toLowerCase()
                setProvider(nextProvider)
                setModel(nextModel)
                if (providerChanged || !name.trim() || name.trim() === resolvedModel.identity.name) {
                  setName(nextIdentity.name)
                }
                if (providerChanged || !handle.trim() || handle.trim() === resolvedModel.identity.handle) {
                  setHandle(nextIdentity.handle)
                }
              }}
            />
          </div>

          <div className="coop-form-grid">
            <label className="coop-field">
              <span>Name</span>
              <input
                type="text"
                value={name}
                onChange={(e) => setName(e.target.value)}
                placeholder={resolvedModel.identity.name}
                required
              />
            </label>
            <label className="coop-field">
              <span>@handle</span>
              <input
                type="text"
                value={handle}
                onChange={(e) => setHandle(e.target.value)}
                placeholder={resolvedModel.identity.handle}
              />
            </label>
          </div>

          <div className="coop-form-grid">
            <label className="coop-field">
              <span>Role Badge</span>
              <input type="text" value={role} onChange={(e) => setRole(e.target.value)} placeholder="e.g. Builder, Research" />
            </label>
            <label className="coop-field">
              <span>Tool Permissions</span>
              <select
                value={toolProfile}
                onChange={(e) => setToolProfile(e.target.value as 'full' | 'readonly' | 'custom')}
              >
                <option value="full">Full Agentic (files, shell, web, MCP)</option>
                <option value="readonly">Read-Only + Web Search (parallel safe)</option>
                <option value="custom">Custom Tool Allowlist</option>
              </select>
            </label>
          </div>

          {toolProfile === 'custom' && (
            <label className="coop-field">
              <span>Allowed Tools (comma-separated)</span>
              <input
                type="text"
                value={customToolsText}
                onChange={(e) => setCustomToolsText(e.target.value)}
                placeholder="e.g. read_file, search_code, run_shell"
              />
            </label>
          )}

          <label className="coop-field">
            <span>System Prompt &amp; Responsibilities</span>
            <textarea
              rows={4}
              value={systemPrompt}
              onChange={(e) => setSystemPrompt(e.target.value)}
              placeholder="Describe what this agent owns, how it works, and how it reports back..."
            />
          </label>

          <div className="coop-form-actions">
            <button type="submit" className="coop-primary-btn" disabled={saving || !name.trim()}>
              {saving ? 'Saving…' : agent ? 'Save Changes' : 'Create Agent'}
            </button>
            {agent && onDelete && (
              <button
                type="button"
                className="coop-danger-btn"
                onClick={async () => {
                  await onDelete(agent.id)
                  onClose()
                }}
              >
                <Trash2 size={13} />
                <span>Delete</span>
              </button>
            )}
          </div>
        </form>
      </div>
    </div>
  )
}

export function CoopCreateRoomModal({
  agents,
  settingsConfig,
  activeProvider,
  defaultWorkspacePath,
  onSave,
  onClose,
}: {
  agents: CoopAgent[]
  settingsConfig?: any
  activeProvider?: string
  defaultWorkspacePath?: string
  onSave: (draft: CoopRoomDraft) => Promise<void>
  onClose: () => void
}) {
  const [name, setName] = useState('')
  const [topic, setTopic] = useState('')
  const [routingMode, setRoutingMode] = useState<CoopRoutingMode>('lead')
  const [memberIds, setMemberIds] = useState<string[]>(() => agents.map((a) => a.id))
  const [leadAgentId, setLeadAgentId] = useState<string>(() => agents[0]?.id || '')
  const [saving, setSaving] = useState(false)

  const toggleMember = (id: string) => {
    setMemberIds((prev) =>
      prev.includes(id) ? prev.filter((m) => m !== id) : [...prev, id],
    )
  }

  const submit = async (e: React.FormEvent) => {
    e.preventDefault()
    if (!name.trim() || memberIds.length === 0) return
    setSaving(true)
    try {
      await onSave({
        name: name.trim().replace(/^#/, ''),
        topic: topic.trim(),
        workspacePath: defaultWorkspacePath || null,
        routingMode,
        leadAgentId: leadAgentId && memberIds.includes(leadAgentId) ? leadAgentId : memberIds[0],
        memberAgentIds: memberIds,
      })
      onClose()
    } finally {
      setSaving(false)
    }
  }

  return (
    <div className="coop-modal-backdrop" onMouseDown={onClose}>
      <div className="coop-modal" onMouseDown={(e) => e.stopPropagation()} role="dialog" aria-label="Create Co-op Channel">
        <div className="coop-modal-header">
          <h3>New Team Channel</h3>
          <button type="button" className="coop-icon-btn" onClick={onClose} aria-label="Close">
            <X size={15} />
          </button>
        </div>

        <form className="coop-modal-form" onSubmit={submit}>
          <label className="coop-field">
            <span>Channel Name</span>
            <input type="text" value={name} onChange={(e) => setName(e.target.value)} placeholder="e.g. launch" required />
          </label>
          <label className="coop-field">
            <span>Topic</span>
            <input type="text" value={topic} onChange={(e) => setTopic(e.target.value)} placeholder="e.g. Friday launch coordination" />
          </label>
          <div className="coop-form-grid">
            <label className="coop-field">
              <span>Routing Mode</span>
              <select value={routingMode} onChange={(e) => setRoutingMode(e.target.value as CoopRoutingMode)}>
                <option value="lead">Lead-led (Team Lead delegates)</option>
                <option value="broadcast">Broadcast (Auto-pick relevant)</option>
              </select>
            </label>
            {routingMode === 'lead' && (
              <label className="coop-field">
                <span>Team Lead</span>
                <select value={leadAgentId} onChange={(e) => setLeadAgentId(e.target.value)}>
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
          </div>
          <div className="coop-field">
            <span>Select Teammates</span>
            <div className="coop-checklist">
              {agents.map((a) => {
                const resolved = resolveAgentModelDisplay(a, settingsConfig, activeProvider)
                return (
                  <label key={a.id} className="coop-check-row">
                    <input type="checkbox" checked={memberIds.includes(a.id)} onChange={() => toggleMember(a.id)} />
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
            <button type="submit" className="coop-primary-btn" disabled={saving || !name.trim() || memberIds.length === 0}>
              {saving ? 'Creating…' : 'Create Channel'}
            </button>
          </div>
        </form>
      </div>
    </div>
  )
}

export function CoopImportSubagentModal({
  workspacePath,
  onImport,
  onClose,
}: {
  workspacePath?: string
  onImport: (name: string) => Promise<void>
  onClose: () => void
}) {
  const [subagents, setSubagents] = useState<SubagentDefinition[]>([])
  const [loading, setLoading] = useState(true)
  const [importing, setImporting] = useState<string | null>(null)

  useEffect(() => {
    let alive = true
    catalogPlatform
      .listSubagents(workspacePath || undefined)
      .then((list) => {
        if (alive && Array.isArray(list)) setSubagents(list)
      })
      .catch(() => {})
      .finally(() => {
        if (alive) setLoading(false)
      })
    return () => {
      alive = false
    }
  }, [workspacePath])

  return (
    <div className="coop-modal-backdrop" onMouseDown={onClose}>
      <div className="coop-modal" onMouseDown={(e) => e.stopPropagation()} role="dialog" aria-label="Import Subagent">
        <div className="coop-modal-header">
          <h3>Import Subagent into Co-op</h3>
          <button type="button" className="coop-icon-btn" onClick={onClose} aria-label="Close">
            <X size={15} />
          </button>
        </div>

        <div className="coop-import-list">
          {loading ? (
            <div className="coop-empty-hint">Loading subagents…</div>
          ) : subagents.length === 0 ? (
            <div className="coop-empty-hint">No subagent definitions found in `.agents/subagents/` or global `mint-agents/`.</div>
          ) : (
            subagents.map((sub) => (
              <div key={sub.name} className="coop-import-row">
                <div className="coop-import-meta">
                  <strong>{sub.name}</strong>
                  <span>{sub.description || sub.sourcePath}</span>
                </div>
                <button
                  type="button"
                  className="coop-primary-btn"
                  disabled={importing === sub.name}
                  onClick={async () => {
                    setImporting(sub.name)
                    try {
                      await onImport(sub.name)
                      onClose()
                    } finally {
                      setImporting(null)
                    }
                  }}
                >
                  {importing === sub.name ? 'Importing…' : 'Import'}
                </button>
              </div>
            ))
          )}
        </div>
      </div>
    </div>
  )
}
