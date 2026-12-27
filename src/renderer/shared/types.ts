/**
 * shared/types.ts
 * Shared TypeScript interfaces and types for both Desktop and Web renderers.
 * Source of truth: Import from here, not from local declarations in tauri.ts.
 */

export interface AuthUser {
  id: string
  name: string | null
  email: string | null
  image: string | null
}

export interface RuntimeStatus {
  backend: string
  configPath: string
  activeProvider: string
  activeModel?: string
  availableProviders: string[]
  integrations: Record<string, unknown>
  localIp?: string
}

export interface ChatResponse {
  provider: string
  model: string
  text: string
  thought?: string | null
  fallbackProvider?: string | null
  fallbackReason?: string | null
}

export interface TtsUrl {
  shortText: string
  url: string
}

export interface DocumentAttachment {
  filename: string
  dataUri: string
}

export interface SourceAttachment {
  name: string
  kind: 'image' | 'file' | 'video'
  mimeType: string
  thumbnailDataUri: string | null
}
export interface SessionAttachment extends SourceAttachment { id: number; interactionId: number | null; libraryItemId?: string | null; availability?: string | null; trashed?: boolean }
export interface ConversationSources { attachments: SessionAttachment[]; webSearchProgress: AgentProgress[] }

export interface PlanTaskItem {
  id: string
  title: string
  status: 'pending' | 'in_progress' | 'completed' | 'failed'
}

export interface ActivePlan {
  objective: string
  tasks: PlanTaskItem[]
}

export interface ToolExecutionRecord {
  step: number
  action: string
  target: string
  success: boolean
  retried: boolean
}

export interface StepTokens {
  inputTokens: number
  generatedTokens: number
}

export interface StandardTrajectoryStep {
  step: number
  timestamp: string
  thought: string
  action: string
  input: Record<string, unknown> | unknown
  observation: string
  status: string
  durationMs: number
  tokens: StepTokens
}

export interface StandardTrajectoryRun {
  schemaVersion: string
  runId: string
  chatId: string
  task: string
  model: string
  provider: string
  startedAt: string
  completedAt: string
  outcome: string
  totalSteps: number
  totalTokens: number
  durationSecs: number
  filesCreated: string[]
  filesModified: string[]
  trajectory: StandardTrajectoryStep[]
}

export interface RunTelemetrySummary {
  runId: string
  task: string
  outcome: 'SUCCESS' | 'FAILED' | 'ROLLED_BACK' | string
  totalTokens: number
  inputTokens?: number
  cachedTokens?: number
  generatedTokens?: number
  toolCallsCount: number
  filesChanged: string[]
  filesCreated?: string[]
  durationSecs: number
  toolTimeline: ToolExecutionRecord[]
  retriesCount: number
  trajectory?: StandardTrajectoryRun
}

export type ToolStatus = 'success' | 'failed' | 'timed_out' | 'cancelled' | 'running' | 'unknown' | 'skipped'
export interface ExecutionEvidence {
  callId: string; command: string; state: 'succeeded' | 'failed' | 'running' | 'cancelled' | 'unknown'
  exitCode?: number | null; jobId?: string | null; revision: number; check: boolean; conditionVerified?: boolean | null
}
export interface McpArtifact {
  id: string; name: string; mimeType: string; kind: 'image' | 'file' | 'link'; size: number
  chatId: string; callId: string; server: string; uri?: string
  metadata?: { url?: string; capturedAt?: string; width?: number; height?: number; mode?: string; sessionId?: string; tabId?: string }
}

export type AgentProgress =
  | { type: 'ExecutionUpdate'; data: { callId: string; executions: ExecutionEvidence[] } }
  | { type: 'ToolDiscovery'; data: { server: string; tool: string; message: string } }
  | { type: 'DeviceState'; data: { callId: string; server: string; tool: string; update: { state: 'accepted' | 'running' | 'verified' | 'failed' | 'unconfirmed'; deviceId?: string | null; operationId?: string | null; target: Record<string, unknown> | null; actual: Record<string, unknown> | null; observationSeq?: number | null; elapsedSecs: number; message: string } } }
  | { type: 'ToolProgress'; data: { callId: string; server: string; tool: string; update: { progress: number; total?: number; message?: string; elapsedSecs: number } } }
  | { type: 'ToolArtifacts'; data: { callId: string; artifacts: McpArtifact[]; warnings: string[] } }
  | { type: 'Thinking'; data: { elapsed_secs: number; agent_name?: string; model_name?: string } }
  | { type: 'ContextCompaction'; data: { status: 'started' | 'completed' | 'failed'; message: string; subagent?: string } }
  | { type: 'Thought'; data: { thought: string; subagent?: string } }
  | { type: 'ThinkingDelta'; data: { id: string; delta: string; elapsed_ms: number; subagent?: string } }
  | { type: 'ExtendedThinking'; data: { id?: string; thought: string; elapsed_ms?: number; subagent?: string } }
  | { type: 'ToolStart'; data: { action: string; input: Record<string, unknown>; subagent?: string; callId?: string } }
  | { type: 'ToolEnd'; data: { action: string; input: Record<string, unknown>; result: string; subagent?: string; callId?: string; status?: ToolStatus; elapsed_ms?: number; elapsedMs?: number } }
  | { type: 'PlanUpdated'; data: { plan: ActivePlan } }
  | { type: 'RunCompleted'; data: { summary: RunTelemetrySummary } }
  | { type: 'SubagentStarted'; data: { subagent: string; profile: string; task: string; subagentId?: string; subagent_id?: string; background?: boolean } }
  | { type: 'SubagentFinished'; data: { subagent: string; status: 'completed' | 'failed' | 'cancelled'; elapsed_ms?: number; elapsedMs?: number; steps: number; summary_preview?: string; summaryPreview?: string; subagentId?: string; subagent_id?: string } }

export interface QueuedPrompt {
  id: string
  chatId: string
  text: string
  imageAttachments?: Array<{ dataUri: string; name: string; previewDataUri?: string }>
  videoAttachments?: Array<{ dataUri: string; name: string }>
  documentAttachment?: DocumentAttachment | null
  createdAt: number
}

export interface InteractionMemory {
  id: number
  chatId: string
  userText: string
  aiText: string
  provider: string
  model: string
  fallbackProvider?: string | null
  createdAt: string
  status: 'queued' | 'running' | 'completed' | 'failed' | 'interrupted'
  agentActivity?: AgentProgress[] | null
}

export interface ConversationSnapshot {
  interactions: InteractionMemory[]
  cursor: number
  hasOlder: boolean
}

export interface ConversationChanges {
  changes: { sequence: number; interactionId: number; interaction: InteractionMemory | null }[]
  cursor: number
  hasMore: boolean
}

export interface ChatSession {
  id: string
  title: string
  kind: string
  createdAt: string
  updatedAt: string
  workspacePath?: string | null
  gitBranch?: string | null
  mainLanguage?: string | null
  messageCount?: number
  totalBytes?: number
}

export interface GitBranchInfo {
  isRepository: boolean
  currentBranch: string | null
  detachedHead: string | null
  branches: string[]
  remoteBranches: string[]
  isDirty: boolean
}

export type GitBranchChangeOutcome =
  | { status: 'changed'; info: GitBranchInfo }
  | { status: 'confirmation_required'; info: GitBranchInfo }

export interface PictureEntry {
  id: string
  filename: string
  path: string
  mimeType: string
  createdAt: string
  source: string
  message: string
  thumbnailPath?: string
  url?: string
  thumbnailUrl?: string
  /** Location on disk, where `path` carries a web URL instead. */
  filePath?: string
}

export interface LibraryReference { chatId: string; interactionId: number | null }
export interface LibraryItem {
  id: string; name: string; filename: string; kind: 'image' | 'video' | 'file'; mimeType: string; size: number
  createdAt: string; origin: 'uploaded' | 'generated' | 'legacy'; source: string; message: string
  deletedAt: string | null; thumbnailStatus: 'pending' | 'ready' | 'unavailable'; availability: 'ready' | 'missing'
  references: LibraryReference[]
}
export interface LibraryQuery { kind?: 'image' | 'video' | 'file'; search?: string; chatId?: string; trashed?: boolean; cursor?: string | null }
export interface LibraryPage { items: LibraryItem[]; nextCursor: string | null }
export interface AttachmentMetadata { requestId: string; imageNames: string[]; videoNames: string[] }

export interface ImageGenRequest {
  prompt: string
  negativePrompt?: string
  aspectRatio?: '1:1' | '16:9' | '9:16' | '4:3'
  numImages?: number
  model?: string
  provider?: string
  imageDataUri?: string
  maskDataUri?: string
  mode?: 'generate' | 'edit' | 'inpaint'
}

export interface ImageGenProviders {
  active: string
  available: string[]
}

export interface ImageGenResponse {
  images: PictureEntry[]
  model: string
  provider: string
  prompt: string
  description?: string | null
}

export interface CodeEdit {
  path: string
  content: string
}

export interface CodeEditProposal {
  approvalRequired: boolean
  approvalToken: string
  edits: Array<{ path: string; existed: boolean; diff: string }>
}

export interface WorkspaceTreeEntry {
  name: string
  path: string
  kind: 'file' | 'directory'
  children: WorkspaceTreeEntry[]
  /** Entries of a very large folder that were left out of `children`. */
  hidden?: number
}
/** `content` is the text now on disk, whether it was saved or someone else's. */
export interface SaveFileOutcome { status: 'saved' | 'conflict'; content: string }

export interface WorkspaceSnapshot { path: string; tree: WorkspaceTreeEntry; git: GitBranchInfo; revision: number }
export interface WorkspaceMediaSource { url: string; fallbackUrl?: string; mimeType: string; byteLength?: number; objectUrl?: boolean; range?: boolean }
export interface WorkspaceOperation { root: string; relativePath: string; revision: number }
export interface WorkspaceHistoryEntry { id: string; label: string; path: string; kind: string; destination: string | null; expected: string | null; backup: string | null }

export interface VideoGenRequest {
  prompt: string
  negativePrompt?: string
  aspectRatio: '16:9' | '9:16' | '1:1'
  duration: 5 | 8
  model?: string
  provider: string
}

export interface VideoGenEntry {
  id: string
  url: string
  path: string
  message?: string
  createdAt?: string
}

export interface VideoGenResponse {
  videos: VideoGenEntry[]
  provider: string
  model: string
  description?: string
}

export interface VideoGenProviders { active: string; available: string[] }

export interface DetectedTools {
  docker: boolean
  git: boolean
  gh: boolean
  node: boolean
}

export interface LearnedSkill {
  id: number
  name: string
  sourcePath: string
  content: string
  updatedAt: string
  location?: string
  description?: string
  is_workspace?: boolean
}

export interface SubagentDefinition {
  name: string
  description: string
  tools: string[] | null
  model: string | null
  provider: string | null
  systemPrompt: string
  sourcePath: string
}

export interface SubagentDraft {
  name: string
  description: string
  tools: string[] | null
  model: string | null
  provider: string | null
  systemPrompt: string
  scope: 'global' | 'workspace'
  previousSourcePath?: string | null
}

export interface CronJob {
  id: string
  name: string
  schedule: string
  task: string
  workspace: string
  enabled: boolean
  createdAt: string
  nextRun: string
  lastRunAt: string | null
  lastStatus: string | null
  lastSummary: string | null
  /** RFC3339 timestamp of when a run was claimed, or null when idle. */
  runningSince?: string | null
}

export interface CronJobDraft {
  name: string
  schedule: string
  task: string
  workspace: string
}

export interface LinkedFolder {
  name: string
  path: string
  description?: string
}

export interface LinkedFolderDraft {
  name: string
  path: string
  description?: string
}

export interface LinkedFolderStatus {
  indexedFiles: number
  indexedAt?: string | null
  indexError?: string | null
  pendingJobs: number
  failedJobs: number
  lastJobError?: string | null
}

export interface LinkedFolderNote {
  id: string
  folder: string
  path: string
  content: string
  createdAt: string
  status: 'pending' | 'saved' | 'failed'
  error?: string | null
}

export interface DiffHunk {
  oldText: string
  newText: string
  oldStart?: number
  newStart?: number
}

export interface FileChange {
  path: string
  created: boolean
  additions: number
  deletions: number
  hunks: DiffHunk[]
}

export interface GitCheckpoint {
  id: string
  chatId: string
  step: number
  commitHash: string
  timestamp: number
  description: string
  action: string
  targetPath?: string | null
}

export interface CustomProviderModel {
  modelId: string
  displayName: string
}

export interface CustomProviderHeader {
  name: string
  value: string
}

export interface CustomProviderConfig {
  id: string
  displayName: string
  logoDataUrl?: string
  baseUrl: string
  apiKey: string
  models: CustomProviderModel[]
  headers: CustomProviderHeader[]
}

export type BackgroundJobStatus = 'running' | 'stopping' | 'completed' | 'failed' | 'stopped'
export interface BackgroundJob {
  id: string
  /** What the command is for, written by the model. */
  title?: string | null
  /** The provider CLI running it, such as "Claude"; empty for Mint itself. */
  source?: string | null
  command: string
  cwd: string
  workspacePath: string
  chatId: string | null
  pid: number | null
  status: BackgroundJobStatus
  exitCode: number | null
  error: string | null
  startedAt: number
  endedAt: number | null
  elapsedSeconds: number
  serverUrl: string | null
}
export interface BackgroundJobOutput extends BackgroundJob {
  stdout: string
  stderr: string
  truncated: boolean
}

export type WorktreeTaskStatus = 'queued' | 'running' | 'needs_review' | 'merged' | 'failed' | 'discarded'

export interface WorktreeTask {
  id: string
  chatId: string
  repoRoot: string
  worktreePath: string
  branchName: string
  baseBranch: string
  prompt: string
  status: WorktreeTaskStatus
  summary?: string | null
  error?: string | null
  createdAt: string
  updatedAt: string
}

export interface DiffHunk {
  oldText: string
  newText: string
  oldStart?: number
  newStart?: number
}

export interface WorkspaceFileChange {
  path: string
  created: boolean
  additions: number
  deletions: number
  hunks: DiffHunk[]
}

export interface WorktreeMergeOutcome {
  mergedCommit: string
  filesChanged: number
  cleanedUp: boolean
}
