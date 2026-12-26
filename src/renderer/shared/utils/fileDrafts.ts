import { useSyncExternalStore } from 'react'

export interface FileDraft {
  content: string
  /** Text on disk when the edit began; null when the file was never read. */
  baseline: string | null
}

// Kept outside the viewer, so edits survive switching files, tabs and views.
let drafts: ReadonlyMap<string, FileDraft> = new Map()
const listeners = new Set<() => void>()
const subscribe = (listener: () => void) => { listeners.add(listener); return () => { listeners.delete(listener) } }

const clean = (path: string) => path.replace(/\\/g, '/').replace(/\/+$/, '')

/** The same file gets the same key whether its path is absolute or inside `root`. */
export function draftKey(root: string | undefined, path: string): string {
  const base = clean(root || '')
  const file = clean(path)
  return `${base}\n${base && file.startsWith(`${base}/`) ? file.slice(base.length + 1) : file}`
}

/** Text boxes only know `\n`, so files that differ in line endings alone are equal. */
export const sameText = (a: string, b: string) => a === b || a.replace(/\r\n/g, '\n') === b.replace(/\r\n/g, '\n')

export const getFileDraft = (key: string) => drafts.get(key)

export function setFileDraft(key: string, draft: FileDraft | null) {
  const next = new Map(drafts)
  if (draft && (draft.baseline === null || !sameText(draft.content, draft.baseline))) next.set(key, draft)
  else if (!next.delete(key)) return
  drafts = next
  listeners.forEach(listener => listener())
}

export function useFileDrafts() {
  return useSyncExternalStore(subscribe, () => drafts, () => drafts)
}

// A browser tab can be closed by accident; the desktop window only hides.
export function warnAboutDraftsOnUnload() {
  window.addEventListener('beforeunload', event => { if (drafts.size) event.preventDefault() })
}
