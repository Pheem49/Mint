import type { AgentProgress } from '../types'

export interface SubagentMessage {
  id: string
  role: 'parent' | 'user' | 'assistant' | 'system'
  content: string
  createdAtMs: number
  queued?: boolean
}

export interface SubagentSessionSnapshot {
  subagentId: string
  parentChatId: string
  label: string
  profile: string
  task: string
  status: 'running' | 'completed' | 'failed' | 'cancelled'
  background: boolean
  elapsedMs: number
  steps: number
  summaryPreview: string
  queuedCount: number
  createdAtMs: number
  updatedAtMs: number
}

export interface SubagentSessionDetail extends SubagentSessionSnapshot {
  messages: SubagentMessage[]
  progress: AgentProgress[]
  queuedMessages: string[]
}

export interface SubagentCompletionNotice {
  subagentId: string
  parentChatId: string
  label: string
  profile: string
  status: string
  elapsedMs: number
  steps: number
  summary: string
}

export type SubagentLiveEvent =
  | { type: 'started'; parentChatId: string; snapshot: SubagentSessionSnapshot }
  | { type: 'progress'; parentChatId: string; subagentId: string; label: string; progress: AgentProgress }
  | { type: 'messageAdded'; parentChatId: string; subagentId: string; message: SubagentMessage }
  | { type: 'statusChanged'; parentChatId: string; snapshot: SubagentSessionSnapshot }
  | {
      type: 'completed'
      parentChatId: string
      snapshot: SubagentSessionSnapshot
      notice: SubagentCompletionNotice
    }
