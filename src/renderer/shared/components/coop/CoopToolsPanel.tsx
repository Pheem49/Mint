import '../../../src/css/tool-surfaces.css'
import React, { Suspense, lazy, useEffect, useMemo, useRef, useState } from 'react'
import { Gauge, Layers, SlidersHorizontal, Users } from 'lucide-react'
import type {
  CoopAgent,
  CoopAgentDraft,
  CoopDelegationTask,
  CoopRoom,
  CoopRoomDraft,
} from '../../coop/types'
import { CoopRoomSettingsPane, CoopTeamTasksPane } from './CoopInspector'

const UsageDashboard = lazy(() => import('../usage/UsageDashboard'))

export type CoopToolKind = 'team' | 'settings' | 'usage'

export interface CoopToolTab {
  id: CoopToolKind
  kind: CoopToolKind
  title: string
}

export const COOP_TOOL_CATALOG: Record<CoopToolKind, { title: string; subtitle: string }> = {
  team: { title: 'Team & Tasks', subtitle: 'Members & delegated tasks' },
  settings: { title: 'Room Settings', subtitle: 'Channel name, routing & members' },
  usage: { title: 'Usage Analytics', subtitle: 'Usage & quota analytics' },
}

export function createCoopToolTab(kind: CoopToolKind): CoopToolTab {
  return { id: kind, kind, title: COOP_TOOL_CATALOG[kind].title }
}

interface CoopToolsPanelProps {
  open: boolean
  room: CoopRoom | null
  tabs: CoopToolTab[]
  activeTabId: CoopToolKind | null
  panelWidth: number
  agents: CoopAgent[]
  delegations: CoopDelegationTask[]
  settingsConfig: any
  availableProviders: string[]
  activeProvider?: string
  recentWorkspacePaths?: string[]
  onBrowseWorkspace?: () => Promise<string | null>
  onSelectTab: (id: CoopToolKind) => void
  onOpenTool: (kind: CoopToolKind) => void
  onCloseTab: (id: CoopToolKind) => void
  onCloseOtherTabs: (id: CoopToolKind) => void
  onCloseAllTabs: () => void
  onClosePanel: () => void
  onResizePanel: (width: number) => void
  onUpdateSettings?: (config: any) => void
  onMentionAgent: (handle: string) => void
  onOpenDm: (agentId: string) => void
  onEditAgent: (agent: CoopAgent) => void
  onDeleteAgent: (agentId: string) => Promise<void>
  onSaveAgent: (draft: CoopAgentDraft) => Promise<void>
  onSaveRoom: (draft: CoopRoomDraft) => Promise<void>
  onDeleteRoom: (roomId: string) => Promise<void>
}

function toolIcon(kind: CoopToolKind, size = 13) {
  if (kind === 'team') return <Users size={size} aria-hidden="true" />
  if (kind === 'settings') return <SlidersHorizontal size={size} aria-hidden="true" />
  return <Gauge size={size} aria-hidden="true" />
}

/**
 * Co-op-scoped Tools Panel modeled after the main Chat ToolSurfacePage.
 * Keeps its own tab stack (`Team & Tasks`, `Room Settings`, `Usage Analytics`)
 * isolated from Chat's global tools panel.
 */
export default function CoopToolsPanel({
  open,
  room,
  tabs,
  activeTabId,
  panelWidth,
  agents,
  delegations,
  settingsConfig,
  availableProviders,
  activeProvider,
  recentWorkspacePaths,
  onBrowseWorkspace,
  onSelectTab,
  onOpenTool,
  onCloseTab,
  onCloseOtherTabs,
  onCloseAllTabs,
  onClosePanel,
  onResizePanel,
  onUpdateSettings,
  onMentionAgent,
  onOpenDm,
  onEditAgent,
  onDeleteAgent,
  onSaveAgent,
  onSaveRoom,
  onDeleteRoom,
}: CoopToolsPanelProps) {
  const isChannel = room?.kind === 'channel'
  const visibleTabs = useMemo(
    () =>
      tabs.filter((tab) => {
        if (tab.kind === 'settings' && !isChannel) return false
        if ((tab.kind === 'team' || tab.kind === 'settings') && !room) return false
        return true
      }),
    [tabs, isChannel, room],
  )
  const active =
    visibleTabs.find((tab) => tab.id === activeTabId) ?? visibleTabs[0] ?? null

  const [switcherOpen, setSwitcherOpen] = useState(false)
  const [tabsSwitcherOpen, setTabsSwitcherOpen] = useState(false)
  const [tabMenuState, setTabMenuState] = useState<{
    id: CoopToolKind
    x: number
    y: number
  } | null>(null)
  const [isMaximized, setIsMaximized] = useState(false)
  const [isResizing, setIsResizing] = useState(false)

  const panelRef = useRef<HTMLElement>(null)
  const newTabWrapRef = useRef<HTMLDivElement>(null)
  const tabsSwitcherWrapRef = useRef<HTMLDivElement>(null)
  const resizeCleanupRef = useRef<(() => void) | null>(null)

  useEffect(() => {
    if (!switcherOpen) return
    const onPointerDown = (e: MouseEvent) => {
      const target = e.target as HTMLElement | null
      if (target && !target.closest('.coop-tools-panel .tool-surface-new-tab-wrap')) {
        setSwitcherOpen(false)
      }
    }
    window.addEventListener('mousedown', onPointerDown)
    return () => window.removeEventListener('mousedown', onPointerDown)
  }, [switcherOpen])

  useEffect(() => {
    if (!tabsSwitcherOpen) return
    const onPointerDown = (e: MouseEvent) => {
      const target = e.target as HTMLElement | null
      if (target && !target.closest('.coop-tools-panel .tool-surface-tabs-switcher-wrap')) {
        setTabsSwitcherOpen(false)
      }
    }
    window.addEventListener('mousedown', onPointerDown)
    return () => window.removeEventListener('mousedown', onPointerDown)
  }, [tabsSwitcherOpen])

  useEffect(() => {
    if (!tabMenuState) return
    const onPointerDown = (e: MouseEvent) => {
      const target = e.target as HTMLElement | null
      if (target && !target.closest('.coop-tools-panel .tool-surface-tab-menu')) {
        setTabMenuState(null)
      }
    }
    window.addEventListener('mousedown', onPointerDown)
    return () => window.removeEventListener('mousedown', onPointerDown)
  }, [tabMenuState])

  useEffect(() => {
    if (!open) return
    const handleKeyDown = (event: KeyboardEvent) => {
      if (event.defaultPrevented) return
      if (event.key === 'Escape') {
        if (!panelRef.current?.contains(event.target as Node) && !isMaximized) return
        event.preventDefault()
        if (tabsSwitcherOpen) {
          setTabsSwitcherOpen(false)
        } else if (switcherOpen) {
          setSwitcherOpen(false)
        } else if (tabMenuState) {
          setTabMenuState(null)
        } else if (isMaximized) {
          setIsMaximized(false)
        } else {
          onClosePanel()
        }
        return
      }

      if (visibleTabs.length > 1) {
        const isPrev =
          (event.altKey && event.key === '[') || (event.ctrlKey && event.key === 'PageUp')
        const isNext =
          (event.altKey && event.key === ']') || (event.ctrlKey && event.key === 'PageDown')
        if (isPrev || isNext) {
          const activeEl = document.activeElement
          if (panelRef.current?.contains(activeEl)) {
            event.preventDefault()
            const currentIndex = visibleTabs.findIndex((t) => t.id === (active?.id ?? ''))
            if (currentIndex !== -1) {
              const targetIndex = isNext
                ? (currentIndex + 1) % visibleTabs.length
                : (currentIndex - 1 + visibleTabs.length) % visibleTabs.length
              onSelectTab(visibleTabs[targetIndex].id)
            }
          }
        }
      }
    }
    document.addEventListener('keydown', handleKeyDown)
    return () => document.removeEventListener('keydown', handleKeyDown)
  }, [
    open,
    isMaximized,
    tabsSwitcherOpen,
    switcherOpen,
    tabMenuState,
    visibleTabs,
    active?.id,
    onClosePanel,
    onSelectTab,
  ])

  useEffect(() => {
    return () => {
      resizeCleanupRef.current?.()
    }
  }, [])

  if (!open) return null

  const availableTools: Array<{
    kind: CoopToolKind
    label: string
    title: string
    className: string
  }> = [
    ...(room
      ? [
          {
            kind: 'team' as const,
            label: 'Team & Tasks',
            title: COOP_TOOL_CATALOG.team.subtitle,
            className: 'is-background',
          },
        ]
      : []),
    ...(room && isChannel
      ? [
          {
            kind: 'settings' as const,
            label: 'Room Settings',
            title: COOP_TOOL_CATALOG.settings.subtitle,
            className: 'is-mods',
          },
        ]
      : []),
    {
      kind: 'usage',
      label: 'Usage Analytics',
      title: COOP_TOOL_CATALOG.usage.subtitle,
      className: 'is-usage',
    },
  ]

  const handlePanelResizeStart = (event: React.MouseEvent<HTMLDivElement>) => {
    if (event.button !== 0 || isMaximized) return
    event.preventDefault()
    event.stopPropagation()

    const startX = event.clientX
    const startWidth =
      panelWidth || panelRef.current?.getBoundingClientRect().width || 360
    const prevCursor = document.body.style.cursor
    const prevUserSelect = document.body.style.userSelect

    document.body.style.cursor = 'col-resize'
    document.body.style.userSelect = 'none'
    document.body.classList.add('is-tool-resizing')
    setIsResizing(true)

    let frameId: number | null = null
    let latestWidth = startWidth

    const onMove = (moveEvent: MouseEvent) => {
      const deltaX = startX - moveEvent.clientX
      const maxWidth = Math.min(820, window.innerWidth - 320)
      latestWidth = Math.max(280, Math.min(maxWidth, startWidth + deltaX))

      if (panelRef.current) {
        panelRef.current.style.setProperty('--coop-tools-width', `${Math.round(latestWidth)}px`)
      }

      if (frameId == null) {
        frameId = requestAnimationFrame(() => {
          frameId = null
          onResizePanel(Math.round(latestWidth))
        })
      }
    }

    const onUp = () => {
      if (frameId != null) {
        cancelAnimationFrame(frameId)
        frameId = null
      }
      window.removeEventListener('mousemove', onMove)
      window.removeEventListener('mouseup', onUp)
      document.body.style.cursor = prevCursor
      document.body.style.userSelect = prevUserSelect
      document.body.classList.remove('is-tool-resizing')
      if (panelRef.current) {
        panelRef.current.style.removeProperty('--coop-tools-width')
      }
      resizeCleanupRef.current = null
      setIsResizing(false)
      onResizePanel(Math.round(latestWidth))
    }

    resizeCleanupRef.current = () => {
      window.removeEventListener('mousemove', onMove)
      window.removeEventListener('mouseup', onUp)
      document.body.style.cursor = prevCursor
      document.body.style.userSelect = prevUserSelect
      document.body.classList.remove('is-tool-resizing')
    }

    window.addEventListener('mousemove', onMove)
    window.addEventListener('mouseup', onUp)
  }

  const renderLauncher = (className = '') => (
    <div
      className={`tool-surface-launcher ${className}`.trim()}
      role="menu"
      aria-label="Open a Co-op tool"
    >
      {availableTools.map((item) => (
        <button
          type="button"
          role="menuitem"
          className="tool-surface-launcher-item"
          key={item.kind}
          title={item.title}
          onClick={() => {
            onOpenTool(item.kind)
            setSwitcherOpen(false)
          }}
        >
          <span className={`tool-surface-menu-icon ${item.className}`} aria-hidden="true">
            {toolIcon(item.kind, 15)}
          </span>
          <span className="tool-surface-menu-copy">
            <span className="tool-surface-menu-label">{item.label}</span>
          </span>
        </button>
      ))}
    </div>
  )

  return (
    <aside
      ref={panelRef}
      className={`tool-surface-page coop-tools-panel${isResizing ? ' is-resizing' : ''}${isMaximized ? ' is-maximized' : ''}`}
      style={{ '--coop-tools-width': `${panelWidth}px` } as React.CSSProperties}
      aria-label="Co-op Tools"
    >
      {!isMaximized && (
        <div
          className={`tool-surface-resize-handle${isResizing ? ' is-resizing' : ''}`}
          onMouseDown={handlePanelResizeStart}
          title="Drag to resize Co-op tools panel"
          aria-hidden="true"
        />
      )}

      {!active ? (
        <header className="tool-surface-launcher-header">
          <span>Co-op Tools</span>
          <button
            type="button"
            onClick={onClosePanel}
            aria-label="Close Co-op tools panel"
            title="Close"
          >
            <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
              <path d="M18 6 6 18M6 6l12 12" />
            </svg>
          </button>
        </header>
      ) : (
        <header className="tool-surface-tabs" role="tablist" aria-label="Co-op tool tabs">
          <div className="tool-surface-tab-strip-wrap">
            <div className="tool-surface-tab-list">
              {visibleTabs.map((tab) => {
                const isActive = tab.id === active.id
                return (
                  <div
                    key={tab.id}
                    className={`tool-surface-tab ${isActive ? 'is-active' : ''}`}
                    onContextMenu={(e) => {
                      e.preventDefault()
                      setTabMenuState({
                        id: tab.id,
                        x: Math.min(e.clientX, window.innerWidth - 190),
                        y: Math.min(e.clientY, window.innerHeight - 160),
                      })
                    }}
                  >
                    <button
                      type="button"
                      role="tab"
                      aria-selected={isActive}
                      className="tool-surface-tab-btn"
                      onClick={() => onSelectTab(tab.id)}
                      title={tab.title}
                    >
                      <span className="tool-surface-tab-icon" aria-hidden="true">
                        {toolIcon(tab.kind)}
                      </span>
                      <span className="tool-surface-tab-title">{tab.title}</span>
                    </button>
                    <button
                      type="button"
                      className="tool-surface-tab-close"
                      onClick={() => onCloseTab(tab.id)}
                      aria-label={`Close ${tab.title}`}
                      title="Close"
                    >
                      ×
                    </button>
                  </div>
                )
              })}
            </div>
          </div>

          <div className="tool-surface-new-tab-wrap" ref={newTabWrapRef}>
            <button
              type="button"
              className={`tool-surface-new-tab-btn ${switcherOpen ? 'is-active' : ''}`}
              onClick={() => setSwitcherOpen((prev) => !prev)}
              title="Open Co-op tool"
              aria-label="Open Co-op tool"
              aria-haspopup="menu"
              aria-expanded={switcherOpen}
            >
              <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.2" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
                <path d="M12 5v14M5 12h14" />
              </svg>
            </button>
            {switcherOpen && (
              <div className="tool-surface-switch-menu is-align-right" aria-label="Co-op tool menu">
                <div className="tool-surface-menu-heading">CO-OP TOOLS</div>
                {renderLauncher('is-switch-menu')}
              </div>
            )}
          </div>

          {visibleTabs.length > 0 && (
            <div className="tool-surface-tabs-switcher-wrap" ref={tabsSwitcherWrapRef}>
              <button
                type="button"
                className={`tool-surface-tabs-switcher-btn ${tabsSwitcherOpen ? 'is-active' : ''}`}
                onClick={(e) => {
                  e.stopPropagation()
                  setTabsSwitcherOpen((prev) => !prev)
                }}
                title={`Open tabs (${visibleTabs.length})`}
                aria-label={`Open tabs (${visibleTabs.length})`}
                aria-haspopup="menu"
                aria-expanded={tabsSwitcherOpen}
              >
                <Layers size={13} strokeWidth={2.2} aria-hidden="true" />
                <span className="tool-surface-tabs-badge">{visibleTabs.length}</span>
              </button>
              {tabsSwitcherOpen && (
                <div
                  className="tool-surface-tabs-dropdown-menu is-align-right"
                  aria-label="Open tabs list"
                  role="menu"
                >
                  <div className="tool-surface-tabs-dropdown-header">
                    <span>Open Tabs ({visibleTabs.length})</span>
                    <span className="tool-surface-tabs-dropdown-hint">Alt+[ / Alt+]</span>
                  </div>
                  <div className="tool-surface-tabs-dropdown-list">
                    {visibleTabs.map((tab) => {
                      const isActive = tab.id === active.id
                      return (
                        <div
                          key={tab.id}
                          className={`tool-surface-tabs-dropdown-item ${isActive ? 'is-active' : ''}`}
                          onClick={() => {
                            onSelectTab(tab.id)
                            setTabsSwitcherOpen(false)
                          }}
                          role="menuitem"
                          tabIndex={0}
                          onKeyDown={(e) => {
                            if (e.key === 'Enter' || e.key === ' ') {
                              e.preventDefault()
                              onSelectTab(tab.id)
                              setTabsSwitcherOpen(false)
                            }
                          }}
                        >
                          <span className="tool-surface-tab-icon tool-surface-tabs-dropdown-item-icon" aria-hidden="true">
                            {toolIcon(tab.kind)}
                          </span>
                          <span className="tool-surface-tabs-dropdown-item-title" title={tab.title}>
                            {tab.title}
                          </span>
                          <button
                            type="button"
                            className="tool-surface-tabs-dropdown-item-close"
                            onClick={(e) => {
                              e.stopPropagation()
                              onCloseTab(tab.id)
                            }}
                            title={`Close ${tab.title}`}
                            aria-label={`Close ${tab.title}`}
                          >
                            ×
                          </button>
                        </div>
                      )
                    })}
                  </div>
                  <div className="tool-surface-tabs-dropdown-footer">
                    <button
                      type="button"
                      className="tool-surface-tabs-dropdown-footer-btn"
                      onClick={() => {
                        onCloseAllTabs()
                        setTabsSwitcherOpen(false)
                      }}
                    >
                      Close all tabs
                    </button>
                  </div>
                </div>
              )}
            </div>
          )}

          <div className="tool-surface-header-right">
            <div className="tool-surface-header-actions">
              <button
                type="button"
                className={`tool-surface-action-btn ${isMaximized ? 'is-active' : ''}`}
                onClick={() => setIsMaximized((prev) => !prev)}
                title={isMaximized ? 'Restore side split' : 'Maximize tools'}
                aria-label={isMaximized ? 'Restore side split' : 'Maximize tools'}
              >
                {isMaximized ? (
                  <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
                    <path d="M8 3v3a2 2 0 0 1-2 2H3m18 0h-3a2 2 0 0 1-2-2V3m0 18v-3a2 2 0 0 1 2-2h3M3 16h3a2 2 0 0 1 2 2v3" />
                  </svg>
                ) : (
                  <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
                    <path d="M15 3h6v6M9 21H3v-6M21 3l-7 7M3 21l7-7" />
                  </svg>
                )}
              </button>
              <button
                type="button"
                className="tool-surface-action-btn is-close"
                onClick={onClosePanel}
                title="Close Co-op tools panel"
                aria-label="Close Co-op tools panel"
              >
                <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
                  <path d="M18 6 6 18M6 6l12 12" />
                </svg>
              </button>
            </div>
          </div>

          {tabMenuState && (
            <div
              className="tool-surface-tab-menu is-floating"
              style={{
                position: 'fixed',
                top: `${tabMenuState.y}px`,
                left: `${tabMenuState.x}px`,
                zIndex: 1000,
              }}
              role="menu"
            >
              <button
                type="button"
                role="menuitem"
                onClick={() => {
                  onCloseOtherTabs(tabMenuState.id)
                  setTabMenuState(null)
                }}
              >
                Close other tabs
              </button>
              <button
                type="button"
                role="menuitem"
                onClick={() => {
                  onCloseTab(tabMenuState.id)
                  setTabMenuState(null)
                }}
              >
                Close tab
              </button>
              <hr />
              <button
                type="button"
                role="menuitem"
                className="is-destructive"
                onClick={() => {
                  onCloseAllTabs()
                  setTabMenuState(null)
                }}
              >
                Close all tabs
              </button>
            </div>
          )}
        </header>
      )}

      <div className={`tool-surface-content${active ? '' : ' is-launcher'}`}>
        {!active && renderLauncher()}
        {active?.kind === 'team' && room && (
          <div className="tool-surface-panel-host coop-tools-pane-host">
            <CoopTeamTasksPane
              room={room}
              agents={agents}
              delegations={delegations}
              settingsConfig={settingsConfig}
              activeProvider={activeProvider}
              availableProviders={availableProviders}
              onUpdateSettings={onUpdateSettings}
              onMentionAgent={onMentionAgent}
              onOpenDm={onOpenDm}
              onEditAgent={onEditAgent}
              onDeleteAgent={onDeleteAgent}
              onSaveAgent={onSaveAgent}
              onSaveRoom={onSaveRoom}
            />
          </div>
        )}
        {active?.kind === 'settings' && room && isChannel && (
          <div className="tool-surface-panel-host coop-tools-pane-host">
            <CoopRoomSettingsPane
              room={room}
              agents={agents}
              settingsConfig={settingsConfig}
              activeProvider={activeProvider}
              recentWorkspacePaths={recentWorkspacePaths}
              onBrowseWorkspace={onBrowseWorkspace}
              onSaveRoom={onSaveRoom}
              onDeleteRoom={onDeleteRoom}
              onSaved={() => onOpenTool('team')}
            />
          </div>
        )}
        {active?.kind === 'usage' && (
          <div className="tool-surface-panel-host" style={{ overflowY: 'auto' }}>
            <Suspense fallback={<div className="coop-usage-drawer-loading">Loading usage analytics...</div>}>
              <UsageDashboard compact={!isMaximized} />
            </Suspense>
          </div>
        )}
      </div>
    </aside>
  )
}
