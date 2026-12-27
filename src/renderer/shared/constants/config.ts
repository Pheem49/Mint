import { DEFAULT_NOTIFICATION_SETTINGS } from '../utils/notificationSettings'
/**
 * shared/constants/config.ts
 * Canonical DEFAULT_CONFIG — single source of truth for Desktop UI and Web UI settings.
 */

export type ApprovalMode = 'ask' | 'acceptEdits' | 'auto'

/** Mirrors `mint_core::approval_policy::ApprovalMode`, which decides what each one allows. */
export const APPROVAL_MODES: Array<{ id: ApprovalMode; label: string; desc: string }> = [
  { id: 'ask', label: 'Ask first', desc: 'Asks before every change; read-only commands just run' },
  { id: 'acceptEdits', label: 'Accept edits', desc: 'Edits files in the workspace without asking' },
  { id: 'auto', label: 'Auto', desc: 'Also builds, tests and commits; asks about anything risky' },
]

export const SANDBOX_AUTO_ALLOW_DESC =
  'Runs commands confined to the workspace, with no network, without asking. They can still change files in it.'

export const DEFAULT_CONFIG = {
  notificationSettings: { ...DEFAULT_NOTIFICATION_SETTINGS },
  theme: 'dark',
  tuiTheme: 'dark' as 'system' | 'dark' | 'light',
  accentColor: '#10b981',
  textColor: '#f8fafc',
  systemTextColor: '#f8fafc',
  chatTextColor: '#f8fafc',
  customBgStart: '#0f172a',
  customBgEnd: '#1e1b4b',
  customPanelBg: '#1e293b',
  surfaceStyle: 'opaque' as 'opaque' | 'glass',
  glassBlur: 'none',
  reducedEffects: false,
  fontFamily: "ui-sans-serif, system-ui, sans-serif",
  fontDefaultVersion: 2,
  fontSize: '16px',
  typographyScaleVersion: 2,
  apiKey: '',
  aiProvider: 'gemini',
  geminiModel: 'gemini-2.5-flash' as string,
  geminiAuthMethod: 'api_key' as 'api_key' | 'oauth' | 'cli',
  geminiOAuthClientId: '',
  geminiOAuthClientSecret: '',
  openaiModel: 'gpt-5.6-luna' as string,
  openaiAuthMethod: 'api_key' as 'api_key' | 'cli',
  opencodeModel: '' as string,
  opencodeAuthMethod: 'cli' as 'api_key' | 'cli',
  openrouterModel: 'openai/gpt-5.6-terra' as string,
  deepseekModel: 'deepseek-v4-flash' as string,
  anthropicModel: 'claude-sonnet-5' as string,
  anthropicAuthMethod: 'api_key' as 'api_key' | 'cli',
  ollamaModel: 'llama3:latest' as string,
  temperature: null as number | null,
  modelTemperatures: {} as Record<string, number>,
  thinkingEnabled: true,
  thinkingEffort: 'medium' as 'low' | 'medium' | 'high' | 'extra_high',
  modelThinkingConfigs: {} as Record<string, { enabled: boolean; effort: 'low' | 'medium' | 'high' | 'extra_high' }>,
  language: 'th-TH',
  enableVoiceReply: true,
  enableAgentCollaboration: false,
  swarmMaxParallel: 4,
  agentMaxSteps: 40,
  approvalMode: 'ask' as ApprovalMode,
  sandboxAutoAllow: false,
  autoSkillWriting: false,
  ttsProvider: 'google',
  ttsVolume: 1.0,
  ttsSpeed: 1.0,
  ttsPitch: 1.0,
  voiceMode: 'legacy',
  geminiLiveModel: 'gemini-2.5-flash-native-audio-preview-12-2025',
  geminiLiveVoice: 'Puck',
  showDesktopWidget: true,
  mcpServers: {} as Record<string, any>,
  hfModel: 'Qwen/Qwen3.6-27B' as string,
  localApiBaseUrl: '',
  localModelName: 'local-model' as string,
  ollamaHost: '',
  anthropicApiKey: '',
  openaiApiKey: '',
  opencodeApiKey: '',
  openrouterApiKey: '',
  deepseekApiKey: '',
  hfApiKey: '',
  bflApiKey: '',
  bflModel: 'flux-pro-1.1',
  browserExecutable: '',
  browserViewportWidth: 1440,
  browserViewportHeight: 900,
  enableHeadlessTaskQueue: false,
  enableAutoUpdate: false,
  updaterEndpoint: '',
  updaterPublicKey: '',
  telegramBotToken: '',
  enableTelegramBridge: false,
  bridgeRequireApproval: true,
  discordBotToken: '',
  enableDiscordBridge: false,
  slackBotToken: '',
  slackAppToken: '',
  enableSlackBridge: false,
  lineChannelAccessToken: '',
  lineChannelSecret: '',
  enableLineBridge: false,
  lineWebhookHost: '127.0.0.1',
  lineWebhookPort: 3000,
  whatsappCloudAccessToken: '',
  whatsappPhoneNumberId: '',
  whatsappVerifyToken: '',
  whatsappAppSecret: '',
  enableWhatsappBridge: false,
  whatsappWebhookHost: '127.0.0.1',
  whatsappWebhookPort: 3001,
  enableBridgeAckNotification: true,
  bridgeAckMessage: '[Mint Agent] Remote command received, processing...',
  gmailClientId: '',
  gmailClientSecret: '',

  // Search Engine Settings
  searchProvider: 'google' as string,
  braveSearchApiKey: '',
  googleSearchApiKey: '',
  googleSearchCx: '',
  searxngBaseUrl: '',
  
  // Image Generation Settings
  imageGenProvider: 'auto' as 'auto' | 'gemini' | 'dalle' | 'stability' | 'ideogram' | 'replicate' | 'bfl' | 'agy',
  stabilityApiKey: '',
  ideogramApiKey: '',
  replicateApiKey: '',
  // Default model per image provider (used when a generation request doesn't
  // override it). `bflModel` lives with the other bfl* fields above.
  nanobananaModel: 'gemini-3.1-flash-image',
  dalleModel: 'gpt-image-1',
  stabilityModel: 'ultra',
  ideogramModel: 'V_3',
  replicateModel: 'black-forest-labs/flux-1.1-pro',

  // Video Generation Settings
  videoGenProvider: 'veo' as 'veo',
  veoModel: 'veo-3.1-generate-preview' as string,

  // Multi-Agent Configuration
  agents: [
    {
      id: 'planner',
      name: 'Planner',
      provider: 'gemini',
      model: 'gemini-2.5-flash',
      apiKey: '',
      systemPrompt: 'You are the Lead Planning Agent. Break down user goals into clear executable steps.',
      systemInstruction: 'You are the Lead Planning Agent. Break down user goals into clear executable steps.',
      enabled: true,
      avatar: '🎯',
    },
    {
      id: 'coder',
      name: 'Coder',
      provider: 'openai',
      model: 'gpt-5.6-luna',
      apiKey: '',
      systemPrompt: 'You are the Senior Software Engineer. Implement features with clean code and tests.',
      systemInstruction: 'You are the Senior Software Engineer. Implement features with clean code and tests.',
      enabled: true,
      avatar: '💻',
    },
    {
      id: 'critic',
      name: 'Critic',
      provider: 'anthropic',
      model: 'claude-sonnet-5',
      apiKey: '',
      systemPrompt: 'You are the Security & Quality Auditor. Review code, find bugs, and suggest improvements.',
      systemInstruction: 'You are the Security & Quality Auditor. Review code, find bugs, and suggest improvements.',
      enabled: true,
      avatar: '🔍',
    },
  ],

  // Custom AI Providers
  customProviders: [] as any[],

  // Custom Model Selections per Provider
  customModelSelections: {} as Record<string, string>,

  // LLM Wiki directory; null uses <config dir>/wiki
  wikiPath: null as string | null,
}

export const migrateTuiTheme = <T extends Record<string, any>>(config: T): T & { tuiTheme: 'system' | 'dark' | 'light' } => {
  const legacyTheme = config.tuiTheme || config.theme
  const tuiTheme = legacyTheme === 'system' || legacyTheme === 'light' ? legacyTheme : 'dark'
  return { ...config, tuiTheme }
}

const PREVIOUS_DEFAULT_FONT = "'IBM Plex Sans Thai', 'Noto Sans Thai', 'Inter', ui-sans-serif, system-ui, sans-serif"

/**
 * Move saved selections for fonts that are no longer bundled to a local family.
 * Settings saves the default font like any other choice, so the previous default
 * moves to the system font once; choosing it again after that is kept.
 */
export function migrateFontFamily<T extends Record<string, any>>(config: T): T {
  const family = config.fontFamily
  if (!family) return config
  if (config.fontDefaultVersion !== 2) {
    const fontFamily = family === PREVIOUS_DEFAULT_FONT ? DEFAULT_CONFIG.fontFamily : family
    return migrateFontFamily({ ...config, fontFamily, fontDefaultVersion: 2 })
  }
  if (family === "'Noto Sans Thai', sans-serif" || family === "'Noto Sans Thai', 'Inter', ui-sans-serif, system-ui, sans-serif") {
    return { ...config, fontFamily: "'Noto Sans Thai', 'Inter', ui-sans-serif, system-ui, sans-serif" }
  }
  const retiredFamilies = [
    "'Prompt', sans-serif",
    "'Outfit', sans-serif",
    "'Inter', sans-serif",
    "'Sarabun', sans-serif",
    "'Kanit', sans-serif",
    "'Mitr', sans-serif",
    "'Mali', sans-serif",
    "'Mali', cursive",
  ]
  if (retiredFamilies.includes(family)) {
    return { ...config, fontFamily: DEFAULT_CONFIG.fontFamily }
  }
  return config
}

/**
 * Version 1 used 18px as the implicit default. Move that old default to the
 * denser 16px scale once, while preserving any size chosen after this update.
 */
export function migrateTypographyScale<T extends Record<string, any> | null | undefined>(config: T): T {
  if (!config || config.typographyScaleVersion === 2) return config
  return {
    ...config,
    fontSize: config.fontSize === '18px' ? '16px' : config.fontSize,
    typographyScaleVersion: 2,
  } as T
}
