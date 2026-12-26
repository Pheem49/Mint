import SelectField from '../ui/SelectField'
import React, { useState } from 'react'
import { DEFAULT_CONFIG } from '../../constants/config'
import { GEMINI_LIVE_VOICES } from '../../constants/models'
import { useGeminiLiveModels } from '@/hooks/useGeminiLiveModels'

interface AudioTabProps {
  config: typeof DEFAULT_CONFIG
  updateField: (field: keyof typeof DEFAULT_CONFIG, value: any) => void
  /** Gemini API key — used to fetch the live model list dynamically. */
  apiKey: string
}

export default function AudioTab({ config, updateField, apiKey }: AudioTabProps) {
  const [customLiveModel, setCustomLiveModel] = useState(false)
  const { models: liveModels, loading: liveLoading } = useGeminiLiveModels(apiKey)
  const isCustomLiveModel = customLiveModel || !liveModels.includes(config.geminiLiveModel)
  return (
    <div className="tab-pane active">
      <section className="setting-section">
        <div className="section-heading">
          <div>
            <p className="section-kicker">Speech</p>
            <h2 className="section-title">Voice reply</h2>
          </div>
        </div>

        <div className="toggle-card">
          <div className="toggle-row">
            <div>
              <label>Enable voice reply</label>
              <p className="hint">Speaks responses out loud when enabled.</p>
            </div>
            <label className="settings-toggle-switch">
              <input
                type="checkbox"
                checked={config.enableVoiceReply}
                onChange={(e) => updateField('enableVoiceReply', e.target.checked)}
              />
              <span className="settings-toggle-slider"></span>
            </label>
          </div>
        </div>

        <div className="setting-row">
          <label>Voice engine</label>
          <div className="pill-segmented" role="radiogroup" aria-label="Voice engine">
            {[
              { id: 'google', label: 'Google Cloud', title: 'Google Cloud (Natural, Auto Lang)' },
              { id: 'native', label: 'OS Native', title: 'OS Native (Supports Pitch)' },
            ].map(o => (
              <button
                key={o.id}
                type="button"
                role="radio"
                aria-checked={config.ttsProvider === o.id}
                title={o.title}
                className={`pill-segmented-btn ${config.ttsProvider === o.id ? 'active' : ''}`}
                onClick={() => updateField('ttsProvider', o.id)}
              >
                {o.label}
              </button>
            ))}
          </div>
        </div>

        <div className="setting-row">
          <label>Voice typing</label>
          <p className="hint">
            In Mint Desktop and the CLI, your chat provider turns recorded speech into text. If it can't take audio,
            the recording goes to Google Gemini using your Gemini API key.
          </p>
        </div>

        <div className="toggle-card">
          <div className="toggle-row">
            <div>
              <label>Enable Live (beta)</label>
              <p className="hint">Adds real-time voice conversation with Mint, including running its tools by voice. Runs on Gemini Live and requires a Gemini API key.</p>
            </div>
            <label className="settings-toggle-switch">
              <input
                type="checkbox"
                checked={config.voiceMode === 'geminiLive'}
                onChange={(e) => updateField('voiceMode', e.target.checked ? 'geminiLive' : 'legacy')}
              />
              <span className="settings-toggle-slider"></span>
            </label>
          </div>
        </div>

        {config.voiceMode === 'geminiLive' && (
          <div className="form-grid single">
            <div className="setting-row">
              <label>Real-time model{liveLoading && <span style={{ marginLeft: 6, opacity: 0.5, fontSize: '0.8em' }}>loading…</span>}</label>
              <SelectField aria-label="Real-time model"
                value={isCustomLiveModel ? 'custom' : config.geminiLiveModel}
                onValueChange={(nextValue) => {
                  if (nextValue === 'custom') {
                    setCustomLiveModel(true)
                  } else {
                    setCustomLiveModel(false)
                    updateField('geminiLiveModel', nextValue)
                  }
                }}
              >
                {liveModels.map((model) => (
                  <option key={model} value={model}>{model}</option>
                ))}
                <option value="custom">Custom...</option>
              </SelectField>
              <p className="hint">
                The model Gemini Live uses for realtime voice conversations.
                If a model connects but never responds, your API key may not have access to it; try the default 2.5 model.
              </p>
            </div>
            {isCustomLiveModel && (
              <div className="setting-row">
                <label>Custom real-time model</label>
                <input
                  type="text"
                  value={config.geminiLiveModel}
                  onChange={(e) => updateField('geminiLiveModel', e.target.value)}
                  placeholder="e.g. gemini-2.5-flash-native-audio-preview-12-2025"
                />
              </div>
            )}
            <div className="setting-row">
              <label>Live voice</label>
              <SelectField aria-label="Live voice" value={config.geminiLiveVoice} onValueChange={(nextValue) => updateField('geminiLiveVoice', nextValue)}>
                {GEMINI_LIVE_VOICES.map((voiceName) => (
                  <option key={voiceName} value={voiceName}>{voiceName}</option>
                ))}
              </SelectField>
              <p className="hint">
                The voice Gemini Live speaks with. Can also be changed mid-call from the Live overlay itself.
              </p>
            </div>
          </div>
        )}

        <div className="slider-stack">
          <div className="setting-row">
            <label>Volume</label>
            <div className="slider-group">
              <input 
                type="range" 
                min="0" 
                max="1" 
                step="0.1" 
                value={config.ttsVolume} 
                onChange={(e) => updateField('ttsVolume', parseFloat(e.target.value))} 
                className="range-slider" 
              />
              <span className="range-value">{Math.round(config.ttsVolume * 100)}%</span>
            </div>
          </div>
          <div className="setting-row">
            <label>Speed</label>
            <div className="slider-group">
              <input 
                type="range" 
                min="0.5" 
                max="2" 
                step="0.1" 
                value={config.ttsSpeed} 
                onChange={(e) => updateField('ttsSpeed', parseFloat(e.target.value))} 
                className="range-slider" 
              />
              <span className="range-value">{parseFloat(String(config.ttsSpeed)).toFixed(1)}x</span>
            </div>
          </div>
          <div className="setting-row">
            <label>Pitch</label>
            <div className="slider-group">
              <input 
                type="range" 
                min="0" 
                max="2" 
                step="0.1" 
                value={config.ttsPitch} 
                onChange={(e) => updateField('ttsPitch', parseFloat(e.target.value))} 
                className="range-slider" 
              />
              <span className="range-value">{parseFloat(String(config.ttsPitch)).toFixed(1)}</span>
            </div>
            <p className="hint">Pitch applies to OS native voice only.</p>
          </div>
        </div>
      </section>
    </div>
  )
}
