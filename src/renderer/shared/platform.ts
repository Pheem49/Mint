/**
 * shared/platform.ts
 * Unified platform API interface for both Desktop and Web renderers.
 * Source of truth: Both tauri.ts files implement this API surface.
 */
import type { CoopTransport } from './coop/transport'
import type { SubagentLiveTransport } from './subagents/transport'
import type {
  RuntimeStatus,
  ChatResponse,
  TtsUrl,
  InteractionMemory,
  ConversationSnapshot,
  ConversationChanges,
  ChatSession,
  PictureEntry,
  ImageGenRequest,
  ImageGenProviders,
  ImageGenResponse,
  CodeEdit,
  CodeEditProposal,
  DetectedTools,
  LearnedSkill,
  SubagentDefinition,
  SubagentDraft,
  AgentProgress,
  AuthUser,
  GitCheckpoint,
  GitBranchInfo,
  GitBranchChangeOutcome,
  WorkspaceOperation,
} from './types'

export function getLocalApiBase(): string {
  if (typeof window !== 'undefined') {
    const host = window.location.hostname || 'localhost'
    return `http://${host}:3000/api`
  }
  return 'http://localhost:3000/api'
}

// --- Shared slash-command engine (mint_core::slash) -------------------------
// Mirrors the serde-serialized Rust enums. `kind` is the internal tag.

export type SlashNavTarget = 'cron' | 'linked_folders' | 'skills' | 'mcp' | 'veo' | 'coop'

export interface SlashChoice {
  label: string
  value: string
}

export type SlashEffect =
  | { kind: 'config_changed' }
  | { kind: 'provider_changed'; display: string }
  | { kind: 'workspace_changed'; path: string }
  | { kind: 'workspace_files_changed' }
  | { kind: 'history_cleared' }
  | { kind: 'fast_mode_changed'; enabled: boolean }
  | { kind: 'multi_agent_changed'; enabled: boolean }
  | { kind: 'plan_mode_changed'; enabled: boolean }

export type SlashResponse =
  | { kind: 'message'; markdown: string }
  | { kind: 'applied'; markdown: string; effects: SlashEffect[] }
  | { kind: 'needs_choice'; command: string; title: string; options: SlashChoice[] }
  | { kind: 'forward_to_agent'; prompt: string; agent_mode: boolean; plan_mode?: boolean }
  | { kind: 'navigate'; target: SlashNavTarget; markdown: string }
  | { kind: 'exit' }
  | { kind: 'not_handled' }

export interface DetectedProvider {
  provider: string
  label: string
  source: string
  baseUrl?: string
  models: string[]
  defaultModel?: string
}

export interface EnvironmentDiscovery {
  hasConfiguredProvider: boolean
  detected: DetectedProvider[]
}

export interface MintPlatformApi extends CoopTransport, SubagentLiveTransport {
  modsOperation(operation: import("./mods").ModOperation): Promise<import("./mods").ModResponse>
  readMcpArtifact(id: string, chatId?: string): Promise<string>
  listBackgroundJobs(workspace?: string): Promise<import("./types").BackgroundJob[]>
  getBackgroundJob(id: string): Promise<import("./types").BackgroundJobOutput>
  stopBackgroundJob(id: string): Promise<import("./types").BackgroundJob>
  deleteBackgroundJob(id: string): Promise<void>
  listWorktreeTasks(workspace?: string): Promise<import("./types").WorktreeTask[]>
  startWorktreeTask(workspace: string, prompt: string, baseBranch?: string): Promise<import("./types").WorktreeTask>
  getWorktreeTaskDiff(id: string): Promise<import("./types").WorkspaceFileChange[]>
  mergeWorktreeTask(id: string): Promise<import("./types").WorktreeMergeOutcome>
  discardWorktreeTask(id: string): Promise<void>
  cancelWorktreeTask(id: string): Promise<boolean>
  suggestCommitMessage(workspace: string): Promise<{ message: string; branch: string }>
  gitCommitWorkspace(workspace: string, message: string, push?: boolean): Promise<{ commitHash: string; branch: string; pushed: boolean; message: string }>
  gitPushWorkspace(workspace: string): Promise<{ commitHash: string; branch: string; pushed: boolean; message: string }>
  authRegister(name: string | undefined, email: string, password: string): Promise<AuthUser>
  runSlashCommand(input: string, cwd?: string | null, chatId?: string | null): Promise<SlashResponse>
  authLogin(email: string, password: string): Promise<AuthUser>
  authLogout(): Promise<void>
  authGetCurrentUser(): Promise<AuthUser | null>
  authUpdateProfile(name?: string, image?: string): Promise<AuthUser>
  authUploadAvatar(fileDataUri: string, fileName: string): Promise<AuthUser>
  getRuntimeStatus(): Promise<RuntimeStatus>
  discoverEnvironment?: () => Promise<EnvironmentDiscovery>
  testBridgeConnection?: (channel: string) => Promise<{ ok: boolean; detail: string }>
  getProviderAuthStatus?: () => Promise<ProviderAuthStatus[]>
  getProviderUsage?: (forceRefresh?: boolean) => Promise<ProviderUsageReport>
  getUsageAnalytics?: (days?: number, provider?: string) => Promise<UsageAnalyticsReport>
  startProviderOAuth?: (provider: string) => Promise<ProviderAuthStatus>
  beginProviderOAuth?: (provider: string, openBrowser?: boolean) => Promise<OAuthSessionStart>
  pollProviderOAuth?: (sessionId: string) => Promise<OAuthSessionPollResult>
  completeProviderOAuthManual?: (sessionId: string, callbackInput: string) => Promise<ProviderAuthStatus>
  refreshProviderOAuth?: (provider: string) => Promise<ProviderAuthStatus>
  disconnectProviderOAuth?: (provider: string) => Promise<ProviderDisconnectResult>
  testProviderConnection?: (provider: string, authMethod?: string) => Promise<ProviderConnectionTestResult>
  detectSystemTools(): Promise<DetectedTools>
  sendChatMessage(
    message: string,
    imageDataUri?: string | null,
    audioDataUri?: string | null,
    videoDataUri?: string | null,
    documentAttachment?: any | null,
    workspacePath?: string | null,
    chatId?: string | null,
    agentId?: string | null,
    planMode?: boolean,
    attachmentMetadata?: import('./types').AttachmentMetadata,
  ): Promise<ChatResponse>
  streamChatMessage(
    message: string,
    onChunk: (chunk: string) => void,
    imageDataUri?: string | null,
    audioDataUri?: string | null,
    videoDataUri?: string | null,
    systemInstruction?: string,
    onProgress?: (progress: AgentProgress) => void,
    documentAttachment?: any | null,
    workspacePath?: string | null,
    chatId?: string | null,
    agentId?: string | null,
    planMode?: boolean,
    pinnedMcpServer?: string | null,
    onApprovalRequested?: (payload: { token: string; approval: any }) => void,
    onTurnStarted?: (interactionId: number) => void,
    attachmentMetadata?: import('./types').AttachmentMetadata,
  ): Promise<ChatResponse>
  speechRequest(request: import('./speech/types').SpeechRequest): Promise<import('./speech/types').SpeechReply>
  getTtsUrls(text: string): Promise<TtsUrl[]>
  cancelChatMessage(chatId: string): Promise<void>
  getRecentInteractions(limit?: number, chatId?: string | null, workspacePath?: string | null): Promise<InteractionMemory[]>
  getConversationSnapshot(chatId: string, beforeId?: number | null, limit?: number): Promise<ConversationSnapshot>
  getConversationSources(chatId: string): Promise<import('./types').ConversationSources>
  saveSourceAttachments(chatId: string, interactionId: number, attachments: import('./types').SourceAttachment[]): Promise<void>
  getConversationChanges(chatId: string, after: number, limit?: number): Promise<ConversationChanges>
  saveSystemInteraction(
    chatId: string,
    userText: string,
    aiText: string,
    provider: string,
    model: string,
  ): Promise<any>

  saveInteractionAgentActivity(interactionId: number, progress: any[]): Promise<void>
  pendingCompanionChat(acknowledgedId?: string): Promise<string | null>
  listChatSessions(): Promise<ChatSession[]>
  updateChatSessionWorkspace(chatId: string, workspacePath: string | null): Promise<void>
  deleteChatSession(chatId: string): Promise<number>
  renameChatSession(chatId: string, newTitle: string): Promise<number>
  getProfileValue(key: string): Promise<string>
  setProfileValue(key: string, value: string): Promise<boolean>
  wikiOverview(workspace?: string | null): Promise<WikiOverview>
  wikiReadPage(path: string, workspace?: string | null): Promise<WikiPage>
  wikiWritePage(payload: { path: string; title?: string; tags?: string[]; summary?: string; body?: string; rawContent?: string }): Promise<WikiPage>
  wikiDeletePage(path: string): Promise<void>
  wikiSaveProfile(name: string, preferences: string): Promise<WikiProfile>
  wikiIngest(workspace?: string | null, sourcePath?: string | null): Promise<string>
  wikiLint(workspace?: string | null): Promise<string>
  wikiPromoteInbox(inboxId: string, workspace?: string | null): Promise<string>
  wikiOpenFolder(): Promise<string>
  listLearnedSkills(workspacePath?: string): Promise<LearnedSkill[]>
  addLearnedSkill(name: string, content: string): Promise<LearnedSkill>
  deleteLearnedSkill(name: string): Promise<number>
  listSubagents(workspacePath?: string): Promise<SubagentDefinition[]>
  saveSubagent(draft: SubagentDraft, workspacePath?: string): Promise<SubagentDefinition>
  deleteSubagent(sourcePath: string): Promise<void>
  clearChatHistory(chatId?: string | null): Promise<number>
  truncateInteractionsFrom(chatId: string | null | undefined, fromId: number): Promise<number>
  listLibrary(query: import('./types').LibraryQuery): Promise<import('./types').LibraryPage>
  getLibraryItem(id: string): Promise<import('./types').LibraryItem>
  removeLibraryItem(id: string): Promise<void>
  setLibraryTrashed(id: string, trashed: boolean): Promise<void>
  readLibraryFile(id: string, thumbnail?: boolean): Promise<Blob>
  listSavedPictures(): Promise<PictureEntry[]>
  deleteSavedPicture(id: string): Promise<void>
  generateImages(req: ImageGenRequest): Promise<ImageGenResponse>
  getImageGenProviders(): Promise<ImageGenProviders>
  setDefaultImageProvider(provider: string): Promise<boolean>
  getWorkspaceSnapshot(operation: WorkspaceOperation): Promise<import('./types').WorkspaceSnapshot>
  getWorkspaceGitDiff(workspacePath: string): Promise<import('./types').FileChange[]>
  getGitBranchInfo(workspacePath: string): Promise<GitBranchInfo>
  switchGitBranch(workspacePath: string, branch: string, confirmedDirtyWorkspace?: boolean): Promise<GitBranchChangeOutcome>
  createGitBranch(workspacePath: string, branch: string, confirmedDirtyWorkspace?: boolean): Promise<GitBranchChangeOutcome>
  checkoutRemoteGitBranch(workspacePath: string, remoteBranch: string, confirmedDirtyWorkspace?: boolean): Promise<GitBranchChangeOutcome>
  getGitGraph(workspacePath: string): Promise<string[]>
  createWorkspaceFile(operation: WorkspaceOperation): Promise<import('./types').WorkspaceSnapshot>
  /** Save text over `expected`; when the file holds something else, nothing is written. */
  saveWorkspaceFile(root: string, path: string, content: string, expected: string): Promise<import('./types').SaveFileOutcome>
  createWorkspaceFolder(operation: WorkspaceOperation): Promise<import('./types').WorkspaceSnapshot>
  deleteWorkspaceItem(operation: WorkspaceOperation): Promise<import('./types').WorkspaceSnapshot>
  moveWorkspaceItem(operation: WorkspaceOperation, destination: string): Promise<import('./types').WorkspaceSnapshot>
  startHtmlPreview(root: string, relativePath: string, mintBrowser?: boolean): Promise<{ url: string; jobId: string }>
  listWorkspaceHistory(root: string): Promise<import('./types').WorkspaceHistoryEntry[]>
  undoWorkspaceAction(root: string, revision: number, expectedId?: string): Promise<import('./types').WorkspaceSnapshot>
  selectWorkspaceDirectory(): Promise<string | null>
  selectLinkedFolderPath(): Promise<string | null>
  submitToolApproval(token: string, approved: boolean, answer?: string): Promise<void>
  proposeCodeEdits(root: string, edits: CodeEdit[]): Promise<CodeEditProposal>
  applyCodeEdits(root: string, edits: CodeEdit[], approvalToken: string): Promise<any>
  listen<T>(event: string, handler: (event: { payload: T }) => void): Promise<() => void>
  readClipboardImage(): Promise<string | null>
  listGitCheckpoints(chatId: string): Promise<GitCheckpoint[]>
  rollbackGitCheckpoint(chatId: string, step: number, workspacePath?: string): Promise<{ status: string; message: string }>
  undoGitCheckpoint(workspacePath?: string): Promise<{ status: string; message: string }>
  readWorkspaceFile(path: string, workspacePath?: string): Promise<string>
  readWorkspaceImage(path: string, workspacePath: string): Promise<string>
  readWorkspaceMedia(path: string, workspacePath: string): Promise<import('./types').WorkspaceMediaSource>
  openExternal(url: string): Promise<any>
  testMcpConnection(
    url: string,
    headers?: Record<string, string>,
  ): Promise<{ ok: boolean; error?: string; server_info?: any; tools_count?: number; tools?: any[] }>
}

/** The small workspace interface shared renderer modules cross. */
export type WorkspacePlatform = Pick<
  MintPlatformApi,
  | 'getWorkspaceSnapshot'
  | 'getWorkspaceGitDiff'
  | 'getGitBranchInfo'
  | 'switchGitBranch'
  | 'createGitBranch'
  | 'checkoutRemoteGitBranch'
  | 'getGitGraph'
  | 'createWorkspaceFile'
  | 'createWorkspaceFolder'
  | 'saveWorkspaceFile'
  | 'deleteWorkspaceItem'
  | 'moveWorkspaceItem'
  | 'startHtmlPreview'
  | 'listWorkspaceHistory'
  | 'undoWorkspaceAction'
>

let workspaceAdapter: WorkspacePlatform | undefined
type RuntimeOperation = (...args: any[]) => any
export type RendererAdapter = MintPlatformApi & {
  APP_ICON_PATH: string
  resolveAvatarUrl: RuntimeOperation
  fetchProviderModels: RuntimeOperation
  fetchImageProviderModels: RuntimeOperation
  fetchVideoProviderModels: RuntimeOperation
  reauthMcpServer: RuntimeOperation
  listMcpServerTools: RuntimeOperation
  listCronJobs: RuntimeOperation
  addCronJob: RuntimeOperation
  updateCronJob: RuntimeOperation
  removeCronJob: RuntimeOperation
  setCronJobEnabled: RuntimeOperation
  listLinkedFolders: RuntimeOperation
  addLinkedFolder: RuntimeOperation
  updateLinkedFolderDescription: RuntimeOperation
  removeLinkedFolder: RuntimeOperation
  linkedFolderStatus: RuntimeOperation
  refreshLinkedFolder: RuntimeOperation
  listLinkedFolderNotes: RuntimeOperation
  readLinkedFolderNote: RuntimeOperation
  openLinkedFolderNote: RuntimeOperation
  startLiveSession: RuntimeOperation
  sendLiveAudioChunk: RuntimeOperation
  stopLiveSession: RuntimeOperation
  generateVideo: RuntimeOperation
  getVideoGenProviders: RuntimeOperation
  convertFileSrc: RuntimeOperation
  setActiveModel: RuntimeOperation
  selectWorkspaceDirectory: RuntimeOperation
  selectLinkedFolderPath: RuntimeOperation
  isTauriRuntime: RuntimeOperation
}
let rendererAdapter: RendererAdapter | undefined

/** Install the runtime implementation used by shared renderer modules. */
export function installRendererPlatform(adapter: RendererAdapter): void {
  rendererAdapter = adapter
}

function requireRendererPlatform(): RendererAdapter {
  if (!rendererAdapter) throw new Error('Renderer platform adapter has not been installed.')
  return rendererAdapter
}

function operation<Key extends keyof RendererAdapter>(name: Key): RendererAdapter[Key] {
  return ((...args: any[]) => {
    const implementation = requireRendererPlatform()[name]
    if (typeof implementation !== 'function') throw new Error(`Platform operation is unavailable: ${name}`)
    return (implementation as RuntimeOperation)(...args)
  }) as RendererAdapter[Key]
}

/** Authentication and profile seam. */
export const authPlatform = {
  authRegister: operation('authRegister'), authLogin: operation('authLogin'),
  authLogout: operation('authLogout'), authGetCurrentUser: operation('authGetCurrentUser'),
  authUploadAvatar: operation('authUploadAvatar'), resolveAvatarUrl: operation('resolveAvatarUrl'),
}

/** Conversation transport, persistence, live voice, and checkpoint seam. */
export const conversationPlatform = {
  getConversationSources: operation('getConversationSources'), saveSourceAttachments: operation('saveSourceAttachments'),
  clearChatHistory: operation('clearChatHistory'), truncateInteractionsFrom: operation('truncateInteractionsFrom'), deleteChatSession: operation('deleteChatSession'),
  renameChatSession: operation('renameChatSession'), getRecentInteractions: operation('getRecentInteractions'),
  getConversationSnapshot: operation('getConversationSnapshot'), getConversationChanges: operation('getConversationChanges'),
  saveSystemInteraction: operation('saveSystemInteraction'), listChatSessions: operation('listChatSessions'), pendingCompanionChat: operation('pendingCompanionChat'),
  updateChatSessionWorkspace: operation('updateChatSessionWorkspace'),
  saveInteractionAgentActivity: operation('saveInteractionAgentActivity'), streamChatMessage: operation('streamChatMessage'),
  cancelChatMessage: operation('cancelChatMessage'), submitToolApproval: operation('submitToolApproval'),
  listen: operation('listen'), readClipboardImage: operation('readClipboardImage'), getTtsUrls: operation('getTtsUrls'), speechRequest: operation('speechRequest'),
  startLiveSession: operation('startLiveSession'), sendLiveAudioChunk: operation('sendLiveAudioChunk'),
  stopLiveSession: operation('stopLiveSession'), listGitCheckpoints: operation('listGitCheckpoints'),
  rollbackGitCheckpoint: operation('rollbackGitCheckpoint'), undoGitCheckpoint: operation('undoGitCheckpoint'),
}

export interface WikiProfile {
  name: string
  preferences: string
  updatedAt: string
}

export interface WikiPageSummary {
  path: string
  title: string
  summary: string
  scope: string
  tags: string[]
  updatedAt: string
  isRepoLocal?: boolean
}

export interface WikiPage extends WikiPageSummary {
  rawContent: string
  body: string
}

export interface WikiInboxItem {
  id: string
  agentId?: string | null
  workspace?: string | null
  createdAt: string
  content: string
}

export interface WikiOverview {
  wikiPath: string
  repoWikiPath?: string | null
  profile: WikiProfile
  pages: WikiPageSummary[]
  inbox: WikiInboxItem[]
  recentLog: string[]
}

/** Models, skills, agents, MCP, schedules, linked folders, and slash commands. */
export const catalogPlatform = {
  fetchProviderModels: operation('fetchProviderModels'), listLearnedSkills: operation('listLearnedSkills'),
  addLearnedSkill: operation('addLearnedSkill'), deleteLearnedSkill: operation('deleteLearnedSkill'),
  detectSystemTools: operation('detectSystemTools'), listMcpServerTools: operation('listMcpServerTools'),
  testMcpConnection: operation('testMcpConnection'), reauthMcpServer: operation('reauthMcpServer'),
  listSubagents: operation('listSubagents'), saveSubagent: operation('saveSubagent'),
  deleteSubagent: operation('deleteSubagent'), getProfileValue: operation('getProfileValue'),
  setProfileValue: operation('setProfileValue'), listCronJobs: operation('listCronJobs'),
  wikiOverview: operation('wikiOverview'), wikiReadPage: operation('wikiReadPage'),
  wikiWritePage: operation('wikiWritePage'), wikiDeletePage: operation('wikiDeletePage'),
  wikiSaveProfile: operation('wikiSaveProfile'), wikiIngest: operation('wikiIngest'),
  wikiLint: operation('wikiLint'), wikiPromoteInbox: operation('wikiPromoteInbox'),
  wikiOpenFolder: operation('wikiOpenFolder'),
  addCronJob: operation('addCronJob'), updateCronJob: operation('updateCronJob'), removeCronJob: operation('removeCronJob'),
  setCronJobEnabled: operation('setCronJobEnabled'), listLinkedFolders: operation('listLinkedFolders'),
  addLinkedFolder: operation('addLinkedFolder'), updateLinkedFolderDescription: operation('updateLinkedFolderDescription'), removeLinkedFolder: operation('removeLinkedFolder'),
  linkedFolderStatus: operation('linkedFolderStatus'), refreshLinkedFolder: operation('refreshLinkedFolder'),
  listLinkedFolderNotes: operation('listLinkedFolderNotes'), readLinkedFolderNote: operation('readLinkedFolderNote'),
  openLinkedFolderNote: operation('openLinkedFolderNote'),
  runSlashCommand: operation('runSlashCommand'),
}

/** Image and video generation and saved media seam. */
export const mediaPlatform = {
  readMcpArtifact: operation('readMcpArtifact'),
  generateImages: operation('generateImages'), getImageGenProviders: operation('getImageGenProviders'),
  fetchImageProviderModels: operation('fetchImageProviderModels'), listSavedPictures: operation('listSavedPictures'),
  generateVideo: operation('generateVideo'), getVideoGenProviders: operation('getVideoGenProviders'),
  fetchVideoProviderModels: operation('fetchVideoProviderModels'), convertFileSrc: operation('convertFileSrc'),
}

/** Runtime capabilities and native picker seam. */
export const backgroundPlatform = {
  list: operation("listBackgroundJobs"),
  output: operation("getBackgroundJob"),
  stop: operation("stopBackgroundJob"),
  delete: operation("deleteBackgroundJob"),
}

export const worktreeTasksPlatform = {
  list: operation("listWorktreeTasks"),
  start: operation("startWorktreeTask"),
  diff: operation("getWorktreeTaskDiff"),
  merge: operation("mergeWorktreeTask"),
  discard: operation("discardWorktreeTask"),
  cancel: operation("cancelWorktreeTask"),
}

export const gitOpsPlatform = {
  suggestCommitMessage: operation("suggestCommitMessage"),
  commit: operation("gitCommitWorkspace"),
  push: operation("gitPushWorkspace"),
}

export const runtimePlatform = {
  appIconPath: () => String(requireRendererPlatform().APP_ICON_PATH ?? '/assets/icon.png'),
  getRuntimeStatus: operation('getRuntimeStatus'), setActiveModel: operation('setActiveModel'),
  discoverEnvironment: (): Promise<EnvironmentDiscovery> => {
    const platform = requireRendererPlatform()
    return platform.discoverEnvironment
      ? platform.discoverEnvironment()
      : Promise.resolve({ hasConfiguredProvider: true, detected: [] })
  },
  testBridgeConnection: (channel: string): Promise<{ ok: boolean; detail: string }> => {
    const platform = requireRendererPlatform()
    return platform.testBridgeConnection
      ? platform.testBridgeConnection(channel)
      : Promise.resolve({ ok: false, detail: 'Not supported in this environment' })
  },
  getProviderAuthStatus: (): Promise<ProviderAuthStatus[]> => {
    const platform = requireRendererPlatform()
    return platform.getProviderAuthStatus
      ? platform.getProviderAuthStatus()
      : Promise.resolve([])
  },
  getProviderUsage: (forceRefresh = false): Promise<ProviderUsageReport> => {
    const platform = requireRendererPlatform()
    return platform.getProviderUsage
      ? platform.getProviderUsage(forceRefresh)
      : Promise.resolve({ providers: [], fetchedAt: 0 })
  },
  getUsageAnalytics: (days = 30, provider?: string): Promise<UsageAnalyticsReport> => {
    const platform = requireRendererPlatform()
    return platform.getUsageAnalytics
      ? platform.getUsageAnalytics(days, provider)
      : Promise.resolve({
          days,
          totalCostUsd: 0,
          totalSessions: 0,
          totalTurns: 0,
          totals: {
            inputTokens: 0,
            outputTokens: 0,
            cachedTokens: 0,
            thinkingTokens: 0,
            totalTokens: 0,
            uncachedTokens: 0,
          },
          byProvider: [],
          byModel: [],
          daily: [],
          firstRecordedAt: null,
          generatedAt: 0,
        })
  },
  startProviderOAuth: (provider: string): Promise<ProviderAuthStatus> => {
    const platform = requireRendererPlatform()
    if (!platform.startProviderOAuth) {
      return Promise.reject(new Error('Provider OAuth is not supported in this environment'))
    }
    return platform.startProviderOAuth(provider)
  },
  beginProviderOAuth: (provider: string, openBrowser?: boolean): Promise<OAuthSessionStart> => {
    const platform = requireRendererPlatform()
    if (!platform.beginProviderOAuth) {
      return Promise.reject(new Error('Split OAuth session is not supported in this environment'))
    }
    return platform.beginProviderOAuth(provider, openBrowser)
  },
  pollProviderOAuth: (sessionId: string): Promise<OAuthSessionPollResult> => {
    const platform = requireRendererPlatform()
    if (!platform.pollProviderOAuth) {
      return Promise.resolve({ state: 'not_found' })
    }
    return platform.pollProviderOAuth(sessionId)
  },
  completeProviderOAuthManual: (sessionId: string, callbackInput: string): Promise<ProviderAuthStatus> => {
    const platform = requireRendererPlatform()
    if (!platform.completeProviderOAuthManual) {
      return Promise.reject(new Error('Manual OAuth completion is not supported in this environment'))
    }
    return platform.completeProviderOAuthManual(sessionId, callbackInput)
  },
  refreshProviderOAuth: (provider: string): Promise<ProviderAuthStatus> => {
    const platform = requireRendererPlatform()
    if (!platform.refreshProviderOAuth) {
      return Promise.reject(new Error('Token refresh is not supported in this environment'))
    }
    return platform.refreshProviderOAuth(provider)
  },
  disconnectProviderOAuth: (provider: string): Promise<ProviderDisconnectResult> => {
    const platform = requireRendererPlatform()
    return platform.disconnectProviderOAuth
      ? platform.disconnectProviderOAuth(provider)
      : Promise.resolve({ removedLocal: false, revokedRemotely: false, detail: 'Not supported' })
  },
  testProviderConnection: (provider: string, authMethod?: string): Promise<ProviderConnectionTestResult> => {
    const platform = requireRendererPlatform()
    return platform.testProviderConnection
      ? platform.testProviderConnection(provider, authMethod)
      : Promise.resolve({ ok: false, provider, authMethod: authMethod || 'api_key', detail: 'Not supported' })
  },
  selectWorkspaceDirectory: operation('selectWorkspaceDirectory'), selectLinkedFolderPath: operation('selectLinkedFolderPath'),
  isTauriRuntime: operation('isTauriRuntime'), readWorkspaceFile: operation('readWorkspaceFile'), readWorkspaceImage: operation('readWorkspaceImage'), readWorkspaceMedia: operation('readWorkspaceMedia'),
  openExternal: operation('openExternal'),
}

export interface DetectedCliInfo {
  binary: string
  installed: boolean
  path?: string | null
  version?: string | null
}

export interface OAuthSessionStart {
  sessionId: string
  provider: string
  authorizeUrl: string
  redirectUri: string
  expiresAt: number
  loopbackActive: boolean
}

export type OAuthSessionPollResult =
  | { state: 'pending'; expiresAt?: number }
  | { state: 'completed'; status?: ProviderAuthStatus | null }
  | { state: 'failed'; error: string }
  | { state: 'not_found' }

export interface ProviderDisconnectResult {
  removedLocal: boolean
  revokedRemotely: boolean
  detail: string
}

export interface ProviderAuthStatus {
  provider: string
  authMethod: string
  supportedMethods: string[]
  oauthConnected: boolean
  accountLabel?: string | null
  source?: string | null
  expiresAt?: number | null
  cli: DetectedCliInfo
  ready: boolean
  summary: string
}

export interface ProviderConnectionTestResult {
  ok: boolean
  provider: string
  authMethod: string
  detail: string
}

export interface UsageBucket {
  id: string
  name: string
  window: string
  remainingFraction: number
  resetTime?: string | null
  resetInLabel?: string | null
  detail?: string | null
}

export interface UsageGroup {
  name: string
  description?: string | null
  buckets: UsageBucket[]
}

export interface CliUsageWindowSummary {
  label: string
  sessions: number
  prompts: number
  steps: number
  inputTokens: number
  outputTokens: number
  reasoningTokens: number
  cacheReadTokens: number
  totalTokens: number
  cacheHitPct: number
  costUsd: number
}

export interface CliUsageModelRow {
  model: string
  steps: number
  totalTokens: number
  cacheHitPct: number
  costUsd: number
}

export interface CliUsageSummary {
  today: CliUsageWindowSummary
  last7d: CliUsageWindowSummary
  topModels: CliUsageModelRow[]
}

export interface ProviderQuotaCard {
  provider: string
  label: string
  authMethod: string
  source: string
  groups: UsageGroup[]
  stats?: CliUsageSummary | null
  error?: string | null
}

export interface ProviderUsageReport {
  providers: ProviderQuotaCard[]
  fetchedAt: number
}

export interface UsageTotals {
  inputTokens: number
  outputTokens: number
  cachedTokens: number
  thinkingTokens: number
  totalTokens: number
  uncachedTokens: number
}

export interface ProviderUsageBreakdown {
  provider: string
  label: string
  costUsd: number
  costSharePct: number
  totalTokens: number
  inputTokens: number
  outputTokens: number
  turns: number
}

export interface DailyProviderSlice {
  costUsd: number
  totalTokens: number
  turns: number
}

export interface DailyUsageBucket {
  dateKey: string
  totalCostUsd: number
  totalTokens: number
  byProvider: Record<string, DailyProviderSlice>
}

export interface ModelUsageBreakdown {
  provider: string
  model: string
  costUsd: number
  costSharePct: number
  totalTokens: number
  inputTokens: number
  outputTokens: number
  cachedTokens: number
  thinkingTokens: number
  turns: number
}

export interface UsageAnalyticsReport {
  days: number
  totalCostUsd: number
  totalSessions: number
  totalTurns: number
  totals: UsageTotals
  byProvider: ProviderUsageBreakdown[]
  byModel?: ModelUsageBreakdown[]
  daily: DailyUsageBucket[]
  firstRecordedAt?: number | null
  generatedAt?: number
}

/** Install the Desktop or Web adapter before rendering the application. */
export function installWorkspacePlatform(adapter: WorkspacePlatform): void {
  workspaceAdapter = adapter
}

function requireWorkspacePlatform(): WorkspacePlatform {
  if (!workspaceAdapter) {
    throw new Error('Workspace platform adapter has not been installed.')
  }
  return workspaceAdapter
}

/** One seam for workspace and Git behavior used by shared renderer modules. */
export const workspacePlatform: WorkspacePlatform = {
  getWorkspaceSnapshot: (...args) => requireWorkspacePlatform().getWorkspaceSnapshot(...args),
  getWorkspaceGitDiff: (...args) => requireWorkspacePlatform().getWorkspaceGitDiff(...args),
  getGitBranchInfo: (...args) => requireWorkspacePlatform().getGitBranchInfo(...args),
  switchGitBranch: (...args) => requireWorkspacePlatform().switchGitBranch(...args),
  createGitBranch: (...args) => requireWorkspacePlatform().createGitBranch(...args),
  checkoutRemoteGitBranch: (...args) => requireWorkspacePlatform().checkoutRemoteGitBranch(...args),
  getGitGraph: (...args) => requireWorkspacePlatform().getGitGraph(...args),
  createWorkspaceFile: (...args) => requireWorkspacePlatform().createWorkspaceFile(...args),
  saveWorkspaceFile: (...args) => requireWorkspacePlatform().saveWorkspaceFile(...args),
  createWorkspaceFolder: (...args) => requireWorkspacePlatform().createWorkspaceFolder(...args),
  deleteWorkspaceItem: (...args) => requireWorkspacePlatform().deleteWorkspaceItem(...args),
  moveWorkspaceItem: (...args) => requireWorkspacePlatform().moveWorkspaceItem(...args),
  startHtmlPreview: (...args) => requireWorkspacePlatform().startHtmlPreview(...args),
  listWorkspaceHistory: (...args) => requireWorkspacePlatform().listWorkspaceHistory(...args),
  undoWorkspaceAction: (...args) => requireWorkspacePlatform().undoWorkspaceAction(...args),
}

export const modsPlatform = { operation: operation("modsOperation") }

export const libraryPlatform: Pick<MintPlatformApi, 'listLibrary' | 'getLibraryItem' | 'setLibraryTrashed' | 'removeLibraryItem' | 'readLibraryFile'> = {
 listLibrary: operation('listLibrary'), getLibraryItem: operation('getLibraryItem'),
 removeLibraryItem: operation('removeLibraryItem'), setLibraryTrashed: operation('setLibraryTrashed'), readLibraryFile: operation('readLibraryFile'),
}

export const coopPlatform: import('./coop/transport').CoopTransport = {
  coopListAgents: operation('coopListAgents'),
  coopSaveAgent: operation('coopSaveAgent'),
  coopDeleteAgent: operation('coopDeleteAgent'),
  coopImportSubagent: operation('coopImportSubagent'),
  coopListRooms: operation('coopListRooms'),
  coopSaveRoom: operation('coopSaveRoom'),
  coopDeleteRoom: operation('coopDeleteRoom'),
  coopOpenDm: operation('coopOpenDm'),
  coopListSessions: operation('coopListSessions'),
  coopCreateSession: operation('coopCreateSession'),
  coopRenameSession: operation('coopRenameSession'),
  coopDeleteSession: operation('coopDeleteSession'),
  coopListMessages: operation('coopListMessages'),
  coopStreamMessage: operation('coopStreamMessage'),
  coopCancelRun: operation('coopCancelRun'),
}

export const subagentPlatform: SubagentLiveTransport = {
  subagentsListLive: operation('subagentsListLive'),
  subagentsGetLive: operation('subagentsGetLive'),
  subagentsStopLive: operation('subagentsStopLive'),
  subagentsMessageLive: operation('subagentsMessageLive'),
  subscribeLiveSubagents: operation('subscribeLiveSubagents'),
}
