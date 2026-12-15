import React, { useEffect, useMemo, useRef, useState, useSyncExternalStore } from 'react'
import { conversationPlatform, coopPlatform } from '../../platform'
import { getSharedCoopController } from '../../coop/controller'
import type { CoopAgent } from '../../coop/types'
import CoopRoomList from './CoopRoomList'
import CoopTimeline from './CoopTimeline'
import CoopToolsPanel, {
  createCoopToolTab,
  type CoopToolKind,
  type CoopToolTab,
} from './CoopToolsPanel'
import { CoopAgentModal, CoopCreateRoomModal, CoopImportSubagentModal } from './CoopModals'
import '../../css/coop.css'

interface CoopPageProps {
  hidden?: boolean
  settingsConfig: any
  availableProviders: string[]
  activeProvider?: string
  workspacePath?: string
  recentWorkspacePaths: string[]
  userName?: string
  onBrowseWorkspace?: () => Promise<string | null>
  onUpdateSettings?: (config: any) => void
}

export default function CoopPage({
  hidden = false,
  settingsConfig,
  availableProviders,
  activeProvider,
  workspacePath,
  recentWorkspacePaths,
  userName,
  onBrowseWorkspace,
  onUpdateSettings,
}: CoopPageProps) {
  const controller = getSharedCoopController(coopPlatform)
  const state = useSyncExternalStore(
    controller.subscribe,
    controller.getSnapshot,
    controller.getSnapshot,
  )

  const [toolsPanelOpen, setToolsPanelOpen] = useState(true)
  const [toolTabs, setToolTabs] = useState<CoopToolTab[]>(() => [createCoopToolTab('team')])
  const [activeToolTabId, setActiveToolTabId] = useState<CoopToolKind | null>('team')
  const [toolsPanelWidth, setToolsPanelWidth] = useState(360)
  const [mobilePane, setMobilePane] = useState<'list' | 'timeline'>('timeline')
  const [agentModal, setAgentModal] = useState<{ open: boolean; agent: CoopAgent | null }>({
    open: false,
    agent: null,
  })
  const [createRoomOpen, setCreateRoomOpen] = useState(false)
  const [importSubagentOpen, setImportSubagentOpen] = useState(false)
  const [draftInsert, setDraftInsert] = useState<{ text: string; seq: number } | null>(null)
  const autoApproveRoomsRef = useRef<Set<string>>(new Set())
  const wasAnyRoomRunningRef = useRef(false)

  const openCoopTool = (kind: CoopToolKind) => {
    setToolsPanelOpen(true)
    setToolTabs((prev) =>
      prev.some((tab) => tab.id === kind) ? prev : [...prev, createCoopToolTab(kind)],
    )
    setActiveToolTabId(kind)
    setMobilePane('timeline')
  }

  const closeCoopToolTab = (id: CoopToolKind) => {
    setToolTabs((prev) => {
      const idx = prev.findIndex((t) => t.id === id)
      const next = prev.filter((t) => t.id !== id)
      if (activeToolTabId === id) {
        const fallback = next[idx] ?? next[idx - 1] ?? next[0] ?? null
        setActiveToolTabId(fallback ? fallback.id : null)
      }
      return next
    })
  }

  useEffect(() => {
    void controller.initialize()
  }, [controller])

  useEffect(() => {
    const onOpenUsage = () => {
      openCoopTool('usage')
    }
    window.addEventListener('mint:open-usage-dashboard', onOpenUsage)
    return () => window.removeEventListener('mint:open-usage-dashboard', onOpenUsage)
  }, [])

  const anyRoomRunning = Object.values(state.runningByRoom).some(Boolean)
  useEffect(() => {
    if (wasAnyRoomRunningRef.current && !anyRoomRunning) {
      window.dispatchEvent(new CustomEvent('mint:usage-updated'))
    }
    wasAnyRoomRunningRef.current = anyRoomRunning
  }, [anyRoomRunning])

  useEffect(() => {
    if (state.pendingApprovals.length === 0) return
    for (const item of state.pendingApprovals) {
      if (!autoApproveRoomsRef.current.has(item.roomId)) continue
      // Skill writes and interactive questions/plan reviews always require explicit confirmation.
      if (item.approval?.SkillWrite || item.approval?.AskUser || item.approval?.ExitPlanMode) continue
      controller.dismissApproval(item.token)
      void conversationPlatform.submitToolApproval(item.token, true).catch((err) => {
        console.error('Failed to auto-approve Co-op tool approval:', err)
      })
    }
  }, [controller, state.pendingApprovals])

  const activeRoom = useMemo(
    () => state.rooms.find((r) => r.id === state.activeRoomId) ?? null,
    [state.rooms, state.activeRoomId],
  )

  const sessions = activeRoom ? state.sessionsByRoom[activeRoom.id] ?? [] : []
  const activeSessionId = activeRoom ? state.activeSessionIdByRoom[activeRoom.id] ?? null : null
  const messages = activeRoom
    ? activeSessionId
      ? state.messagesBySession[activeSessionId] ?? state.messagesByRoom[activeRoom.id] ?? []
      : state.messagesByRoom[activeRoom.id] ?? []
    : []
  const delegations = activeRoom ? state.delegationsByRoom[activeRoom.id] ?? [] : []
  const isRunning = activeRoom ? Boolean(state.runningByRoom[activeRoom.id]) : false

  const handleSelectWorkspace = async (path?: string) => {
    if (!activeRoom) return
    let nextPath = path
    if (nextPath === undefined) {
      if (!onBrowseWorkspace) return
      const picked = await onBrowseWorkspace()
      if (!picked) return
      nextPath = picked
    }
    if (activeRoom.kind === 'channel') {
      await controller.saveRoom({
        id: activeRoom.id,
        name: activeRoom.name,
        topic: activeRoom.topic,
        workspacePath: nextPath,
        routingMode: activeRoom.routingMode,
        leadAgentId: activeRoom.leadAgentId ?? undefined,
        memberAgentIds: activeRoom.memberAgentIds,
        folderName: activeRoom.folderName ?? undefined,
      })
    } else if (activeRoom.memberAgentIds[0]) {
      await controller.openDm(activeRoom.memberAgentIds[0], nextPath)
    }
  }

  const handleApproval = async (
    roomId: string,
    token: string,
    approved: boolean,
    autoApprove?: boolean,
    answer?: string,
  ) => {
    if (approved && autoApprove) {
      autoApproveRoomsRef.current.add(roomId)
    }
    controller.dismissApproval(token)
    try {
      await conversationPlatform.submitToolApproval(token, approved, answer)
    } catch (err) {
      console.error('Failed to submit Co-op tool approval:', err)
    }
  }

  return (
    <div
      className={`coop-page mobile-pane-${mobilePane}`}
      style={hidden ? { display: 'none' } : undefined}
      aria-hidden={hidden || undefined}
    >
      <CoopRoomList
        rooms={state.rooms}
        agents={state.agents}
        activeRoomId={state.activeRoomId}
        runningByRoom={state.runningByRoom}
        settingsConfig={settingsConfig}
        activeProvider={activeProvider}
        onSelectRoom={(id) => {
          void controller.selectRoom(id)
          setMobilePane('timeline')
        }}
        onOpenDm={(agentId) => {
          void controller.openDm(agentId, workspacePath)
          setMobilePane('timeline')
        }}
        onEditAgent={(agent) => setAgentModal({ open: true, agent })}
        onDeleteAgent={(agentId) => void controller.deleteAgent(agentId)}
        onOpenRoomSettings={(roomId) => {
          void controller.selectRoom(roomId)
          openCoopTool('settings')
        }}
        onDeleteRoom={(roomId) => void controller.deleteRoom(roomId)}
        onCreateRoom={() => setCreateRoomOpen(true)}
        onCreateAgent={() => setAgentModal({ open: true, agent: null })}
        onImportSubagent={() => setImportSubagentOpen(true)}
      />

      <CoopTimeline
        room={activeRoom}
        sessions={sessions}
        activeSessionId={activeSessionId}
        agents={state.agents}
        messages={messages}
        progressByMessage={state.progressByMessage}
        delegations={delegations}
        isRunning={isRunning}
        pendingApprovals={state.pendingApprovals}
        recentWorkspacePaths={recentWorkspacePaths}
        fallbackWorkspacePath={workspacePath}
        settingsConfig={settingsConfig}
        activeProvider={activeProvider}
        inspectorOpen={toolsPanelOpen}
        error={state.error}
        onToggleInspector={() => setToolsPanelOpen((v) => !v)}
        onOpenUsageAnalytics={() => openCoopTool('usage')}
        onBackToList={() => setMobilePane('list')}
        onSelectWorkspace={(p) => void handleSelectWorkspace(p)}
        onSelectSession={(sessionId) => {
          if (activeRoom) void controller.selectSession(activeRoom.id, sessionId)
        }}
        onCreateSession={() => {
          if (activeRoom) void controller.createSession(activeRoom.id)
        }}
        onRenameSession={(sessionId, title) => {
          if (activeRoom) void controller.renameSession(activeRoom.id, sessionId, title)
        }}
        onDeleteSession={(sessionId) => {
          if (activeRoom) void controller.deleteSession(activeRoom.id, sessionId)
        }}
        onSendMessage={(prompt) =>
          void controller.sendMessage(prompt, {
            workspacePath: activeRoom?.workspacePath || workspacePath || null,
            userName: userName || undefined,
          })
        }
        onCancelRun={() => void controller.cancelActiveRun()}
        onApproval={(roomId, token, approved, autoApprove, answer) =>
          void handleApproval(roomId, token, approved, autoApprove, answer)
        }
        onOpenDm={(agentId) => void controller.openDm(agentId, activeRoom?.workspacePath || workspacePath)}
        onEditAgent={(agent) => setAgentModal({ open: true, agent })}
        onDeleteAgent={(agentId) => void controller.deleteAgent(agentId)}
        onOpenRoomSettings={() => {
          openCoopTool('settings')
        }}
        onDeleteRoom={(roomId) => void controller.deleteRoom(roomId)}
        onToggleRoutingMode={
          activeRoom && activeRoom.kind === 'channel'
            ? () => {
                void controller.saveRoom({
                  id: activeRoom.id,
                  name: activeRoom.name,
                  topic: activeRoom.topic,
                  workspacePath: activeRoom.workspacePath,
                  routingMode: activeRoom.routingMode === 'lead' ? 'broadcast' : 'lead',
                  leadAgentId: activeRoom.leadAgentId ?? undefined,
                  memberAgentIds: activeRoom.memberAgentIds,
                  folderName: activeRoom.folderName ?? undefined,
                })
              }
            : undefined
        }
        draftInsert={draftInsert}
      />

      <CoopToolsPanel
        open={toolsPanelOpen}
        room={activeRoom}
        tabs={toolTabs}
        activeTabId={activeToolTabId}
        panelWidth={toolsPanelWidth}
        agents={state.agents}
        delegations={delegations}
        settingsConfig={settingsConfig}
        availableProviders={availableProviders}
        activeProvider={activeProvider}
        recentWorkspacePaths={recentWorkspacePaths}
        onBrowseWorkspace={onBrowseWorkspace}
        onSelectTab={(id) => setActiveToolTabId(id)}
        onOpenTool={openCoopTool}
        onCloseTab={closeCoopToolTab}
        onCloseOtherTabs={(id) => {
          setToolTabs((prev) => prev.filter((tab) => tab.id === id))
          setActiveToolTabId(id)
        }}
        onCloseAllTabs={() => {
          setToolTabs([])
          setActiveToolTabId(null)
        }}
        onClosePanel={() => setToolsPanelOpen(false)}
        onResizePanel={(width) => setToolsPanelWidth(width)}
        onUpdateSettings={onUpdateSettings}
        onMentionAgent={(handle) =>
          setDraftInsert((prev) => ({ text: handle, seq: (prev?.seq ?? 0) + 1 }))
        }
        onOpenDm={(agentId) => void controller.openDm(agentId, activeRoom?.workspacePath || workspacePath)}
        onEditAgent={(agent) => setAgentModal({ open: true, agent })}
        onDeleteAgent={async (agentId) => {
          await controller.deleteAgent(agentId)
        }}
        onSaveAgent={async (draft) => {
          await controller.saveAgent(draft)
        }}
        onSaveRoom={async (draft) => {
          await controller.saveRoom(draft)
        }}
        onDeleteRoom={async (roomId) => {
          await controller.deleteRoom(roomId)
        }}
      />

      {agentModal.open && (
        <CoopAgentModal
          agent={agentModal.agent}
          settingsConfig={settingsConfig}
          availableProviders={availableProviders}
          activeProvider={activeProvider}
          onUpdateSettings={onUpdateSettings}
          onSave={async (draft) => {
            await controller.saveAgent(draft)
          }}
          onDelete={
            agentModal.agent
              ? async (agentId) => {
                  await controller.deleteAgent(agentId)
                }
              : undefined
          }
          onClose={() => setAgentModal({ open: false, agent: null })}
        />
      )}

      {createRoomOpen && (
        <CoopCreateRoomModal
          agents={state.agents}
          settingsConfig={settingsConfig}
          activeProvider={activeProvider}
          defaultWorkspacePath={workspacePath}
          onSave={async (draft) => {
            await controller.saveRoom(draft)
          }}
          onClose={() => setCreateRoomOpen(false)}
        />
      )}

      {importSubagentOpen && (
        <CoopImportSubagentModal
          workspacePath={activeRoom?.workspacePath || workspacePath}
          onImport={async (name) => {
            await controller.importSubagent(name, activeRoom?.workspacePath || workspacePath)
          }}
          onClose={() => setImportSubagentOpen(false)}
        />
      )}
    </div>
  )
}
