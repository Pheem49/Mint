export interface SidebarProjectInfo {
  id: string
  name: string
}

export interface SortableProjectGroup {
  id: string
  name: string
  sessions: Array<{ createdAt?: string; updatedAt?: string }>
}

/**
 * Extract a normalized project identifier and display name from a workspace path.
 */
export function getProjectInfo(workspacePath?: string | null): SidebarProjectInfo | null {
  if (!workspacePath) return null
  const clean = workspacePath.replace(/[\\/]+$/, '').trim()
  if (!clean) return null
  const parts = clean.split(/[\\/]/)
  const name = parts[parts.length - 1] || clean
  return { id: clean, name }
}

/**
 * Move `projectId` to the front of `order` (MRU order).
 * Returns `order` unchanged if `projectId` is already first.
 */
export function promoteProjectToTop(order: string[], projectId: string): string[] {
  if (!projectId || order[0] === projectId) return order
  return [projectId, ...order.filter((id) => id !== projectId)]
}

function getLatestSessionTimestamp(group: SortableProjectGroup): number {
  let latest = 0
  for (const session of group.sessions) {
    const ts = Date.parse(session.updatedAt || '') || Date.parse(session.createdAt || '') || 0
    if (ts > latest) latest = ts
  }
  return latest
}

/**
 * Sort project groups by persisted MRU/custom order first, falling back to
 * most recently updated session timestamp, then alphabetically by name.
 */
export function sortProjectGroups<T extends SortableProjectGroup>(groups: T[], projectOrder: string[]): T[] {
  return [...groups].sort((a, b) => {
    const idxA = projectOrder.indexOf(a.id)
    const idxB = projectOrder.indexOf(b.id)
    if (idxA !== -1 && idxB !== -1) return idxA - idxB
    if (idxA !== -1) return -1
    if (idxB !== -1) return 1

    const timeDiff = getLatestSessionTimestamp(b) - getLatestSessionTimestamp(a)
    if (timeDiff !== 0) return timeDiff

    return a.name.localeCompare(b.name)
  })
}
