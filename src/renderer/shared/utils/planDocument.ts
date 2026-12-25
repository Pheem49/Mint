export interface PlanDocument {
  title: string
  summary: string
  body: string
}

const DEFAULT_PLAN_TITLE = 'Implementation Plan'
const MAX_SUMMARY_CHARS = 220

function stripInlineMarkdown(line: string): string {
  return line
    .replace(/\[([^\]]+)\]\([^)]+\)/g, '$1')
    .replace(/`([^`]+)`/g, '$1')
    .replace(/\*\*([^*]+)\*\*/g, '$1')
    .replace(/__([^_]+)__/g, '$1')
    .replace(/\*([^*]+)\*/g, '$1')
    .replace(/_([^_]+)_/g, '$1')
    .trim()
}

/**
 * Extracts a clean document title and short summary excerpt from a Markdown
 * plan produced by any provider or CLI (`agy`, `claude`, `codex`, `opencode`)
 * without imposing a fixed template.
 */
export function extractPlanDocument(rawPlan: string): PlanDocument {
  const body = (rawPlan || '').trim()
  if (!body) {
    return { title: DEFAULT_PLAN_TITLE, summary: '', body: '' }
  }

  const lines = body.split(/\r?\n/)
  let title = DEFAULT_PLAN_TITLE
  let titleLineIndex = -1

  for (let i = 0; i < lines.length; i++) {
    const trimmed = lines[i].trim()
    if (!trimmed) continue
    const headingMatch = trimmed.match(/^#{1,3}\s+(.+)$/)
    if (headingMatch) {
      const cleaned = stripInlineMarkdown(headingMatch[1].replace(/\s*#+\s*$/, ''))
      if (cleaned) {
        title = cleaned
        titleLineIndex = i
        break
      }
    }
  }

  const summaryParts: string[] = []
  let inCodeFence = false
  for (let i = 0; i < lines.length; i++) {
    if (i === titleLineIndex) continue
    const trimmed = lines[i].trim()
    if (trimmed.startsWith('```')) {
      inCodeFence = !inCodeFence
      continue
    }
    if (inCodeFence || !trimmed) {
      if (summaryParts.length > 0 && !trimmed) break
      continue
    }
    if (/^#{1,6}\s+/.test(trimmed) || /^[-*_]{3,}$/.test(trimmed) || trimmed.startsWith('|')) {
      if (summaryParts.length > 0) break
      continue
    }
    const cleaned = stripInlineMarkdown(trimmed.replace(/^[-*+]\s+/, '').replace(/^\d+\.\s+/, '').replace(/^>\s?/, ''))
    if (!cleaned || /^\[!(NOTE|TIP|IMPORTANT|WARNING|CAUTION)\]$/i.test(cleaned)) continue
    summaryParts.push(cleaned)
    if (summaryParts.join(' ').length >= MAX_SUMMARY_CHARS) break
  }

  let summary = summaryParts.join(' ').trim()
  if (summary.length > MAX_SUMMARY_CHARS) {
    summary = `${summary.slice(0, MAX_SUMMARY_CHARS - 1).trimEnd()}…`
  }

  return { title, summary, body }
}

/**
 * Extracts `{ key, plan }` from a pending approval payload when it represents
 * an `ExitPlanMode` review (`{ token, approval: { ExitPlanMode: { plan } } }`).
 */
// eslint-disable-next-line @typescript-eslint/no-explicit-any
export function extractPendingExitPlan(pendingApproval: any): { key: string; doc: PlanDocument } | null {
  if (!pendingApproval || typeof pendingApproval !== 'object') return null
  const exitPlan = pendingApproval.approval?.ExitPlanMode
  const rawPlan =
    (typeof exitPlan?.plan === 'string' && exitPlan.plan) ||
    ((pendingApproval.action === 'exit_plan_mode' || pendingApproval.command === 'exit_plan_mode') &&
      ((typeof pendingApproval.input?.plan === 'string' && pendingApproval.input.plan) ||
        (typeof pendingApproval.details === 'string' && pendingApproval.details) ||
        (typeof pendingApproval.summary === 'string' && pendingApproval.summary))) ||
    ''
  if (!rawPlan.trim()) return null
  const doc = extractPlanDocument(rawPlan)
  if (!doc.body) return null
  const key = String(pendingApproval.token || pendingApproval.id || doc.body.slice(0, 120))
  return { key, doc }
}
