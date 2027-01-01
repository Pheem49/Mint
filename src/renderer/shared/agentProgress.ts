/**
 * shared/agentProgress.ts
 * Shared utilities for AgentProgress events — used by both Desktop and Web renderers.
 * Source of truth: import from this file, not from the per-renderer copies.
 */
import type { AgentProgress, InteractionMemory, DiffHunk, FileChange } from './types'
export type { AgentProgress, InteractionMemory }

export const EMPTY_AGENT_PROGRESS: AgentProgress[] = []
const fileChangesCache = new WeakMap<AgentProgress[], { length: number; changes: FileChange[] }>()

export function isInternalCot(text: string): boolean {
  const trimmed = text.trim()
  if (trimmed.startsWith('<think>') || trimmed.includes('</think>')) {
    return true
  }
  const lineCount = trimmed.split('\n').length
  const charCount = trimmed.length
  if (trimmed.includes('\n\n') || lineCount > 2 || charCount > 180) {
    return true
  }
  const lower = trimmed.toLowerCase()
  if (
    lower.startsWith('the user ') ||
    lower.startsWith("let's think") ||
    lower.startsWith('let me analyze') ||
    lower.startsWith('per rule') ||
    lower.startsWith('note the ') ||
    lower.includes('thinking process:')
  ) {
    return true
  }
  return false
}

/** Short inline agent notes (excluding long chain-of-thought). */
export function thoughtsFrom(progress: AgentProgress[]): string[] {
  return progress
    .filter((event) => event.type === 'Thought')
    .map((event) => (event as Extract<AgentProgress, { type: 'Thought' }>).data.thought)
    .filter((t) => Boolean(t) && !isInternalCot(t))
}

/** Extended reasoning / chain-of-thought from the model's API thinking tokens or <think> tags. */
export function extendedThoughtsFrom(progress: AgentProgress[]): string[] {
  const extended: string[] = []
  for (const event of progress) {
    if (event.type === 'ThinkingDelta') {
      if (event.data.delta?.trim()) extended.push(event.data.delta)
    } else if (event.type === 'ExtendedThinking') {
      if (!event.data.subagent && event.data.thought?.trim()) extended.push(event.data.thought)
    } else if (event.type === 'Thought' && !event.data.subagent && event.data.thought && isInternalCot(event.data.thought)) {
      extended.push(event.data.thought)
    }
  }
  return extended
}

export function trimAgentProgress(progress: AgentProgress[], maxNonThought = 20): AgentProgress[] {
  if (progress.length === 0) return progress
  const keptNonThought = new Set(
    progress
      .filter((event) => event.type !== 'Thought' && event.type !== 'ThinkingDelta' && event.type !== 'ExtendedThinking')
      .slice(-maxNonThought),
  )
  return progress.filter(
    (event) =>
      event.type === 'ToolStart' ||
      event.type === 'ToolEnd' ||
      event.type === 'ToolArtifacts' ||
      event.type === 'DeviceState' ||
      event.type === 'ToolDiscovery' ||
      event.type === 'ExecutionUpdate' ||
      event.type === 'RunCompleted' ||
      event.type === 'PlanUpdated' ||
      event.type === 'SubagentStarted' ||
      event.type === 'SubagentFinished' ||
      event.type === 'ContextCompaction' ||
      event.type === 'Thought' ||
      event.type === 'ThinkingDelta' ||
      event.type === 'ExtendedThinking' ||
      keptNonThought.has(event),
  )
}

/** Fold live reasoning deltas into one replaceable record per model step. */
export function reduceLiveAgentProgress(
  current: AgentProgress[],
  event: AgentProgress,
): AgentProgress[] {
  if (event.type === 'DeviceState' && event.data.update.state !== 'accepted') {
    const index = current.findIndex(item => item.type === 'DeviceState' && item.data.callId === event.data.callId && item.data.update.state !== 'accepted')
    if (index >= 0) { const next=current.slice(); next[index]=event; return next }
  }
  if (event.type === 'ToolDiscovery') {
    const index=current.findIndex(item=>item.type==='ToolDiscovery' && item.data.server===event.data.server && item.data.tool===event.data.tool)
    if(index>=0) {const next=current.slice(); next[index]=event;return next}
  }
  if (event.type === 'ToolProgress') {
    const index = current.findIndex(item => item.type === 'ToolProgress' && item.data.callId === event.data.callId)
    if (index >= 0) { const next = current.slice(); next[index] = event; return next }
  }
  if (event.type === 'PlanUpdated') {
    const index = current.findIndex(item => item.type === 'PlanUpdated')
    if (index >= 0) { const next = current.slice(); next[index] = event; return next }
  }

  if (event.type === 'ThinkingDelta') {
    const scope = event.data.subagent ?? null
    const index = current.findIndex(
      (item) =>
        item.type === 'ThinkingDelta' &&
        item.data.id === event.data.id &&
        (item.data.subagent ?? null) === scope,
    )
    if (index < 0) return trimAgentProgress([...current, event])
    const next = current.slice()
    const previous = next[index] as Extract<AgentProgress, { type: 'ThinkingDelta' }>
    next[index] = {
      type: 'ThinkingDelta',
      data: {
        id: event.data.id,
        delta: `${previous.data.delta}${event.data.delta}`,
        elapsed_ms: event.data.elapsed_ms,
        ...(event.data.subagent || previous.data.subagent
          ? { subagent: event.data.subagent ?? previous.data.subagent }
          : {}),
      },
    }
    return next
  }

  if (event.type === 'ExtendedThinking' && event.data.id) {
    const scope = event.data.subagent ?? null
    const index = current.findIndex(
      (item) =>
        item.type === 'ThinkingDelta' &&
        item.data.id === event.data.id &&
        (item.data.subagent ?? null) === scope,
    )
    if (index >= 0) {
      const next = current.slice()
      next[index] = event
      return trimAgentProgress(next)
    }
  }
  return trimAgentProgress([...current, event])
}

export function reduceLiveAgentProgressBatch(
  current: AgentProgress[],
  events: AgentProgress[],
): AgentProgress[] {
  return events.reduce(reduceLiveAgentProgress, current)
}

/** Remove transport-only deltas before activity is stored in conversation history. */
export function compactAgentProgressForPersistence(progress: AgentProgress[]): AgentProgress[] {
  const completedIds = new Set(
    progress
      .filter((event): event is Extract<AgentProgress, { type: 'ExtendedThinking' }> => event.type === 'ExtendedThinking')
      .map((event) => event.data.id)
      .filter((id): id is string => Boolean(id)),
  )
  const result: AgentProgress[] = []
  const interrupted = new Map<string, Extract<AgentProgress, { type: 'ThinkingDelta' }>>()
  const latestProgress = new Map<string, AgentProgress>()
  for (const event of progress) {
    if (event.type === 'ToolProgress') latestProgress.set(event.data.callId, event)
    if (event.type === 'DeviceState' && event.data.update.state !== 'accepted') latestProgress.set(`device:${event.data.callId}`,event)
    if (event.type === 'PlanUpdated') latestProgress.set('plan:active', event)
  }
  for (const event of progress) {
    if (event.type === 'ToolProgress' && latestProgress.get(event.data.callId) !== event) continue
    if(event.type==='DeviceState' && event.data.update.state!=='accepted' && latestProgress.get(`device:${event.data.callId}`)!==event) continue
    if (event.type === 'PlanUpdated' && latestProgress.get('plan:active') !== event) continue
    if (event.type === 'ThinkingDelta') {
      if (!completedIds.has(event.data.id)) {
        const previous = interrupted.get(event.data.id)
        interrupted.set(event.data.id, previous
          ? {
              type: 'ThinkingDelta',
              data: {
                id: event.data.id,
                delta: `${previous.data.delta}${event.data.delta}`,
                elapsed_ms: event.data.elapsed_ms,
              },
            }
          : event)
      }
      continue
    }
    result.push(event)
  }
  for (const event of interrupted.values()) {
    result.push({
      type: 'ExtendedThinking',
      data: {
        id: event.data.id,
        thought: event.data.delta,
        elapsed_ms: event.data.elapsed_ms,
      },
    })
  }
  return result
}

export function hasAgentToolActivity(progress: AgentProgress[]): boolean {
  return progress.some(
    (event) =>
      event.type === 'ToolStart' ||
      event.type === 'ToolEnd' ||
      event.type === 'SubagentStarted' ||
      event.type === 'SubagentFinished',
  )
}

export function hasAgentDrawerActivity(progress: AgentProgress[]): boolean {
  return progress.some(
    (event) =>
      event.type === 'ToolStart' ||
      event.type === 'ToolEnd' ||
      event.type === 'ToolArtifacts' ||
      event.type === 'DeviceState' ||
      event.type === 'ToolDiscovery' ||
      event.type === 'PlanUpdated' ||
      event.type === 'SubagentStarted' ||
      event.type === 'SubagentFinished' ||
      event.type === 'RunCompleted' ||
      event.type === 'ContextCompaction',
  )
}

/** Keeps snapshots already held, except those of `unfinished` turns: they were
 *  taken mid-turn, so the saved activity replaces them. */
export function mergeActivitySnapshots(
  current: Record<string, AgentProgress[]>,
  interactions: InteractionMemory[],
  unfinished: ReadonlySet<number> = new Set(),
): Record<string, AgentProgress[]> {
  const merged = { ...current }
  for (const interaction of interactions) {
    const key = String(interaction.id)
    if (interaction.agentActivity?.length && (!merged[key] || unfinished.has(interaction.id))) {
      merged[key] = interaction.agentActivity
    }
  }
  return merged
}

export function parseAgentActivity(value: unknown): AgentProgress[] | undefined {
  if (!Array.isArray(value)) return undefined
  return value as AgentProgress[]
}

export function parseFileChangesFromProgress(progress: AgentProgress[]): FileChange[] {
  const cached = fileChangesCache.get(progress)
  if (cached?.length === progress.length) return cached.changes
  const changes = deriveFileChangesFromProgress(progress)
  fileChangesCache.set(progress, { length: progress.length, changes })
  return changes
}

function deriveFileChangesFromProgress(progress: AgentProgress[]): FileChange[] {
  const changes = new Map<string, FileChange>()
  let activeEdit: { action: string; path: string; created: boolean; additions: number; deletions: number; hunks: DiffHunk[] } | null = null

  const recordChange = (
    path: string,
    isCreated: boolean,
    additions: number,
    deletions: number,
    hunks: DiffHunk[]
  ) => {
    const existing = changes.get(path)
    if (existing) {
      existing.additions += additions
      existing.deletions += deletions
      existing.hunks.push(...hunks)
      if (isCreated) existing.created = true
    } else {
      changes.set(path, {
        path,
        created: isCreated,
        additions,
        deletions,
        hunks: [...hunks]
      })
    }
  }

  for (const event of progress || []) {
    if (event.type === 'ToolStart') {
      if (event.data.action === 'apply_patch') {
        const patch = (event.data.input as any)?.patch
        if (patch && typeof patch.path === 'string') {
          let additions = 0
          let deletions = 0
          const hunksList: DiffHunk[] = []
          const hunks = patch.hunks
          let isAllNew = false
          if (Array.isArray(hunks)) {
            isAllNew = hunks.length > 0 && hunks.every((h: any) => !h?.oldText && Boolean(h?.newText))
            for (const hunk of hunks) {
              const oldText = hunk?.oldText || ''
              const newText = hunk?.newText || ''
              const oldLines = oldText ? oldText.split('\n').length : 0
              const newLines = newText ? newText.split('\n').length : 0
              deletions += oldLines
              additions += newLines
              hunksList.push({ oldText, newText })
            }
          }
          activeEdit = {
            action: 'apply_patch',
            path: patch.path,
            created: isAllNew && deletions === 0,
            additions,
            deletions,
            hunks: hunksList
          }
        }
      } else if (event.data.action === 'write_file' || event.data.action === 'note_write') {
        const input = (event.data.input as any) || {}
        let path = input.path || input.Path || input.name || input.title || input.filePath || ''
        if (event.data.action === 'note_write' && path && !path.includes('/') && !path.startsWith('.config/')) {
          path = `.config/mint/notes/${path}`
        }
        const fileContent = input.fileContent ?? input.file_content ?? input.Content ?? input.content ?? input.body ?? input.text ?? ''
        if (typeof path === 'string' && path.trim()) {
          const additions = fileContent ? fileContent.split('\n').length : 0
          activeEdit = {
            action: event.data.action,
            path: path.trim(),
            created: true,
            additions,
            deletions: 0,
            hunks: [{ oldText: '', newText: fileContent }]
          }
        }
      } else if (event.data.action === 'edit_file') {
        const input = (event.data.input as any) || {}
        const path = input.Path || input.path || input.filePath || ''
        const target = input.Target ?? input.target ?? ''
        const replacement = input.Replacement ?? input.replacement ?? ''
        if (typeof path === 'string' && path.trim()) {
          const deletions = target ? target.split('\n').length : 0
          const additions = replacement ? replacement.split('\n').length : 0
          activeEdit = {
            action: 'edit_file',
            path: path.trim(),
            created: false,
            additions,
            deletions,
            hunks: [{ oldText: target, newText: replacement }]
          }
        }
      } else {
        activeEdit = null
      }
    } else if (event.type === 'ToolEnd') {
      if (activeEdit && (event.data.action === 'apply_patch' || event.data.action === 'write_file' || event.data.action === 'note_write' || event.data.action === 'edit_file')) {
        const isError = typeof event.data.result === 'string' && (event.data.result.startsWith('Error:') || event.data.result.startsWith('Failed:'))
        if (!isError) {
          // Enrich activeEdit from ToolEnd input when ToolStart omitted diff hunks (e.g. agy CLI bridge)
          const endInput = (event.data.input as any) || {}
          if (Array.isArray(endInput.hunks) && endInput.hunks.length > 0) {
            const parsedHunks = endInput.hunks.map((h: any) => ({
              oldText: typeof h?.oldText === 'string' ? h.oldText : typeof h?.old_text === 'string' ? h.old_text : '',
              newText: typeof h?.newText === 'string' ? h.newText : typeof h?.new_text === 'string' ? h.new_text : '',
            }))
            activeEdit.hunks = parsedHunks
            activeEdit.additions = parsedHunks.reduce((sum: number, h: { newText: string }) => sum + (h.newText ? h.newText.split('\n').length : 0), 0)
            activeEdit.deletions = parsedHunks.reduce((sum: number, h: { oldText: string }) => sum + (h.oldText ? h.oldText.split('\n').length : 0), 0)
          } else if (typeof endInput.fileContent === 'string' && endInput.fileContent && activeEdit.additions === 0) {
            activeEdit.additions = endInput.fileContent.split('\n').length
            activeEdit.hunks = [{ oldText: '', newText: endInput.fileContent }]
          }
          const lineMatch = typeof event.data.result === 'string' && event.data.result.match(/\+(\d+)\/-(\d+) lines/)
          if (lineMatch) {
            const add = parseInt(lineMatch[1], 10)
            const del = parseInt(lineMatch[2], 10)
            if (!isNaN(add) && !isNaN(del)) {
              activeEdit.additions = add
              activeEdit.deletions = del
            }
          }
          try {
            const applied = JSON.parse(event.data.result)
            if (Array.isArray(applied) && applied.length > 0) {
              for (const item of applied) {
                const path = item?.path || activeEdit.path
                const isCreated = typeof item?.created === 'boolean' ? item.created : activeEdit.created
                recordChange(path, isCreated, activeEdit.additions, activeEdit.deletions, activeEdit.hunks)
              }
            } else {
              recordChange(activeEdit.path, activeEdit.created, activeEdit.additions, activeEdit.deletions, activeEdit.hunks)
            }
          } catch {
            recordChange(activeEdit.path, activeEdit.created, activeEdit.additions, activeEdit.deletions, activeEdit.hunks)
          }
        }
      }
      activeEdit = null
    }
  }

  return Array.from(changes.values())
}

/**
 * Combine file changes from multiple agent turns into one conversation-level
 * review. Keeping this fold next to the parser means every surface (chat,
 * desktop review, and future exports) gets the same aggregation semantics.
 */
export function mergeFileChanges(changeGroups: FileChange[][]): FileChange[] {
  const merged = new Map<string, FileChange>()

  for (const changes of changeGroups) {
    for (const change of changes) {
      const existing = merged.get(change.path)
      if (!existing) {
        merged.set(change.path, {
          path: change.path,
          created: change.created,
          additions: change.additions,
          deletions: change.deletions,
          hunks: [...change.hunks],
        })
        continue
      }

      existing.created = existing.created || change.created
      existing.additions += change.additions
      existing.deletions += change.deletions
      existing.hunks.push(...change.hunks)
    }
  }

  return Array.from(merged.values())
}

/** Closes tools and subagents a stopped turn never finished, so they do not keep spinning. */
export function settleStoppedProgress(progress: AgentProgress[]): AgentProgress[] {
  type ToolData = Extract<AgentProgress, { type: 'ToolStart' }>['data']
  const openTools: ToolData[] = []
  const openSubagents = new Map<string, string | undefined>()
  const sameCall = (a: ToolData, b: ToolData) => a.callId && b.callId
    ? a.callId === b.callId
    : a.action === b.action && a.subagent === b.subagent
  for (const event of progress) {
    if (event.type === 'ToolStart') openTools.push(event.data)
    else if (event.type === 'ToolEnd') {
      const index = openTools.findIndex(tool => sameCall(tool, event.data))
      if (index >= 0) openTools.splice(index, 1)
    } else if (event.type === 'SubagentStarted' && !event.data.background) {
      openSubagents.set(event.data.subagent, event.data.subagentId ?? event.data.subagent_id)
    } else if (event.type === 'SubagentFinished') openSubagents.delete(event.data.subagent)
  }
  if (openTools.length === 0 && openSubagents.size === 0) return progress
  return [
    ...progress,
    ...openTools.map((tool): AgentProgress => ({
      type: 'ToolEnd', data: { ...tool, result: 'Interrupted before a result was recorded.', status: 'cancelled' },
    })),
    ...Array.from(openSubagents, ([subagent, subagentId]): AgentProgress => ({
      type: 'SubagentFinished', data: { subagent, subagentId, status: 'cancelled', steps: 0 },
    })),
  ]
}
