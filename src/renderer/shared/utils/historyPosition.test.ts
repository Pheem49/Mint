import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

/** Just enough of a browser: a list of entries and the popstate event. */
function fakeWindow(saved: Record<string, string> = {}, entries: unknown[] = [null], at = 0) {
  let onPop = () => {}
  const history = {
    get state() { return entries[at] },
    pushState(state: unknown) { entries.splice(++at, Infinity, state) },
    replaceState(state: unknown) { entries[at] = state },
  }
  return {
    history,
    sessionStorage: { getItem: (key: string) => saved[key] ?? null, setItem: (key: string, value: string) => { saved[key] = value } },
    addEventListener: (_type: string, listener: () => void) => { onPop = listener },
    go(delta: number) { at += delta; onPop() },
    openHash() { entries.splice(++at, Infinity, null); onPop() },
    entries, saved, position: () => at,
  }
}

describe('history position', () => {
  beforeEach(() => { vi.resetModules() })
  afterEach(() => { vi.unstubAllGlobals() })

  const start = async (browser: ReturnType<typeof fakeWindow>) => {
    vi.stubGlobal('window', browser)
    const module = await import('./historyPosition')
    module.installHistoryPosition()
    return module.historyPosition
  }

  it('follows pushes, back, forward and a new branch', async () => {
    const browser = fakeWindow()
    const read = await start(browser)
    expect(read()).toEqual({ canGoBack: false, canGoForward: false })
    browser.history.pushState({}); browser.history.pushState({})
    expect(read()).toEqual({ canGoBack: true, canGoForward: false })
    browser.go(-1)
    expect(read()).toEqual({ canGoBack: true, canGoForward: true })
    browser.go(-1)
    expect(read()).toEqual({ canGoBack: false, canGoForward: true })
    browser.history.pushState({})
    expect(read()).toEqual({ canGoBack: true, canGoForward: false })
  })

  it('counts pages opened through the address hash', async () => {
    const browser = fakeWindow()
    const read = await start(browser)
    browser.openHash()
    expect(read()).toEqual({ canGoBack: true, canGoForward: false })
    browser.go(-1)
    expect(read()).toEqual({ canGoBack: false, canGoForward: true })
  })

  it('keeps its place when a page replaces its state or reloads', async () => {
    const browser = fakeWindow()
    await start(browser)
    browser.history.pushState({}); browser.history.pushState({}); browser.go(-1)
    browser.history.replaceState({ page: 'chat' })
    expect(browser.history.state).toMatchObject({ page: 'chat' })
    vi.resetModules()
    const read = await start(fakeWindow(browser.saved, browser.entries, browser.position()))
    expect(read()).toEqual({ canGoBack: true, canGoForward: true })
  })
})
