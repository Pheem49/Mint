/** What every Live mode shares with the surface. Mirrors `mint_core::live`. */

/** `computerControl` is reserved in the core and cannot be started, so it is not offered here. */
export type LiveMode = 'geminiLive'

export const LIVE_MODE_NAMES: Record<LiveMode, string> = { geminiLive: 'Gemini Live' }

/** The mode chosen in Settings, or null while Live is off. */
export function configuredLiveMode(voiceMode: unknown): LiveMode | null {
  return voiceMode === 'geminiLive' ? voiceMode : null
}

export type LiveEvent =
  | { type: 'ready' }
  | { type: 'reconnecting' }
  | { type: 'audioChunk'; data: string }
  | { type: 'transcript'; role: string; text: string }
  | { type: 'turnComplete' }
  | { type: 'interrupted' }
  | { type: 'toolStarted'; action: string; input: unknown }
  | { type: 'toolStatus'; action: string; input: unknown; result?: string | null; error?: string | null; cancelled?: boolean }
  | { type: 'approvalRequested'; token: string; approval: Record<string, unknown> }
  | { type: 'error'; message: string }
  | { type: 'closed' }

export interface LiveStartOptions {
  mode: LiveMode
  workspacePath?: string | null
  chatId?: string | null
}

export type LiveStatus =
  | 'connecting' | 'reconnecting' | 'listening' | 'speaking' | 'working' | 'approval' | 'paused' | 'error'

export function resolveLiveStatus(call: {
  errorMessage: string
  isRecording: boolean
  connection: 'connecting' | 'ready' | 'reconnecting'
  isPaused: boolean
  isSpeaking: boolean
  activeTool: string
  awaitingApproval: boolean
}): LiveStatus {
  if (call.errorMessage) return 'error'
  if (!call.isRecording || call.connection === 'connecting') return 'connecting'
  // Above the rest: it is the one state that waits for the user.
  if (call.awaitingApproval) return 'approval'
  // Speech already received keeps playing while the connection is renewed.
  if (call.isSpeaking) return 'speaking'
  if (call.connection === 'reconnecting') return 'reconnecting'
  if (call.isPaused) return 'paused'
  return call.activeTool ? 'working' : 'listening'
}
