import { useSyncExternalStore } from 'react'

/**
 * The browser never says whether there is a page to go back or forward to, so
 * number every history entry and remember the newest one.
 */
const KEY = 'mintHistoryIndex'
const LATEST_KEY = 'mint:history-latest'

let index = 0
let latest = 0
let installed = false
const listeners = new Set<() => void>()

const stampOf = (state: unknown): number | null => {
  const value = state && typeof state === 'object' ? (state as Record<string, unknown>)[KEY] : null
  return typeof value === 'number' ? value : null
}
const stamped = (state: unknown, value: number) => ({ ...(state && typeof state === 'object' ? state : {}), [KEY]: value })

function moveTo(nextIndex: number, nextLatest: number) {
  if (nextIndex === index && nextLatest === latest) return
  index = nextIndex
  latest = nextLatest
  try { window.sessionStorage.setItem(LATEST_KEY, String(latest)) } catch { /* only lost on reload */ }
  // Pages push entries while React is updating; tell the title bar afterwards.
  queueMicrotask(() => listeners.forEach((listener) => listener()))
}

/** Call once at startup, before any page adds a history entry. */
export function installHistoryPosition() {
  if (installed) return
  installed = true
  const { history } = window
  const push = history.pushState.bind(history)
  const replace = history.replaceState.bind(history)

  const known = stampOf(history.state)
  index = known ?? 0
  latest = known === null ? 0 : Math.max(index, Number(window.sessionStorage.getItem(LATEST_KEY)) || 0)
  if (known === null) replace(stamped(history.state, index), '')

  history.pushState = (state, title, url) => {
    push(stamped(state, index + 1), title, url)
    moveTo(index + 1, index + 1)
  }
  history.replaceState = (state, title, url) => replace(stamped(state, index), title, url)

  window.addEventListener('popstate', () => {
    const current = stampOf(history.state)
    if (current !== null) return moveTo(current, latest)
    // Setting location.hash adds an entry without going through pushState.
    replace(stamped(history.state, index + 1), '')
    moveTo(index + 1, index + 1)
  }, true)
}

const subscribe = (listener: () => void) => {
  listeners.add(listener)
  return () => { listeners.delete(listener) }
}

export const historyPosition = () => ({ canGoBack: index > 0, canGoForward: index < latest })

export function useHistoryPosition() {
  const canGoBack = useSyncExternalStore(subscribe, () => historyPosition().canGoBack)
  const canGoForward = useSyncExternalStore(subscribe, () => historyPosition().canGoForward)
  return { canGoBack, canGoForward }
}
