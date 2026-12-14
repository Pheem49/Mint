import React, { useEffect, useState } from 'react'
import { X, Trash2 } from 'lucide-react'
import type { CoopAgent, CoopAgentDraft, CoopRoomDraft, CoopRoutingMode } from '../../coop/types'
import type { SubagentDefinition } from '../../types'
import { catalogPlatform } from '../../platform'
import { useProviderModels } from '@/hooks/useProviderModels'
import SearchableModelCombobox from '../Settings/SearchableModelCombobox'

const COLOR_SWATCHES = ['#f59e0b', '#10b981', '#38bdf8', '#a855f7', '#f43f5e', '#14b8a6', '#6366f1']
const AVATAR_GLYPHS = ['◆', '■', '●', '▲', '✦', '★', '◈']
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

const BASE_PROVIDER_CHOICES = [
  { value: '', label: 'Use Mint Default Provider' },
  { value: 'gemini', label: 'Google Gemini' },
  { value: 'anthropic', label: 'Anthropic Claude' },
  { value: 'openai', label: 'OpenAI' },
  { value: 'opencode', label: 'OpenCode' },
  { value: 'openrouter', label: 'OpenRouter' },
  { value: 'deepseek', label: 'DeepSeek' },
  { value: 'huggingface', label: 'HuggingFace' },
  { value: 'ollama', label: 'Ollama' },
  { value: 'local_openai', label: 'LM Studio / Local' },
]

function detectInitialToolProfile(tools?: string[] | null): 'full' | 'readonly' | 'custom' {
  if (!tools || tools.length === 0) return 'full'
  if (tools.every((t) => READ_ONLY_SET.has(t))) return 'readonly'
  return 'custom'
}

export function CoopAgentModal({
  agent,
  settingsConfig,
  onSave,
  onDelete,
  onClose,
}: {
  agent: CoopAgent | null
  settingsConfig: any
  onSave: (draft: CoopAgentDraft) => Promise<void>
  onDelete?: (agentId: string) => Promise<void>
  onClose: () => void
}) {
  const [name, setName] = useState(agent?.name || '')
  const [handle, setHandle] = useState(agent?.handle || '')
  const [role, setRole] = useState(agent?.role || 'Specialist')
  const [color, setColor] = useState(agent?.color || COLOR_SWATCHES[1])
  const [avatar, setAvatar] = useState(agent?.avatar || '✦')
  const [provider, setProvider] = useState(agent?.provider || '')
  const [model, setModel] = useState(agent?.model || '')
  const [toolProfile, setToolProfile] = useState<'full' | 'readonly' | 'custom'>(() =>
    detectInitialToolProfile(agent?.tools),
  )
  const [customToolsText, setCustomToolsText] = useState(
    () => (agent?.tools ?? []).join(', '),
  )
  const [systemPrompt, setSystemPrompt] = useState(agent?.systemPrompt || '')
  const [saving, setSaving] = useState(false)

  const providerChoices = [
    ...BASE_PROVIDER_CHOICES,
    ...((Array.isArray(settingsConfig?.customProviders) ? settingsConfig.customProviders : [])
      .map((cp: any) => ({
        value: `custom:${cp.id}`,
        label: `${cp.name || cp.id} (Custom)`,
      }))),
  ]

  const apiKey =
    provider === 'gemini'
      ? settingsConfig?.apiKey || ''
      : provider === 'anthropic'
      ? settingsConfig?.anthropicApiKey || ''
      : provider === 'openai'
      ? settingsConfig?.openaiApiKey || ''
      : provider === 'opencode'
      ? settingsConfig?.opencodeApiKey || ''
      : provider === 'openrouter'
      ? settingsConfig?.openrouterApiKey || ''
      : provider === 'deepseek'
      ? settingsConfig?.deepseekApiKey || ''
      : provider === 'huggingface'
      ? settingsConfig?.huggingfaceApiKey || ''
      : ''

  const authMethod =
    provider === 'gemini'
      ? settingsConfig?.geminiAuthMethod
      : provider === 'anthropic'
      ? settingsConfig?.anthropicAuthMethod
      : provider === 'openai'
      ? settingsConfig?.openaiAuthMethod
      : provider === 'opencode'
      ? settingsConfig?.opencodeAuthMethod || 'cli'
      : undefined

  const { models: providerModels } = useProviderModels(
    provider || 'gemini',
    apiKey,
    provider === 'local_openai' ? settingsConfig?.localApiBaseUrl : undefined,
    authMethod,
    { enabled: Boolean(provider) && !provider.startsWith('custom:') },
  )

  const submit = async (e: React.FormEvent) => {
    e.preventDefault()
    if (!name.trim()) return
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
        name: name.trim(),
        handle: (handle.trim() || name.trim()).replace(/^@/, ''),
        role: role.trim() || 'Agent',
        color,
        avatar,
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
          <h3>{agent ? `Edit ${agent.name}` : 'New AI Teammate'}</h3>
          <button type="button" className="coop-icon-btn" onClick={onClose} aria-label="Close">
            <X size={15} />
          </button>
        </div>

        <form className="coop-modal-form" onSubmit={submit}>
          <div className="coop-form-grid">
            <label className="coop-field">
              <span>Name</span>
              <input type="text" value={name} onChange={(e) => setName(e.target.value)} placeholder="e.g. Atlas" required />
            </label>
            <label className="coop-field">
              <span>@handle</span>
              <input type="text" value={handle} onChange={(e) => setHandle(e.target.value)} placeholder="e.g. atlas" />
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

          <div className="coop-form-grid">
            <div className="coop-field">
              <span>Color</span>
              <div className="coop-swatch-row">
                {COLOR_SWATCHES.map((c) => (
                  <button
                    key={c}
                    type="button"
                    className={`coop-swatch ${color === c ? 'is-selected' : ''}`}
                    style={{ background: c }}
                    onClick={() => setColor(c)}
                  />
                ))}
              </div>
            </div>
            <div className="coop-field">
              <span>Glyph</span>
              <div className="coop-swatch-row">
                {AVATAR_GLYPHS.map((g) => (
                  <button
                    key={g}
                    type="button"
                    className={`coop-glyph-btn ${avatar === g ? 'is-selected' : ''}`}
                    onClick={() => setAvatar(g)}
                  >
                    {g}
                  </button>
                ))}
              </div>
            </div>
          </div>

          <div className="coop-form-grid">
            <label className="coop-field">
              <span>Provider</span>
              <select
                value={provider}
                onChange={(e) => {
                  setProvider(e.target.value)
                  setModel('')
                }}
              >
                {providerChoices.map((p) => (
                  <option key={p.value} value={p.value}>
                    {p.label}
                  </option>
                ))}
              </select>
            </label>
            <div className="coop-field">
              <span>Model</span>
              {provider ? (
                <SearchableModelCombobox
                  value={model}
                  models={providerModels}
                  onChange={setModel}
                  onCustomChange={setModel}
                  placeholder="Default provider model"
                />
              ) : (
                <input
                  type="text"
                  value={model}
                  onChange={(e) => setModel(e.target.value)}
                  placeholder="Follows active Mint model"
                  disabled
                />
              )}
            </div>
          </div>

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
  defaultWorkspacePath,
  onSave,
  onClose,
}: {
  agents: CoopAgent[]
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
              {agents.map((a) => (
                <label key={a.id} className="coop-check-row">
                  <input type="checkbox" checked={memberIds.includes(a.id)} onChange={() => toggleMember(a.id)} />
                  <span className="coop-dot" style={{ background: a.color }} />
                  <span>{a.name}</span>
                  <span className="coop-role-pill">{a.role}</span>
                </label>
              ))}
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
