import { useCallback, useEffect, useMemo, useState } from 'react'
import { conversationPlatform } from '../platform'
import type { AgentProgress, ConversationSources } from '../types'
import { collectSessionSources } from './sessionSources'

export function shouldPollSessionSources(toolsPanelOpen: boolean, activeSurfaceId: string | null): boolean {
  return toolsPanelOpen && (activeSurfaceId === null || activeSurfaceId === 'sources')
}

/** Shared session ownership and polling for the Desktop and Web source panels. */
export function useSessionSources(
  chatId: string,
  liveProgress: AgentProgress[],
  enabled: boolean,
  options?: { alwaysLoad?: boolean; refreshKey?: string | number },
) {
  const alwaysLoad = options?.alwaysLoad ?? false
  const refreshKey = options?.refreshKey ?? ''
  const shouldLoad = enabled || alwaysLoad
  const [state, setState] = useState<{ chatId: string; value: ConversationSources | null; error: string; loading: boolean } | null>(null)
  const [attempt, setAttempt] = useState(0)
  const retry = useCallback(() => setAttempt(value => value + 1), [])
  useEffect(() => {
    if (!shouldLoad) return
    let disposed = false
    let busy = false
    setState(previous => (
      previous?.chatId === chatId
        ? { ...previous, loading: !previous.value }
        : { chatId, value: null, error: '', loading: true }
    ))
    const load = async () => {
      if (busy || document.hidden) return
      busy = true
      try {
        const value = await conversationPlatform.getConversationSources(chatId)
        if (!disposed) setState({ chatId, value, error: '', loading: false })
      } catch (error) {
        if (!disposed) setState(previous => ({ chatId, value: previous?.chatId === chatId ? previous.value : null, error: String(error), loading: false }))
      } finally { busy = false }
    }
    void load()
    if (!enabled) {
      return () => { disposed = true }
    }
    const timer = window.setInterval(() => { void load() }, 2000)
    return () => { disposed = true; window.clearInterval(timer) }
  }, [shouldLoad, enabled, chatId, attempt, refreshKey])
  const current = state?.chatId === chatId ? state : null
  const sources = useMemo(() => shouldLoad ? collectSessionSources(current?.value ?? { attachments: [], webSearchProgress: [] }, liveProgress) : [], [shouldLoad, current, liveProgress])
  return { sources, loading: shouldLoad && (!current || current.loading), error: current?.error || '', retry }
}
