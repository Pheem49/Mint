import type { AgentProgress } from '../types'

export type CoopRoomKind = 'channel' | 'dm'
export type CoopRoutingMode = 'lead' | 'broadcast'
export type CoopSenderKind = 'user' | 'agent' | 'system'
export type CoopRunStatus = 'queued' | 'running' | 'streaming' | 'completed' | 'failed' | 'cancelled'

export interface CoopAgent {
  id: string
  handle: string
  name: string
  role: string
  color: string
  avatar: string
  provider?: string | null
  model?: string | null
  systemPrompt: string
  tools?: string[] | null
  sourceSubagent?: string | null
  createdAt: string
  updatedAt: string
}

export interface CoopAgentDraft {
  id?: string | null
  handle: string
  name: string
  role: string
  color?: string | null
  avatar?: string | null
  provider?: string | null
  model?: string | null
  systemPrompt: string
  tools?: string[] | null
  sourceSubagent?: string | null
}

export interface CoopRoom {
  id: string
  kind: CoopRoomKind
  name: string
  topic: string
  workspacePath?: string | null
  routingMode: CoopRoutingMode
  leadAgentId?: string | null
  memberAgentIds: string[]
  folderName?: string | null
  lastReadAt?: string | null
  lastMessagePreview?: string | null
  lastMessageAt?: string | null
  createdAt: string
  updatedAt: string
}

export interface CoopRoomDraft {
  id?: string | null
  name: string
  topic?: string | null
  workspacePath?: string | null
  routingMode?: CoopRoutingMode
  leadAgentId?: string | null
  memberAgentIds: string[]
  folderName?: string | null
}

export interface CoopDelegationTask {
  id: string
  runId: string
  agentId: string
  agentHandle: string
  agentName: string
  instruction: string
  status: CoopRunStatus
  summary?: string | null
  elapsedMs?: number | null
}

export interface CoopSession {
  id: string
  roomId: string
  title: string
  messageCount: number
  lastMessagePreview?: string | null
  createdAt: string
  updatedAt: string
}

export interface CoopMessage {
  id: number
  roomId: string
  sessionId?: string | null
  runId?: string | null
  senderKind: CoopSenderKind
  agentId?: string | null
  agentHandle?: string | null
  agentName?: string | null
  agentRole?: string | null
  agentColor?: string | null
  agentAvatar?: string | null
  provider?: string | null
  model?: string | null
  content: string
  status: CoopRunStatus
  agentActivityJson?: string | null
  delegations?: CoopDelegationTask[]
  parentMessageId?: number | null
  createdAt: string
  updatedAt: string
}

export interface CoopTurnRequest {
  roomId: string
  sessionId?: string | null
  prompt: string
  workspacePath?: string | null
  userName?: string | null
  fastMode?: boolean
}

export interface CoopPendingApproval {
  runId: string
  roomId: string
  agentId: string
  agentName: string
  token: string
  approval: any
  remember?: { label: string; project: boolean } | null
  askReason?: string | null
}

export type CoopStreamEvent =
  | {
      type: 'runStarted'
      runId: string
      roomId: string
      sessionId: string
      sessionTitle: string
      mode: string
      userMessage: CoopMessage
    }
  | { type: 'delegationPlanned'; runId: string; roomId: string; leadAgentId?: string | null; tasks: CoopDelegationTask[] }
  | { type: 'delegationUpdated'; runId: string; roomId: string; task: CoopDelegationTask }
  | { type: 'agentStarted'; runId: string; roomId: string; message: CoopMessage; taskId?: string | null }
  | { type: 'agentChunk'; runId: string; roomId: string; messageId: number; agentId: string; delta: string }
  | { type: 'agentProgress'; runId: string; roomId: string; messageId: number; agentId: string; progress: AgentProgress }
  | { type: 'approvalRequested'; runId: string; roomId: string; agentId: string; agentName: string; token: string; approval: any; remember?: { label: string; project: boolean } | null; askReason?: string | null }
  | { type: 'agentFinished'; runId: string; roomId: string; message: CoopMessage; elapsedMs: number; error?: string | null }
  | { type: 'runFinished'; runId: string; roomId: string; status: CoopRunStatus; completedAgents: number; failedAgents: number }
  | { type: 'error'; runId?: string | null; roomId: string; message: string }
