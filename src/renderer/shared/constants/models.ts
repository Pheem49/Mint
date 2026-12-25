/**
 * shared/constants/models.ts
 * Canonical AI model lists — single source of truth for both Desktop and Web renderers.
 *
 * To add or update models, edit only this file.
 * Both src/components/ChatPanel.tsx and src-web/components/ChatPanel.tsx
 * import from here via their respective re-export files.
 */

export const GEMINI_MODELS = [
  'gemini-3.6-flash',
  'gemini-3.5-flash',
  'gemini-3.5-flash-lite',
  'gemini-3.1-flash-lite',
  'gemini-2.5-flash',
] as const

/** Models for the Gemini Live realtime voice feature — kept separate since these are
 *  native-audio/live-specific model ids, not the regular text chat model list above.
 *  gemini-2.5-flash-native-audio-preview-12-2025 needs no special access as of writing;
 *  gemini-3.1-flash-live-preview requires requesting allowlist access from Google first.
 *  gemini-3.1-flash-tts-preview is deliberately excluded — it's a generateContent-only TTS
 *  model, not a Live/BidiGenerateContent model, and can't work with this feature at all. */
export const GEMINI_LIVE_MODELS = [
  'gemini-2.5-flash-native-audio-preview-12-2025',
  'gemini-3.1-flash-live-preview',
] as const

/** Prebuilt voices Gemini Live's `speechConfig.voiceConfig.prebuiltVoiceConfig` accepts. */
export const GEMINI_LIVE_VOICES = [
  'Puck',
  'Charon',
  'Kore',
  'Fenrir',
  'Aoede',
  'Leda',
  'Orus',
  'Zephyr',
] as const

export const OPENAI_MODELS = [
  'gpt-5.6-sol',
  'gpt-5.6-terra',
  'gpt-5.6-luna',
  'gpt-5.5-thinking',
  'gpt-5.5-pro',
] as const

export const ANTHROPIC_MODELS = [
  'claude-sonnet-5',
  'claude-opus-5',
  'claude-sonnet-4.6',
  'claude-opus-4.8',
  'claude-haiku-4.5',
] as const

export const OPENCODE_MODELS = [
  'opencode/big-pickle',
  'opencode/deepseek-v4.1-flash-free',
  'opencode/mimo-v2.6-flash-free',
] as const

export const OPENROUTER_MODELS = [
  'openai/gpt-5.6-terra',
  'anthropic/claude-sonnet-5',
  'google/gemini-3.6-flash',
  'x-ai/grok-4.5',
  'deepseek/deepseek-v4-pro',
] as const

export const OPENROUTER_POPULAR_MODELS = [
  'anthropic/claude-3.7-sonnet',
  'anthropic/claude-3.5-sonnet',
  'openai/gpt-4o',
  'openai/gpt-4o-mini',
  'deepseek/deepseek-r1',
  'deepseek/deepseek-chat',
  'google/gemini-2.5-flash',
  'google/gemini-2.5-pro',
  'meta-llama/llama-3.3-70b-instruct',
  'qwen/qwen-2.5-72b-instruct',
] as const

export function isFreeModel(modelId: string): boolean {
  if (!modelId) return false
  const lower = modelId.toLowerCase()
  return (
    lower.endsWith(':free')
    || lower.includes(':free')
    || lower.endsWith('-free')
    || lower === 'big-pickle'
    || lower === 'opencode/big-pickle'
  )
}

export const DEEPSEEK_MODELS = [
  'deepseek-flash',
  'deepseek-v4-pro',
  'deepseek-chat',
  'deepseek-reasoner',
] as const

export const HF_MODELS = [
  'Qwen/Qwen3.6-27B',
  'deepseek-ai/DeepSeek-V4-Flash',
  'google/gemma-3-27b-it',
  'meta-llama/Llama-3.3-70B-Instruct',
  'microsoft/phi-4',
  'zai-org/GLM-5.2-FP8',
  'mistralai/Mistral-Large-Instruct',
  'openai/gpt-oss-120b',
] as const

export const LOCAL_MODELS = [
  'local-model',
  'Qwen/Qwen2.5-7B-Instruct-GGUF',
  'meta-llama/Llama-3.2-3B-Instruct-GGUF',
  'lmstudio-community/gemma-2-9b-it-GGUF',
] as const

/** Mutable list — populated at runtime via Ollama API */
export const OLLAMA_MODELS: string[] = []

/** Map from provider key → model list for easy lookup */
export const PROVIDER_MODELS = {
  gemini: GEMINI_MODELS,
  openai: OPENAI_MODELS,
  opencode: OPENCODE_MODELS,
  anthropic: ANTHROPIC_MODELS,
  openrouter: OPENROUTER_MODELS,
  deepseek: DEEPSEEK_MODELS,
  huggingface: HF_MODELS,
  local_openai: LOCAL_MODELS,
  ollama: OLLAMA_MODELS,
} as const

export const IMAGE_STUDIO_MODELS = {
  agy: [
    { value: 'image-generator', label: 'image-generator subagent' },
  ],
  nanobanana: [
    { value: 'gemini-3.1-flash-image', label: 'Gemini 3.1 Flash Image (Default)' },
    { value: 'gemini-3-pro-image',     label: 'Gemini 3 Pro Image' },
    { value: 'gemini-2.5-flash-image', label: 'Gemini 2.5 Flash Image' },
  ],
  bfl: [
    { value: 'flux-pro-1.1',       label: 'FLUX 1.1 Pro (Default)' },
    { value: 'flux-pro-1.1-ultra', label: 'FLUX 1.1 Pro Ultra' },
    { value: 'flux-pro',           label: 'FLUX Pro' },
    { value: 'flux-dev',           label: 'FLUX Dev' },
    { value: 'flux-schnell',       label: 'FLUX Schnell' },
    { value: 'flux-kontext-pro',   label: 'FLUX Kontext Pro' },
    { value: 'flux-kontext-max',   label: 'FLUX Kontext Max' },
    { value: 'flux-fill-pro',      label: 'FLUX Fill Pro' },
  ],
  dalle: [
    { value: 'gpt-image-1', label: 'GPT Image 1 (Default)' },
    { value: 'dall-e-3',    label: 'DALL·E 3' },
  ],
  stability: [
    { value: 'ultra',             label: 'Stable Image Ultra (Default)' },
    { value: 'core',              label: 'Stable Image Core' },
    { value: 'sd3.5-large',       label: 'SD3.5 Large' },
    { value: 'sd3.5-large-turbo', label: 'SD3.5 Large Turbo' },
    { value: 'sd3-medium',        label: 'SD3 Medium' },
  ],
  ideogram: [
    { value: 'V_3',       label: 'Ideogram V3 (Default)' },
    { value: 'V_2',       label: 'Ideogram V2' },
    { value: 'V_2_TURBO', label: 'Ideogram V2 Turbo' },
  ],
  replicate: [
    { value: 'black-forest-labs/flux-1.1-pro',    label: 'FLUX 1.1 Pro (Default)' },
    { value: 'black-forest-labs/flux-kontext-pro',label: 'FLUX Kontext Pro' },
    { value: 'black-forest-labs/flux-fill-pro',   label: 'FLUX Fill Pro' },
    { value: 'black-forest-labs/flux-schnell',    label: 'FLUX Schnell' },
    { value: 'stability-ai/sdxl',                 label: 'SDXL' },
    { value: 'timbrooks/instruct-pix2pix',        label: 'InstructPix2Pix' },
  ],
}

export const VEO_STUDIO_MODELS = {
  veo: [
    { value: 'veo-3.1-generate-preview',      label: 'Veo 3.1 Generate Preview (Default)' },
    { value: 'veo-3.1-fast-generate-preview', label: 'Veo 3.1 Fast Generate Preview' },
    { value: 'veo-3.1-lite-generate-preview', label: 'Veo 3.1 Lite Generate Preview' },
    { value: 'veo-2.0-generate-001',          label: 'Veo 2.0 Generate' },
  ],
}

/**
 * Wiring for the image-gen provider picker in Settings: the provider id it
 * uses (which calls NanoBanana "gemini") -> its IMAGE_STUDIO_MODELS list key
 * and the config field that stores its default model. Keep it here next to
 * the model lists rather than inline in the settings component.
 */
export const IMAGE_GEN_PROVIDER_MODELS: Record<
  string,
  { listKey: keyof typeof IMAGE_STUDIO_MODELS; configField: string }
> = {
  gemini:    { listKey: 'nanobanana', configField: 'nanobananaModel' },
  dalle:     { listKey: 'dalle',      configField: 'dalleModel' },
  stability: { listKey: 'stability',  configField: 'stabilityModel' },
  ideogram:  { listKey: 'ideogram',   configField: 'ideogramModel' },
  replicate: { listKey: 'replicate',  configField: 'replicateModel' },
  bfl:       { listKey: 'bfl',        configField: 'bflModel' },
}

export interface ModelMeta {
  description: string
  contextWindow: string
  supportsThinking: boolean
}

export const MODEL_METADATA: Record<string, ModelMeta> = {
  // Gemini
  'gemini-2.5-flash': {
    description: 'Google ultra-fast multimodal model with adaptive reasoning and high efficiency.',
    contextWindow: '1M Context',
    supportsThinking: true,
  },
  'gemini-2.5-pro': {
    description: 'Google advanced flagship model for complex coding, mathematical reasoning, and multimodal analysis.',
    contextWindow: '2M Context',
    supportsThinking: true,
  },
  'gemini-3.6-flash': {
    description: 'Next-gen Gemini Flash model with enhanced tool use and native speed.',
    contextWindow: '1M Context',
    supportsThinking: true,
  },
  'gemini-3.5-flash': {
    description: 'High-throughput Gemini reasoning model for fast agentic workflows.',
    contextWindow: '1M Context',
    supportsThinking: true,
  },
  'gemini-3.5-flash-lite': {
    description: 'Ultra-lightweight Gemini model optimized for latency and quick queries.',
    contextWindow: '1M Context',
    supportsThinking: true,
  },
  'gemini-3.1-flash-lite': {
    description: 'Compact high-speed Gemini variant for real-time applications.',
    contextWindow: '1M Context',
    supportsThinking: true,
  },

  // Gemini Image Generation (Nano Banana)
  'nano-banana-pro-preview': {
    description: 'Google Gemini Nano Banana Pro model for AI image generation and photo editing.',
    contextWindow: '32K Context',
    supportsThinking: false,
  },
  'gemini-nano-banana-2.1': {
    description: 'Google Gemini Nano Banana 2.1 model for fast image generation and visual editing.',
    contextWindow: '32K Context',
    supportsThinking: false,
  },

  // Anthropic Claude
  'claude-sonnet-5': {
    description: 'Anthropic flagship hybrid model with extended thinking and deep coding comprehension.',
    contextWindow: '200K Context',
    supportsThinking: true,
  },
  'claude-opus-5': {
    description: 'Anthropic frontier model for state-of-the-art reasoning, analysis, and architecture.',
    contextWindow: '200K Context',
    supportsThinking: true,
  },
  'claude-sonnet-4.6': {
    description: 'High-intelligence Claude model optimized for precise software engineering.',
    contextWindow: '200K Context',
    supportsThinking: true,
  },
  'claude-opus-4.8': {
    description: 'Heavyweight reasoning model designed for complex multi-turn logic.',
    contextWindow: '200K Context',
    supportsThinking: true,
  },
  'claude-haiku-4.5': {
    description: 'Fast and responsive Claude model for lightweight conversational turns.',
    contextWindow: '200K Context',
    supportsThinking: true,
  },

  // OpenAI
  'gpt-6-luna': {
    description: 'Latest OpenAI GPT-6 Luna model for coding, reasoning, and agentic tool use.',
    contextWindow: '272K Context',
    supportsThinking: true,
  },
  'gpt-5.6-terra': {
    description: 'Balanced frontier OpenAI model with robust multi-step reasoning capabilities.',
    contextWindow: '128K Context',
    supportsThinking: true,
  },
  'gpt-5.6-luna': {
    description: 'Next-generation versatile model for coding, creative synthesis, and tool use.',
    contextWindow: '128K Context',
    supportsThinking: true,
  },
  'gpt-5.6-sol': {
    description: 'High-performance OpenAI model designed for deep analysis and problem solving.',
    contextWindow: '128K Context',
    supportsThinking: true,
  },
  'gpt-5.5-thinking': {
    description: 'OpenAI dedicated thinking model with extended chain-of-thought processing.',
    contextWindow: '128K Context',
    supportsThinking: true,
  },
  'gpt-5.5-pro': {
    description: 'Flagship OpenAI model with high instruction precision and broad domain mastery.',
    contextWindow: '128K Context',
    supportsThinking: true,
  },
  'gpt-4o': {
    description: 'OpenAI versatile multimodal model for text, vision, and high-speed chat.',
    contextWindow: '128K Context',
    supportsThinking: true,
  },
  'gpt-4o-mini': {
    description: 'Compact and fast OpenAI model for everyday conversational tasks.',
    contextWindow: '128K Context',
    supportsThinking: true,
  },

  // DeepSeek
  'deepseek-flash': {
    description: 'DeepSeek V4.1 Flash (1M context) supporting both thinking and fast non-thinking modes.',
    contextWindow: '1M Context',
    supportsThinking: true,
  },
  'deepseek-v4-flash': {
    description: 'High-throughput DeepSeek V4 Flash model supporting both thinking and non-thinking modes.',
    contextWindow: '1M Context',
    supportsThinking: true,
  },
  'deepseek-v4-pro': {
    description: 'Advanced DeepSeek V4 Pro model (1M context) featuring deep multilingual and coding reasoning.',
    contextWindow: '1M Context',
    supportsThinking: true,
  },
  'deepseek-reasoner': {
    description: 'DeepSeek native reasoning model (R1 / V3.2 thinking) with comprehensive chain-of-thought.',
    contextWindow: '128K Context',
    supportsThinking: true,
  },
  'deepseek-chat': {
    description: 'General-purpose DeepSeek conversational and coding model.',
    contextWindow: '128K Context',
    supportsThinking: true,
  },
}

/**
 * Returns true if the model is strictly a non-text/media/embedding model
 * (image generation, TTS, audio transcription, embeddings) that cannot use
 * Chain-of-Thought reasoning.
 */
export function isNonTextModel(modelId: string): boolean {
  const m = modelId.trim().toLowerCase()
  const clean = m.split('/').pop() || m
  return (
    clean.includes('banana') ||
    clean.includes('imagen') ||
    clean.includes('image') ||
    clean.includes('dall-e') ||
    clean.includes('flux') ||
    clean.includes('sdxl') ||
    clean.includes('sd3') ||
    clean.includes('ideogram') ||
    clean.includes('veo-') ||
    clean.includes('tts') ||
    clean.includes('whisper') ||
    clean.includes('embed') ||
    clean.includes('aqa') ||
    clean.includes('moderation') ||
    clean.includes('native-audio') ||
    clean.includes('-live-') ||
    clean.endsWith('-live')
  )
}

/**
 * Returns true if the provider & model expose a native API parameter for visible
 * reasoning tokens (e.g. Gemini 2.5+/3 thinkingConfig, DeepSeek V4/R1 thinking,
 * OpenAI o1/o3/o4/gpt-5 reasoning_effort, Claude 3.7/4/5 extended thinking).
 * Models where this returns false can still use Thinking via Prompt-based CoT (<think>).
 */
export function hasNativeThinkingSupport(modelId: string, provider?: string): boolean {
  if (isNonTextModel(modelId)) return false
  const p = (provider || '').trim().toLowerCase()
  const m = modelId.trim().toLowerCase()
  const clean = m.split('/').pop() || m

  if (clean.includes('gemini') || p === 'gemini') {
    return (
      clean.startsWith('gemini-2.5') ||
      clean.startsWith('gemini-3') ||
      clean.startsWith('gemini-4') ||
      clean.includes('opus-5') ||
      clean.includes('sonnet-5') ||
      clean.includes('fable-5') ||
      clean.includes('thinking')
    )
  }

  if (clean.includes('claude') || p === 'anthropic') {
    return (
      clean.includes('3-7') ||
      clean.includes('3.7') ||
      clean.includes('sonnet-4') ||
      clean.includes('opus-4') ||
      clean.includes('haiku-4') ||
      clean.includes('claude-4') ||
      clean.includes('sonnet-5') ||
      clean.includes('opus-5') ||
      clean.includes('fable-5') ||
      clean.includes('haiku-5') ||
      clean.includes('thinking')
    )
  }

  if (clean.includes('deepseek') || p === 'deepseek') {
    return (
      clean.includes('reasoner') ||
      clean.includes('r1') ||
      clean.includes('v4') ||
      clean.includes('flash') ||
      clean.includes('pro') ||
      clean.includes('thinking')
    )
  }

  if (
    clean.startsWith('o1') ||
    clean.startsWith('o3') ||
    clean.startsWith('o4') ||
    clean.startsWith('gpt-5') ||
    clean.startsWith('gpt-6')
  ) {
    return true
  }

  return (
    clean.includes('thinking') ||
    clean.includes('reason') ||
    clean.includes('qwq') ||
    clean.includes('r1') ||
    clean.includes('qwen3') ||
    clean.includes('glm-5') ||
    clean.includes('glm-4.5') ||
    clean.includes('grok-3-mini') ||
    clean.includes('grok-4')
  )
}

export function getModelMetadata(modelId: string, provider?: string): ModelMeta {
  const clean = modelId.trim()
  const lower = clean.toLowerCase()

  if (MODEL_METADATA[clean]) return MODEL_METADATA[clean]
  for (const [key, meta] of Object.entries(MODEL_METADATA)) {
    if (key.toLowerCase() === lower || lower.endsWith(key.toLowerCase())) {
      return meta
    }
  }

  // Smart heuristic defaults
  let contextWindow = '128K Context'
  if (lower.includes('gemini') || provider === 'gemini') {
    contextWindow = lower.includes('pro') ? '2M Context' : '1M Context'
  } else if (lower.includes('claude') || provider === 'anthropic') {
    contextWindow = '200K Context'
  } else if (lower.includes('deepseek-flash') || lower.includes('deepseek-v4')) {
    contextWindow = '1M Context'
  } else if (lower.includes('llama-3') || lower.includes('qwen')) {
    contextWindow = '128K Context'
  }

  const supportsThinking = !isNonTextModel(clean)
  const hasNative = hasNativeThinkingSupport(clean, provider)

  const description = !supportsThinking
    ? `${clean} is a specialized media or embedding model.`
    : hasNative
    ? `${clean} supports native multi-step reasoning and dynamic thinking effort.`
    : `${clean} is an optimized conversational model supporting prompted chain-of-thought reasoning.`

  return { description, contextWindow, supportsThinking }
}
