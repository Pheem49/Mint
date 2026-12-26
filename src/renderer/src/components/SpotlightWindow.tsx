import React, { useEffect, useMemo, useRef, useState } from 'react'
import { Calculator, CloudSun, Code2, CornerDownLeft, Cpu, Globe, LoaderCircle, Mic, Music, Sparkles, Square, type LucideIcon } from 'lucide-react'
import '../css/spotlight.css'
import { evaluateArithmetic } from '../calculator'
import { applyTheme } from '../../shared/theme/themeManager'
import { useNativeVoiceInput } from '../../shared/utils/useNativeVoiceInput'

type SpotlightAction =
  | { type: 'open_url' | 'open_app' | 'clipboard_write'; target: string }
  | { type: 'chat'; query: string }

interface SpotlightItem {
  label: string
  /** What pressing Enter does, shown at the end of the row. */
  hint: string
  icon: LucideIcon
  action: SpotlightAction
}

const COMMANDS: SpotlightItem[] = [
  { label: 'YouTube', hint: 'Open website', icon: Globe, action: { type: 'open_url', target: 'https://youtube.com' } },
  { label: 'Facebook', hint: 'Open website', icon: Globe, action: { type: 'open_url', target: 'https://facebook.com' } },
  { label: 'Instagram', hint: 'Open website', icon: Globe, action: { type: 'open_url', target: 'https://instagram.com' } },
  { label: 'GitHub', hint: 'Open website', icon: Globe, action: { type: 'open_url', target: 'https://github.com' } },
  { label: 'Spotify', hint: 'Open app', icon: Music, action: { type: 'open_app', target: 'spotify' } },
  { label: 'VS Code', hint: 'Open app', icon: Code2, action: { type: 'open_app', target: 'code' } },
  { label: 'System information', hint: 'Ask Mint', icon: Cpu, action: { type: 'chat', query: 'Show me system information' } },
  { label: 'Weather', hint: 'Ask Mint', icon: CloudSun, action: { type: 'chat', query: 'What is the current weather' } },
]

export function spotlightItems(query: string): SpotlightItem[] {
  const text = query.trim()
  if (!text) return []
  if (/^[0-9+\-*/().\s]+$/.test(text) && /[0-9)]\s*[+\-*/]/.test(text)) {
    try {
      const value = evaluateArithmetic(text).toString()
      return [{ label: value, hint: 'Copy result', icon: Calculator, action: { type: 'clipboard_write', target: value } }]
    } catch { /* Not a finished sum yet: offer it to Mint instead. */ }
  }
  const needle = text.toLowerCase()
  return [
    ...COMMANDS.filter(item => {
      const label = item.label.toLowerCase()
      // "open" lists what can be opened; a single "o" should not.
      return label.includes(needle)
        || (item.action.type !== 'chat' && needle.startsWith('open') && `open ${label}`.startsWith(needle))
    }),
    { label: text, hint: 'Ask Mint', icon: Sparkles, action: { type: 'chat', query: text } },
  ]
}

export default function SpotlightWindow() {
  const [query, setQuery] = useState('')
  const [selectedIndex, setSelectedIndex] = useState(0)
  const inputRef = useRef<HTMLInputElement>(null)
  const rootRef = useRef<HTMLDivElement>(null)
  const items = useMemo(() => spotlightItems(query), [query])

  const voice = useNativeVoiceInput({
    message: query,
    // The words land in the input for review; clearing the transcript leaves it for problems.
    onSetMessage: text => { setQuery(text); setSelectedIndex(0); voice.setVoiceTranscript('') },
    startRecording: () => window.spotlightAPI.voice!.startRecording(),
    stopRecordingAndTranscribe: () => window.spotlightAPI.voice!.stopRecordingAndTranscribe(),
    cancelRecording: () => window.spotlightAPI.voice!.cancelRecording(),
  })
  const { isRecording, voiceAwaitingResponse: transcribing } = voice
  const listening = isRecording || transcribing
  const voiceProblem = listening ? '' : voice.voiceTranscript
  const cancelVoice = useRef(voice.cancelRecognition)
  const listeningRef = useRef(listening)
  listeningRef.current = listening

  const toggleVoice = () => {
    inputRef.current?.focus()
    if (transcribing) return
    void (isRecording ? voice.stopRecognition() : voice.startRecognition())
  }

  const hide = () => {
    void cancelVoice.current()
    setQuery('')
    window.spotlightAPI?.hide()
  }

  useEffect(() => {
    if (window.spotlightAPI) {
      window.spotlightAPI.getSettings().then(applyTheme)
      window.spotlightAPI.onSettingsChanged(applyTheme)
    }
    const focusInput = () => {
      inputRef.current?.focus()
      inputRef.current?.select()
    }
    // On the document: Escape must work wherever the focus is inside the window.
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key !== 'Escape' || event.isComposing) return
      event.preventDefault()
      if (listeningRef.current) void cancelVoice.current()
      else hide()
    }
    // Leaving the window hides it, and a hidden Spotlight must never keep the microphone open.
    const onBlur = () => { void cancelVoice.current() }
    window.addEventListener('focus', focusInput)
    window.addEventListener('blur', onBlur)
    document.addEventListener('keydown', onKeyDown)
    focusInput()
    return () => {
      window.removeEventListener('focus', focusInput)
      window.removeEventListener('blur', onBlur)
      document.removeEventListener('keydown', onKeyDown)
    }
  }, [])

  // The window is exactly as tall as its content, shadow included.
  useEffect(() => {
    const root = rootRef.current
    if (!root || typeof ResizeObserver === 'undefined') return
    const observer = new ResizeObserver(() => {
      window.spotlightAPI?.resize(Math.ceil(window.innerWidth), Math.ceil(root.offsetHeight))
    })
    observer.observe(root)
    return () => observer.disconnect()
  }, [])

  useEffect(() => {
    rootRef.current?.querySelector('[aria-selected="true"]')?.scrollIntoView?.({ block: 'nearest' })
  }, [selectedIndex, items])

  const run = async (action: SpotlightAction) => {
    void cancelVoice.current()
    if (action.type === 'chat') {
      setQuery('')
      window.spotlightAPI?.submit(action.query)
      return
    }
    const result = await Promise.resolve(window.spotlightAPI?.executeAction(action))
      .catch(error => ({ success: false, message: String(error) }))
    if (!result || result.success === false) {
      window.spotlightAPI?.submit(`Spotlight action failed: ${result?.message || 'Unknown error'}`)
    }
    hide()
  }

  const handleKeyDown = (event: React.KeyboardEvent<HTMLInputElement>) => {
    if (event.nativeEvent.isComposing) return
    if (listening && event.key === 'Enter') {
      event.preventDefault()
      if (isRecording) void voice.stopRecognition()
      return
    }
    if (items.length === 0) return
    if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
      event.preventDefault()
      const step = event.key === 'ArrowDown' ? 1 : -1
      setSelectedIndex(index => (index + step + items.length) % items.length)
    } else if (event.key === 'Enter') {
      event.preventDefault()
      void run((items[selectedIndex] ?? items[0]).action)
    }
  }

  return (
    <div
      ref={rootRef}
      className="spotlight"
      onMouseDown={event => { if (event.target === event.currentTarget) hide() }}
    >
      <div className="spotlight-panel">
        <div className="spotlight-search">
          <Sparkles className="spotlight-mark" size={20} strokeWidth={1.75} aria-hidden />
          <input
            ref={inputRef}
            type="text"
            className="spotlight-input"
            placeholder={isRecording ? 'Listening… press Enter when done' : transcribing ? 'Turning speech into text…' : 'Ask Mint or open something…'}
            aria-label="Ask Mint or open something"
            aria-controls="spotlight-results"
            autoComplete="off"
            spellCheck={false}
            autoFocus
            value={query}
            onChange={event => { setQuery(event.target.value); setSelectedIndex(0); if (voiceProblem) voice.setVoiceTranscript('') }}
            onKeyDown={handleKeyDown}
          />
          <button
            type="button"
            className={`spotlight-mic ${isRecording ? 'is-recording' : ''}`}
            aria-label={isRecording ? 'Stop and turn speech into text' : transcribing ? 'Turning speech into text' : 'Type with your voice'}
            aria-pressed={isRecording}
            aria-busy={transcribing}
            onMouseDown={event => event.preventDefault()}
            onClick={toggleVoice}
          >
            {isRecording
              ? <Square size={12} fill="currentColor" aria-hidden />
              : transcribing
                ? <LoaderCircle className="spotlight-mic-busy" size={17} strokeWidth={1.75} aria-hidden />
                : <Mic size={17} strokeWidth={1.75} aria-hidden />}
          </button>
          <button type="button" className="spotlight-close" aria-label="Close" onClick={hide}>esc</button>
        </div>
        {voiceProblem && <p className="spotlight-problem" role="alert">{voiceProblem}</p>}
        {items.length > 0 && (
          <div id="spotlight-results" className="spotlight-results" role="listbox" aria-label="Results">
            {items.map((item, index) => {
              const Icon = item.icon
              return (
                <div
                  key={`${item.hint}:${item.label}`}
                  className="spotlight-item"
                  role="option"
                  aria-selected={index === selectedIndex}
                  onMouseMove={() => setSelectedIndex(index)}
                  onClick={() => void run(item.action)}
                >
                  <Icon className="spotlight-item-icon" size={17} strokeWidth={1.75} aria-hidden />
                  <span className="spotlight-item-label">{item.label}</span>
                  <span className="spotlight-item-hint">{item.hint}</span>
                  <CornerDownLeft className="spotlight-item-enter" size={14} strokeWidth={1.75} aria-hidden />
                </div>
              )
            })}
          </div>
        )}
      </div>
    </div>
  )
}
