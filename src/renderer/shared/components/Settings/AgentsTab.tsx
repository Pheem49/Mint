import SelectField from '../ui/SelectField'
import React, { useEffect, useState } from 'react'
import { DEFAULT_CONFIG } from '../../constants/config'
import { HF_MODELS } from '../../constants/models'
import type { CustomProviderConfig, SubagentDefinition, SubagentDraft } from '../../types'
import { catalogPlatform } from '../../platform'
import ApiKeyInput from './ApiKeyInput'

const { listSubagents, saveSubagent, deleteSubagent } = catalogPlatform

export interface Agent {
  id: string
  name: string
  provider: string
  model: string
  apiKey?: string
  systemInstruction?: string
  systemPrompt?: string
  enabled?: boolean
  avatar?: string
}

interface AgentsTabProps {
  config: typeof DEFAULT_CONFIG & { agents?: Agent[], customProviders?: CustomProviderConfig[] }
  updateField: (field: any, value: any) => void
  dynamicOllamaModels?: string[]
  providerModels: Record<string, string[]>
  onNotify?: (text: string, tone?: 'info' | 'error' | 'success') => void
  onConfirm?: (options: { title: string; message: string; confirmLabel?: string; danger?: boolean }) => Promise<boolean>
}

export default function AgentsTab({
  config,
  updateField,
  dynamicOllamaModels = [],
  providerModels,
  onNotify,
  onConfirm,
}: AgentsTabProps) {
  const agents = config.agents || []
  const [editingAgent, setEditingAgent] = useState<Agent | null>(null)
  const [name, setName] = useState('')
  const [provider, setProvider] = useState('gemini')
  const [model, setModel] = useState('gemini-2.5-flash')
  const [apiKey, setApiKey] = useState('')
  const [systemInstruction, setSystemInstruction] = useState('')
  const [isEditing, setIsEditing] = useState(false)

  const handleProviderChange = (newProvider: string) => {
    setProvider(newProvider)
    if (newProvider === 'gemini') setModel(config.geminiModel || providerModels.gemini[0] || '')
    else if (newProvider === 'openai') setModel(config.openaiModel || providerModels.openai[0] || '')
    else if (newProvider === 'opencode') setModel(config.opencodeModel || providerModels.opencode?.[0] || '')
    else if (newProvider === 'openrouter') setModel(config.openrouterModel || providerModels.openrouter[0] || '')
    else if (newProvider === 'deepseek') setModel(config.deepseekModel || providerModels.deepseek[0] || '')
    else if (newProvider === 'anthropic') setModel(config.anthropicModel || providerModels.anthropic[0] || '')
    else if (newProvider === 'huggingface') setModel(config.hfModel || HF_MODELS[0])
    else if (newProvider === 'local_openai') setModel(config.localModelName || providerModels.local_openai[0] || '')
    else if (newProvider === 'ollama') setModel(config.ollamaModel || dynamicOllamaModels[0] || '')
    else if (newProvider.startsWith('custom:')) {
      const cpId = newProvider.replace(/^custom:/, '')
      const cp = (config.customProviders ?? []).find(p => p.id === cpId)
      setModel(cp?.models[0]?.modelId ?? '')
    }
  }

  const handleEdit = (agent: Agent) => {
    setEditingAgent(agent)
    setName(agent.name)
    setProvider(agent.provider)
    setModel(agent.model)
    setApiKey(agent.apiKey || '')
    setSystemInstruction(agent.systemInstruction || agent.systemPrompt || '')
    setIsEditing(true)
  }

  const handleSaveAgent = () => {
    if (!name.trim()) {
      onNotify?.('Please enter an agent name.', 'error')
      return
    }

    let updatedAgents: Agent[] = []
    if (editingAgent) {
      // Update existing agent
      updatedAgents = agents.map(a =>
        a.id === editingAgent.id
          ? {
              ...a,
              name,
              provider,
              model,
              apiKey: apiKey || undefined,
              systemInstruction,
              systemPrompt: systemInstruction,
              enabled: a.enabled ?? true,
            }
          : a
      )
    } else {
      // Add new agent
      const newAgent: Agent = {
        id: `agent-${Date.now()}`,
        name,
        provider,
        model,
        apiKey: apiKey || undefined,
        systemInstruction,
        systemPrompt: systemInstruction,
        enabled: true
      }
      updatedAgents = [...agents, newAgent]
    }

    updateField('agents', updatedAgents)
    closeForm()
  }

  const handleDeleteAgent = async (id: string) => {
    const confirmed = onConfirm
      ? await onConfirm({
          title: 'Delete agent',
          message: 'Are you sure you want to delete this agent?',
          confirmLabel: 'Delete Agent',
          danger: true,
        })
      : true
    if (confirmed) {
      const updatedAgents = agents.filter(a => a.id !== id)
      updateField('agents', updatedAgents)
    }
  }

  const handleToggleAgent = (id: string, enabled: boolean) => {
    const updatedAgents = agents.map(a =>
      a.id === id ? { ...a, enabled } : a
    )
    updateField('agents', updatedAgents)
  }

  const handleDisableAll = () => {
    const updatedAgents = agents.map(a => ({ ...a, enabled: false }))
    updateField('agents', updatedAgents)
  }

  const closeForm = () => {
    setEditingAgent(null)
    setName('')
    setProvider('gemini')
    setModel('gemini-2.5-flash')
    setApiKey('')
    setSystemInstruction('')
    setIsEditing(false)
  }

  const handleAddClick = () => {
    setEditingAgent(null)
    setName('')
    setProvider('gemini')
    setModel('gemini-2.5-flash')
    setApiKey('')
    setSystemInstruction('')
    setIsEditing(true)
  }

  // Available providers for agent routing
  const availableProviders = [
    { value: 'gemini', label: 'Google Gemini', hasKey: true },
    { value: 'openai', label: 'OpenAI', hasKey: !!config.openaiApiKey || config.openaiAuthMethod === 'cli' },
    { value: 'anthropic', label: 'Anthropic Claude', hasKey: !!config.anthropicApiKey || config.anthropicAuthMethod === 'cli' },
    {
      value: 'opencode',
      label: 'OpenCode',
      hasKey:
        (config.opencodeAuthMethod || 'cli') === 'api_key'
          ? !!config.opencodeApiKey
          : ((providerModels.opencode?.length ?? 0) > 0 || !!config.opencodeModel),
    },
    { value: 'openrouter', label: 'OpenRouter', hasKey: !!config.openrouterApiKey },
    { value: 'deepseek', label: 'DeepSeek', hasKey: !!config.deepseekApiKey },
    { value: 'huggingface', label: 'Hugging Face', hasKey: !!config.hfApiKey },
    { value: 'local_openai', label: 'Local OpenAI', hasKey: !!config.localApiBaseUrl },
    { value: 'ollama', label: 'Ollama (Local)', hasKey: !!config.ollamaHost },
    // Custom providers — available whenever they have a base URL configured
    ...(config.customProviders ?? [])
      .filter(cp => cp.baseUrl.trim().length > 0)
      .map(cp => ({
        value: `custom:${cp.id}`,
        label: `${cp.displayName || cp.id} (Custom)`,
        hasKey: true,
      })),
  ].filter(p => p.hasKey);

  // Find out what models list corresponds to the selected provider
  let modelList: readonly string[] = []
  let defaultGeneralModel = ''
  if (provider === 'gemini') {
    modelList = providerModels.gemini
    defaultGeneralModel = config.geminiModel
  } else if (provider === 'openai') {
    modelList = providerModels.openai
    defaultGeneralModel = config.openaiModel
  } else if (provider === 'opencode') {
    modelList = providerModels.opencode ?? []
    defaultGeneralModel = config.opencodeModel
  } else if (provider === 'openrouter') {
    modelList = providerModels.openrouter
    defaultGeneralModel = config.openrouterModel
  } else if (provider === 'deepseek') {
    modelList = providerModels.deepseek
    defaultGeneralModel = config.deepseekModel
  } else if (provider === 'anthropic') {
    modelList = providerModels.anthropic
    defaultGeneralModel = config.anthropicModel
  } else if (provider === 'huggingface') {
    modelList = HF_MODELS
    defaultGeneralModel = config.hfModel
  } else if (provider === 'local_openai') {
    modelList = providerModels.local_openai
    defaultGeneralModel = config.localModelName
  } else if (provider === 'ollama') {
    modelList = dynamicOllamaModels
    defaultGeneralModel = config.ollamaModel
  } else if (provider.startsWith('custom:')) {
    const cpId = provider.replace(/^custom:/, '')
    const cp = (config.customProviders ?? []).find(p => p.id === cpId)
    modelList = cp?.models.map(m => m.modelId) ?? []
    defaultGeneralModel = modelList[0] ?? ''
  }

  // Sort modelList so defaultGeneralModel is first (at the top)
  const sortedModelList = defaultGeneralModel 
    ? [defaultGeneralModel, ...modelList.filter(m => m !== defaultGeneralModel)]
    : modelList;

  const isCustomModel = !sortedModelList.includes(model)

  return (
    <div className="tab-pane active animate-fade-in" style={{ display: 'flex', flexDirection: 'column', gap: '24px' }}>
      <section className="setting-section">
        <div className="section-heading" style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center' }}>
          <div>
            <p className="section-kicker">Multi-Agent System</p>
            <h2 className="section-title">Agent collaboration settings</h2>
          </div>
          {!isEditing && (
            <div style={{ display: 'flex', gap: '10px', height: 'fit-content', flexShrink: 0 }}>
              <button className="btn btn-secondary" onClick={handleDisableAll} style={{ whiteSpace: 'nowrap' }}>
                Disable All
              </button>
              <button className="btn btn-primary" onClick={handleAddClick} style={{ whiteSpace: 'nowrap' }}>
                + Add Custom Agent
              </button>
            </div>
          )}
        </div>

        <div className="toggle-card" style={{ margin: '4px 0 24px 0' }}>
          <div className="toggle-row">
            <div>
              <label>Enable multi-agent collaboration</label>
              <p className="hint">Allow multiple specialized agents to collaborate sequentially (Planner → Coder → Reviewer).</p>
            </div>
            <label className="settings-toggle-switch">
              <input
                type="checkbox"
                checked={config.enableAgentCollaboration}
                onChange={(e) => updateField('enableAgentCollaboration', e.target.checked)}
              />
              <span className="settings-toggle-slider"></span>
            </label>
          </div>
        </div>

        {isEditing ? (
          <div className="form-grid single" style={{ background: 'var(--panel-soft)', padding: '20px', borderRadius: '8px', border: '1px solid var(--panel-raised)', marginTop: '10px' }}>
            <h3 style={{ margin: '0 0 16px 0', fontSize: '18px', color: 'var(--interactive-fg)' }}>
              {editingAgent ? `Edit Agent: ${editingAgent.name}` : 'Create New Agent'}
            </h3>
            
            <div className="setting-row">
              <label>Agent name</label>
              <input 
                type="text" 
                value={name} 
                onChange={(e) => setName(e.target.value)} 
                placeholder="e.g. Code Reviewer" 
              />
            </div>

            <div className="setting-row">
              <label>AI provider</label>
              <SelectField aria-label="AI provider" value={provider} onValueChange={(nextValue) => handleProviderChange(nextValue)}>
                {availableProviders.map(p => (
                  <option key={p.value} value={p.value}>{p.label}</option>
                ))}
              </SelectField>
            </div>

            <div className="setting-row">
              <label>Model name</label>
              <SelectField aria-label="Model name"
                value={isCustomModel ? 'custom' : model} 
                onValueChange={(nextValue) => {
                  const val = nextValue
                  if (val === 'custom') {
                    setModel('')
                  } else {
                    setModel(val)
                  }
                }}
              >
                {sortedModelList.map(m => (
                  <option key={m} value={m}>{m}</option>
                ))}
                <option value="custom">Custom...</option>
              </SelectField>
            </div>

            {isCustomModel && (
              <div className="setting-row">
                <label>Custom model name</label>
                <input 
                  type="text" 
                  value={model} 
                  onChange={(e) => setModel(e.target.value)} 
                  placeholder="Enter custom model name..." 
                />
              </div>
            )}

            <div className="setting-row">
              <label>Custom API Key (Optional)</label>
              <ApiKeyInput
                value={apiKey}
                onChange={(value) => setApiKey(value)}
                placeholder="Leave blank to use global provider API key"
              />
            </div>

            <div className="setting-row">
              <label>System instructions / role</label>
              <textarea 
                value={systemInstruction} 
                onChange={(e) => setSystemInstruction(e.target.value)} 
                placeholder="Describe this agent's goal, instructions, and personality..." 
                style={{ minHeight: '120px', resize: 'vertical' }}
              />
            </div>

            <div style={{ display: 'flex', gap: '10px', marginTop: '16px', justifyContent: 'flex-end' }}>
              <button className="btn btn-secondary" onClick={closeForm}>Cancel</button>
              <button className="btn btn-primary" onClick={handleSaveAgent}>Save agent</button>
            </div>
          </div>
        ) : (
          <div className="entity-list" style={{ marginTop: '16px' }}>
            {agents.map((agent) => (
              <div key={agent.id} className="entity-card">
                <div className="entity-card-header">
                  <div className="entity-card-header-left">
                    <strong className="entity-card-name">{agent.name}</strong>
                    <span className="entity-card-badge">{agent.provider} ({agent.model})</span>
                  </div>
                  <div className="entity-card-header-actions">
                    <label className="settings-toggle-switch">
                      <input
                        type="checkbox"
                        checked={agent.enabled}
                        onChange={(e) => handleToggleAgent(agent.id, e.target.checked)}
                      />
                      <span className="settings-toggle-slider"></span>
                    </label>
                    <button className="btn btn-secondary" style={{ padding: '4px 8px', fontSize: '12px' }} onClick={() => handleEdit(agent)}>Edit</button>
                    {!['planner', 'coder', 'reviewer'].includes(agent.id) && (
                      <button className="btn btn-danger" style={{ padding: '4px 8px', fontSize: '12px' }} onClick={() => handleDeleteAgent(agent.id)}>Delete</button>
                    )}
                  </div>
                </div>
                <p className="entity-card-desc">"{agent.systemInstruction}"</p>
              </div>
            ))}
            {agents.length === 0 && (
              <div className="entity-empty">No agents configured. Click "+ Add Custom Agent" to get started.</div>
            )}
          </div>
        )}
      </section>

      <SubagentsSection
        swarmMaxParallel={config.swarmMaxParallel ?? 4}
        onUpdateSwarmMaxParallel={val => updateField('swarmMaxParallel', val)}
        agentMaxSteps={config.agentMaxSteps ?? 40}
        onUpdateAgentMaxSteps={val => updateField('agentMaxSteps', val)}
        onNotify={onNotify}
        onConfirm={onConfirm}
      />
    </div>
  )
}

// The global directory is the uniquely-named `mint-agents` folder segment; anything else
// is workspace-scoped `.agents/subagents/`. Checking for that one segment name (rather than
// the two-segment `.agents/subagents` path) avoids depending on the OS path separator.
const isWorkspaceScoped = (sourcePath: string) => !sourcePath.includes('mint-agents')

const emptySubagentForm = {
  name: '',
  description: '',
  tools: '',
  model: '',
  provider: '',
  systemPrompt: '',
  scope: 'workspace' as 'workspace' | 'global'
}

function SubagentsSection({
  swarmMaxParallel = 4,
  onUpdateSwarmMaxParallel,
  agentMaxSteps = 40,
  onUpdateAgentMaxSteps,
  onNotify,
  onConfirm,
}: {
  swarmMaxParallel?: number
  onUpdateSwarmMaxParallel?: (val: number) => void
  agentMaxSteps?: number
  onUpdateAgentMaxSteps?: (val: number) => void
  onNotify?: (text: string, tone?: 'info' | 'error' | 'success') => void
  onConfirm?: (options: { title: string; message: string; confirmLabel?: string; danger?: boolean }) => Promise<boolean>
}) {
  const [subagents, setSubagents] = useState<SubagentDefinition[]>([])
  const [loading, setLoading] = useState(true)
  const [error, setError] = useState('')
  const [isEditing, setIsEditing] = useState(false)
  const [editingSourcePath, setEditingSourcePath] = useState<string | null>(null)
  const [form, setForm] = useState(emptySubagentForm)

  const workspacePath = typeof window !== 'undefined'
    ? window.localStorage.getItem('mint:last-workspace-path') || undefined
    : undefined

  const refresh = async () => {
    setLoading(true)
    setError('')
    try {
      setSubagents(await listSubagents(workspacePath))
    } catch (e) {
      setError(e instanceof Error ? e.message : 'Failed to load subagents.')
    } finally {
      setLoading(false)
    }
  }

  useEffect(() => {
    refresh()
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [])

  const closeForm = () => {
    setIsEditing(false)
    setEditingSourcePath(null)
    setForm(emptySubagentForm)
  }

  const handleAddClick = () => {
    setEditingSourcePath(null)
    setForm({ ...emptySubagentForm, scope: workspacePath ? 'workspace' : 'global' })
    setIsEditing(true)
  }

  const handleEdit = (subagent: SubagentDefinition) => {
    setEditingSourcePath(subagent.sourcePath)
    setForm({
      name: subagent.name,
      description: subagent.description,
      tools: subagent.tools?.join(', ') ?? '',
      model: subagent.model ?? '',
      provider: subagent.provider ?? '',
      systemPrompt: subagent.systemPrompt,
      scope: isWorkspaceScoped(subagent.sourcePath) ? 'workspace' : 'global'
    })
    setIsEditing(true)
  }

  const handleSave = async () => {
    if (!form.name.trim()) {
      onNotify?.('Please enter a subagent name.', 'error')
      return
    }
    if (!form.systemPrompt.trim()) {
      onNotify?.('Please describe what this subagent should do (its system prompt).', 'error')
      return
    }
    const draft: SubagentDraft = {
      name: form.name.trim(),
      description: form.description.trim(),
      tools: form.tools.trim()
        ? form.tools.split(',').map(t => t.trim()).filter(Boolean)
        : null,
      model: form.model.trim() || null,
      provider: form.provider.trim() || null,
      systemPrompt: form.systemPrompt,
      scope: form.scope,
      previousSourcePath: editingSourcePath
    }
    try {
      await saveSubagent(draft, workspacePath)
      closeForm()
      await refresh()
    } catch (e) {
      onNotify?.(e instanceof Error ? e.message : 'Failed to save subagent.', 'error')
    }
  }

  const handleDelete = async (subagent: SubagentDefinition) => {
    const confirmed = onConfirm
      ? await onConfirm({
          title: 'Delete subagent',
          message: `Delete subagent "${subagent.name}"?`,
          confirmLabel: 'Delete Subagent',
          danger: true,
        })
      : true
    if (!confirmed) return
    try {
      await deleteSubagent(subagent.sourcePath)
      await refresh()
    } catch (e) {
      onNotify?.(e instanceof Error ? e.message : 'Failed to delete subagent.', 'error')
    }
  }

  return (
    <section className="setting-section">
      <div className="section-heading" style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center' }}>
        <div>
          <p className="section-kicker">dispatch_agents</p>
          <h2 className="section-title">Subagents & Swarm Execution</h2>
        </div>
        {!isEditing && (
          <button className="btn btn-primary" onClick={handleAddClick} style={{ whiteSpace: 'nowrap' }}>
            + Add Subagent
          </button>
        )}
      </div>
      <p className="hint" style={{ margin: '4px 0 16px 0' }}>
        Focused workers the agent can delegate sub-tasks to in parallel mid-conversation. Each runs its own isolated
        conversation — only its final summary comes back, so exploring, reading files, or running tools doesn't
        bloat the main context.
      </p>

      <div style={{ marginBottom: '20px', padding: '12px 16px', background: 'var(--panel-soft, rgba(255,255,255,0.03))', borderRadius: '8px', border: '1px solid var(--border-subtle, rgba(255,255,255,0.08))' }}>
        <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center' }}>
          <div>
            <strong style={{ fontSize: '14px', color: 'var(--text-primary)' }}>Max Parallel Subagents</strong>
            <p className="hint" style={{ margin: '2px 0 0 0', fontSize: '12px' }}>
              Maximum number of read-only subagents allowed to run concurrently in parallel (1 to 8).
            </p>
          </div>
          <div style={{ display: 'flex', alignItems: 'center', gap: '8px' }}>
            <input
              type="range"
              min={1}
              max={8}
              value={swarmMaxParallel}
              onChange={e => onUpdateSwarmMaxParallel?.(parseInt(e.target.value, 10))}
              style={{ width: '100px', accentColor: 'var(--accent-color, #10b981)' }}
            />
            <span style={{ fontWeight: 600, minWidth: '24px', textAlign: 'center', color: 'var(--text-primary)' }}>
              {swarmMaxParallel}
            </span>
          </div>
        </div>
      </div>

      <div style={{ marginBottom: '20px', padding: '12px 16px', background: 'var(--panel-soft, rgba(255,255,255,0.03))', borderRadius: '8px', border: '1px solid var(--border-subtle, rgba(255,255,255,0.08))' }}>
        <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center' }}>
          <div>
            <strong style={{ fontSize: '14px', color: 'var(--text-primary)' }}>Agent Step Limit</strong>
            <p className="hint" style={{ margin: '2px 0 0 0', fontSize: '12px' }}>
              Maximum tool execution steps per turn (10 to 200, default 40). Warns 5 steps before limit and enforces graceful wrap-up on the final step.
            </p>
          </div>
          <div style={{ display: 'flex', alignItems: 'center', gap: '8px' }}>
            <input
              type="range"
              min={10}
              max={200}
              step={5}
              value={agentMaxSteps}
              onChange={e => onUpdateAgentMaxSteps?.(parseInt(e.target.value, 10))}
              style={{ width: '100px', accentColor: 'var(--accent-color, #10b981)' }}
            />
            <span style={{ fontWeight: 600, minWidth: '28px', textAlign: 'center', color: 'var(--text-primary)' }}>
              {agentMaxSteps}
            </span>
          </div>
        </div>
      </div>

      {isEditing ? (
        <div className="form-grid single" style={{ background: 'var(--panel-soft)', padding: '20px', borderRadius: '8px', border: '1px solid var(--panel-raised)' }}>
          <h3 style={{ margin: '0 0 16px 0', fontSize: '18px', color: 'var(--interactive-fg)' }}>
            {editingSourcePath ? `Edit Subagent: ${form.name}` : 'Create New Subagent'}
          </h3>

          <div className="setting-row">
            <label>Name</label>
            <input
              type="text"
              value={form.name}
              onChange={(e) => setForm({ ...form, name: e.target.value })}
              placeholder="e.g. code-reviewer"
            />
          </div>

          <div className="setting-row">
            <label>Description</label>
            <input
              type="text"
              value={form.description}
              onChange={(e) => setForm({ ...form, description: e.target.value })}
              placeholder="One line: when should the agent reach for this subagent?"
            />
          </div>

          <div className="setting-row">
            <label>System prompt</label>
            <textarea
              value={form.systemPrompt}
              onChange={(e) => setForm({ ...form, systemPrompt: e.target.value })}
              placeholder="You are a focused code-review subagent. Read the diff and report bugs concisely..."
              style={{ minHeight: '120px', resize: 'vertical' }}
            />
          </div>

          <div className="setting-row">
            <label>Allowed tools (optional)</label>
            <input
              type="text"
              value={form.tools}
              onChange={(e) => setForm({ ...form, tools: e.target.value })}
              placeholder="e.g. read_file, search_code, git_diff (leave blank for the full toolset)"
            />
          </div>

          <div className="setting-row">
            <label>Model override (optional)</label>
            <input
              type="text"
              value={form.model}
              onChange={(e) => setForm({ ...form, model: e.target.value })}
              placeholder="Leave blank to use the active model"
            />
          </div>

          <div className="setting-row">
            <label>Provider override (optional)</label>
            <input
              type="text"
              value={form.provider}
              onChange={(e) => setForm({ ...form, provider: e.target.value })}
              placeholder="e.g. gemini, openai, anthropic — leave blank to use the active provider"
            />
          </div>

          <div className="setting-row">
            <label>Scope</label>
            <div className="pill-segmented" role="radiogroup" aria-label="Scope">
              {[
                { id: 'workspace' as const, label: 'This workspace' },
                { id: 'global' as const, label: 'Global' },
              ].map(o => (
                <button
                  key={o.id}
                  type="button"
                  role="radio"
                  aria-checked={form.scope === o.id}
                  disabled={o.id === 'workspace' && !workspacePath}
                  className={`pill-segmented-btn ${form.scope === o.id ? 'active' : ''}`}
                  onClick={() => setForm({ ...form, scope: o.id })}
                >
                  {o.label}
                </button>
              ))}
            </div>
            <p className="hint">
              Workspace agents live in <code>.agents/subagents/</code> and load only there; global agents are available everywhere.
              {!workspacePath ? ' Open a workspace to use this option.' : ''}
            </p>
          </div>

          <div style={{ display: 'flex', gap: '10px', marginTop: '16px', justifyContent: 'flex-end' }}>
            <button className="btn btn-secondary" onClick={closeForm}>Cancel</button>
            <button className="btn btn-primary" onClick={handleSave}>Save subagent</button>
          </div>
        </div>
      ) : (
        <div className="entity-list">
          {error && <div style={{ color: 'var(--danger, #ef4444)' }}>{error}</div>}
          {loading ? (
            <div style={{ textAlign: 'center', padding: '32px', color: 'var(--text-soft)' }}>Loading...</div>
          ) : (
            <>
              {subagents.map((subagent) => (
                <div key={subagent.sourcePath} className="entity-card">
                  <div className="entity-card-header">
                    <div className="entity-card-header-left">
                      <strong className="entity-card-name">{subagent.name}</strong>
                      <span className={`entity-card-badge ${isWorkspaceScoped(subagent.sourcePath) ? 'scope-workspace' : 'scope-global'}`}>
                        {isWorkspaceScoped(subagent.sourcePath) ? 'Workspace' : 'Global'}
                      </span>
                      {(subagent.provider || subagent.model) && (
                        <span className="entity-card-badge">
                          {[subagent.provider, subagent.model].filter(Boolean).join(' / ')}
                        </span>
                      )}
                    </div>
                    <div className="entity-card-header-actions">
                      <button className="btn btn-secondary" style={{ padding: '4px 8px', fontSize: '12px' }} onClick={() => handleEdit(subagent)}>Edit</button>
                      <button className="btn btn-danger" style={{ padding: '4px 8px', fontSize: '12px' }} onClick={() => handleDelete(subagent)}>Delete</button>
                    </div>
                  </div>
                  {subagent.description && <p className="entity-card-desc">"{subagent.description}"</p>}
                  {subagent.tools && <p className="entity-card-meta">Tools: {subagent.tools.join(', ')}</p>}
                </div>
              ))}
              {subagents.length === 0 && (
                <div className="entity-empty">No subagents yet. Click "+ Add Subagent" to create one.</div>
              )}
            </>
          )}
        </div>
      )}
    </section>
  )
}
