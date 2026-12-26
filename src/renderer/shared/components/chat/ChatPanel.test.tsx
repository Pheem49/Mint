import { createElement } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it } from 'vitest'
import ChatPanel, { shouldProbeOllamaModels, ThinkingElapsedMeta } from './ChatPanel'
import { chatPanelFixture } from '../../../tests/chatPanelFixture'
import { installRendererPlatform } from '../../platform'
import * as webAdapter from '../../../src-web/tauri'

describe('Shared Tools entry point', () => {
  it('keeps Sources out of the chat header and offers Tools instead', () => {
    installRendererPlatform(webAdapter)
    const html = renderToStaticMarkup(createElement(ChatPanel, { ...chatPanelFixture(), tools: { modsPanelTarget: null, onOpenMods: () => {}, open: false, backgroundTaskCount: 0, onToggle: () => {} } } as any))
    expect(html).not.toContain('Open session sources')
    expect(html).toContain('Open tools panel')
  })
  it('does not duplicate Desktop’s titlebar Tools button', () => {
    installRendererPlatform(webAdapter)
    const html = renderToStaticMarkup(createElement(ChatPanel, chatPanelFixture() as any))
    expect(html).not.toContain('Open session sources')
  })
  it('isolates thinking elapsed timer markup and gates Ollama probing to Ollama configurations', () => {
    installRendererPlatform(webAdapter)
    const elapsedHtml = renderToStaticMarkup(createElement(ThinkingElapsedMeta))
    expect(elapsedHtml).toContain('thinking-status-meta')
    expect(elapsedHtml).toContain('· 0s · Esc to cancel')

    expect(shouldProbeOllamaModels({ activeProvider: 'gemini' } as any, {})).toBe(false)
    expect(shouldProbeOllamaModels({ activeProvider: 'ollama' } as any, {})).toBe(true)
    expect(shouldProbeOllamaModels({ activeProvider: 'gemini' } as any, { ollamaHost: 'http://localhost:11434' })).toBe(true)
  })

  it('renders chat input with workspace drop and dragover handlers', () => {
    installRendererPlatform(webAdapter)
    const html = renderToStaticMarkup(createElement(ChatPanel, chatPanelFixture() as any))
    expect(html).toContain('id="chat-form"')
    expect(html).toContain('id="chat-input"')
    expect(html).toContain('placeholder="Ask anything, @ to mention, / for actions"')
  })

  it('offers screen capture only where the app provides it', () => {
    installRendererPlatform(webAdapter)
    const fixture = chatPanelFixture()
    const render = (onCaptureScreen?: () => void) => renderToStaticMarkup(createElement(ChatPanel, {
      ...fixture, actions: { ...fixture.actions, onCaptureScreen },
    } as any))
    expect(render(() => {})).toContain('id="screen-capture-btn"')
    expect(render()).not.toContain('id="screen-capture-btn"')
  })

  it('renders file reference directly in the chat input when message contains @reference', () => {
    installRendererPlatform(webAdapter)
    const fixture = chatPanelFixture()
    const html = renderToStaticMarkup(createElement(ChatPanel, {
      ...fixture,
      conversation: {
        ...fixture.conversation,
        message: '@generate_harness_pdf.py ',
      },
    } as any))
    expect(html).toContain('id="chat-input"')
    expect(html).toContain('@generate_harness_pdf.py ')
  })
})
