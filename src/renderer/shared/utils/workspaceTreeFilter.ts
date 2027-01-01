import type { WorkspaceTreeEntry } from '../types'

export const TREE_FILTER_LIMIT = 2000

/**
 * Keep the files and folders whose path contains every typed word, with the
 * folders leading to them.
 */
export function filterWorkspaceTree(entries: WorkspaceTreeEntry[], query: string, limit = TREE_FILTER_LIMIT) {
  const words = query.trim().toLowerCase().replace(/\\/g, '/').split(/\s+/).filter(Boolean)
  const open = new Set<string>()
  let matches = 0
  let truncated = false
  const visit = (items: WorkspaceTreeEntry[]): WorkspaceTreeEntry[] => {
    const kept: WorkspaceTreeEntry[] = []
    for (const entry of items) {
      if (matches >= limit) { truncated = true; break }
      const path = entry.path.toLowerCase()
      const name = entry.name.toLowerCase()
      // One word must be in the name, or every file under a matching folder would match.
      const hit = words.every(word => path.includes(word)) && words.some(word => name.includes(word) || word.includes('/'))
      if (hit) matches++
      const children = visit(entry.children)
      if (children.length) { open.add(entry.path); kept.push({ ...entry, children }) }
      else if (hit) kept.push(entry)
    }
    return kept
  }
  return { entries: words.length ? visit(entries) : entries, open, matches, truncated }
}

export interface TreeRow {
  entry: WorkspaceTreeEntry
  level: number
  /** Set on the line under a folder that holds more than was listed. */
  hidden?: number
}

/** The visible lines of the tree, in order, so only those on screen need drawing. */
export function flattenWorkspaceTree(entries: WorkspaceTreeEntry[], expanded: ReadonlySet<string>, level = 0, rows: TreeRow[] = []): TreeRow[] {
  for (const entry of entries) {
    rows.push({ entry, level })
    if (entry.kind !== 'directory' || !expanded.has(entry.path)) continue
    flattenWorkspaceTree(entry.children, expanded, level + 1, rows)
    if (entry.hidden) rows.push({ entry, level: level + 1, hidden: entry.hidden })
  }
  return rows
}
