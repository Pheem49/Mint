/// <reference path="../../env.d.ts" />
import { describe, expect, it, vi } from 'vitest'
// @ts-ignore react-dom/server lacks types without @types/react-dom
import { renderToStaticMarkup } from 'react-dom/server'
import { FormattedMessage } from '../../utils/markdown'
import ChatMessageItem, { type ChatMessageItemProps } from './ChatMessageItem'
import { TurnFileChanges } from './TurnFileChanges'
import type { AgentProgress } from '../../types'
import { compactAgentProgressForPersistence, reduceLiveAgentProgress, settleStoppedProgress } from '../../agentProgress'

const action = () => {}
const base: ChatMessageItemProps = {
  interaction: { id: 7, status: 'completed', aiText: 'Ready', userText: 'Hello', createdAt: '2026-10-10T00:00:00Z' },
  copiedId: null,
  speakingText: null,
  agentActivitySnapshots: {},
  handleCopyMessage: action,
  speak: action,
  toggleActivity: action,
}
const unchanged = (next: Partial<ChatMessageItemProps>) => (ChatMessageItem as any).compare(base, { ...base, ...next })

it('does not render duplicate completion status pills in message bubble', () => {
  const progress: any[] = [{ type: 'RunCompleted', data: { summary: { outcome: 'UNVERIFIED' } } }]
  const html = renderToStaticMarkup(<ChatMessageItem {...base} interaction={{ ...base.interaction, agentActivity: progress }} />)
  expect(html).not.toContain('data-completion-status')
})

it('renders provider brand logo instead of a plain colored dot in provider-model-chip', () => {
  const html = renderToStaticMarkup(
    <ChatMessageItem
      {...base}
      interaction={{
        ...base.interaction,
        status: 'completed',
        provider: 'deepseek',
        model: 'deepseek-flash',
      }}
    />
  )
  expect(html).toContain('provider-model-chip')
  expect(html).toContain('provider-chip-logo')
  expect(html).toContain('deepseek')
  expect(html).toContain('deepseek-flash')
  expect(html).not.toContain('provider-chip-dot')
})

describe('message update isolation and TurnFileChanges deep module', () => {
  it('updates only the message whose activity drawer state or snapshot changed', () => {
    expect(unchanged({ openActivityIds: { '8': true } })).toBe(true)
    expect(unchanged({ openActivityIds: { '7': true } })).toBe(false)
  })
  it('renders TurnFileChanges summary and show-more button when >3 files changed', () => {
    const changes = [1, 2, 3, 4].map((i) => ({
      path: `src/file-${i}.ts`,
      created: i === 1,
      additions: 5,
      deletions: 1,
      hunks: [{ oldText: 'old', newText: 'new' }],
    }))
    const html = renderToStaticMarkup(<TurnFileChanges changes={changes} defaultOpen={true} />)
    expect(html).toContain('4 files changed')
    expect(html).toContain('Show 1 more file')
  })
  it('does not retain stale user actions', () => {
    expect(unchanged({ onEditMessage: () => {} })).toBe(false)
    expect(unchanged({ onResendFrom: () => {} })).toBe(false)
  })
  it('renders edit action button when onResendFrom is provided', () => {
    const html = renderToStaticMarkup(
      <ChatMessageItem
        {...base}
        onResendFrom={() => {}}
        interaction={{ ...base.interaction, userText: 'Sample prompt' }}
      />
    )
    expect(html).toContain('msg-action-btn edit-btn')
    expect(html).toContain('Edit &amp; resend')
  })
})

describe('pasted message line breaks on Desktop and Web', () => {
  it('renders CR-only bullet lines from TUI history as separate list items', () => {
    const html = renderToStaticMarkup(<FormattedMessage text={'Token weather\r\r• ☀ Clear\r• 134.4k / 200k\r• ▲ +98.3k last turn'} />)
    expect(html.match(/class="chat-list-item chat-bullet-item"/g) ?? []).toHaveLength(3)
    expect(html).toContain('☀ Clear')
    expect(html).toContain('▲ +98.3k last turn')
  })
})

describe('view_image results on Desktop and Web', () => {
  const image = 'data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+jRZkAAAAASUVORK5CYII='
  const progress: AgentProgress[] = [
    { type: 'ToolStart', data: { callId: 'view-1', action: 'view_image', input: { path: '/workspace/screens/mobile.png' } } },
    { type: 'ToolEnd', data: { callId: 'view-1', action: 'view_image', input: { path: '/workspace/screens/mobile.png' }, result: `${image}\n\n[Hook] Image inspected` } },
    { type: 'ToolEnd', data: { action: 'view_image', input: { path: '/private/denied.png' }, status: 'failed', result: image } },
    { type: 'ToolEnd', data: { action: 'read_file', input: { path: 'note.txt' }, result: image } },
  ]
  it.each(['completed', 'failed', 'interrupted'])('keeps viewed images visible in %s history with Activity collapsed', status => {
    const saved = JSON.parse(JSON.stringify(compactAgentProgressForPersistence(progress)))
    const html = renderToStaticMarkup(<ChatMessageItem {...base} interaction={{ ...base.interaction, status, agentActivity: saved }} />)
    expect(html).toContain(`src="${image}"`)
    expect(html).toContain('alt="Viewed image: mobile.png"')
    expect(html).toContain('aria-label="Expand mobile.png"')
    expect(html.match(/data-viewed-image=/g)).toHaveLength(1)
    expect(html).not.toContain('Expand denied.png')
  })
  it('keeps a viewed image after many later tools complete in the same run', () => {
    const later: AgentProgress[] = Array.from({ length: 40 }, (_, index) => ({ type: 'ToolEnd', data: { action: 'read_file', input: { path: `file-${index}.md` }, result: 'Read' } }))
    const live = [...progress, ...later].reduce(reduceLiveAgentProgress, [] as AgentProgress[])
    const html = renderToStaticMarkup(<ChatMessageItem {...base} agentActivitySnapshots={{ '7': live }} />)
    expect(html).toContain('aria-label="Expand mobile.png"')
  })
  it.each(['https://example.com/private.png', 'data:text/html;base64,PHNjcmlwdD4=', 'data:image/png;base64,%%%invalid', 'Error: cannot read image', 'Image exists but is too large to inline'])('does not embed an unavailable or non-image result: %s', result => {
    const html = renderToStaticMarkup(<ChatMessageItem {...base} interaction={{ ...base.interaction, agentActivity: [{ type: 'ToolEnd', data: { action: 'view_image', input: { path: 'unavailable.png' }, result } }] }} />)
    expect(html).not.toContain('data-viewed-image=')
  })
  it('forwards onOpenArtifact to viewed image preview trigger', () => {
    const onOpenArtifact = vi.fn()
    const saved = JSON.parse(JSON.stringify(compactAgentProgressForPersistence(progress)))
    const html = renderToStaticMarkup(
      <ChatMessageItem
        {...base}
        onOpenArtifact={onOpenArtifact}
        interaction={{ ...base.interaction, status: 'completed', agentActivity: saved }}
      />
    )
    expect(html).toContain('title="Open full image in Tools Surface"')
    expect(html).toContain('aria-label="Expand mobile.png"')
  })

  it.each(['completed', 'failed', 'interrupted'] as const)(
    'renders activity drawer for %s turns when progress exists',
    (status) => {
      const html = renderToStaticMarkup(
        <ChatMessageItem
          {...base}
          interaction={{ ...base.interaction, status, agentActivity: progress }}
        />
      )
      expect(html).toContain('agent-activity-history')
      expect(html).toContain('agent-activity-toggle')
    }
  )

  it('does not render historical activity drawer when queued or running', () => {
    for (const status of ['queued', 'running'] as const) {
      const html = renderToStaticMarkup(
        <ChatMessageItem
          {...base}
          interaction={{ ...base.interaction, status, agentActivity: progress }}
        />
      )
      expect(html).not.toContain('agent-activity-history')
    }
  })

  it('renders clean user prompt and collapsible AttachedDocumentCard without raw system instructions', () => {
    const rawUserText = `@generate_harness_pdf.py ขอปรับหน่อยอะ ไฟล์ที่ลากมาวา

Attached document: LICENSE.electron.txt
Use the extracted document text below when answering. If the user asks for a summary, summarize this document.

--- Extracted document text ---
Copyright (c) Electron contributors
Copyright (c) 2013-2020 GitHub Inc.
--- End extracted document text ---`

    const html = renderToStaticMarkup(
      <ChatMessageItem
        {...base}
        interaction={{ ...base.interaction, userText: rawUserText }}
      />
    )

    expect(html).toContain('ขอปรับหน่อยอะ ไฟล์ที่ลากมาวา')
    expect(html).toContain('LICENSE.electron.txt')
    expect(html).toContain('chat-attached-document-card')
    expect(html).toContain('View content')
    expect(html).not.toContain('Use the extracted document text below when answering.')
    expect(html).not.toContain('--- Extracted document text ---')
  })
})

describe('user-attached image thumbnails on Desktop and Web', () => {
  const thumb = 'data:image/webp;base64,UklGRh4AAABXRUJQVlA4TBEAAAAvAAAAAAfQ//73v/+BiOh/AAA='

  it('renders thumbnails and strips [Image #1] placeholder when attachedImages are present', () => {
    const html = renderToStaticMarkup(
      <ChatMessageItem
        {...base}
        onOpenArtifact={() => {}}
        interaction={{ ...base.interaction, userText: 'ดูรูปนี้ให้หน่อย [Image #1]' }}
        attachedImages={[{ id: 'img-1', name: 'screenshot.png', src: thumb }]}
      />
    )
    expect(html).toContain('chat-attached-images')
    expect(html).toContain(`src="${thumb}"`)
    expect(html).toContain('aria-label="View attached image: screenshot.png"')
    expect(html).toContain('Open in Tools')
    expect(html).toContain('ดูรูปนี้ให้หน่อย')
    expect(html).not.toContain('[Image #1]')
  })

  it('omits empty user bubble when message contains only image placeholders', () => {
    const html = renderToStaticMarkup(
      <ChatMessageItem
        {...base}
        interaction={{ ...base.interaction, userText: '[Image #1]' }}
        attachedImages={[{ id: 'img-1', name: 'photo.png', src: thumb }]}
      />
    )
    expect(html).toContain('chat-attached-images')
    expect(html).not.toContain('[Image #1]')
    // Only the AI reply bubble should exist, not an empty user message-bubble
    expect(html.match(/class="message-bubble"/g) ?? []).toHaveLength(1)
  })

  it('falls back to [Image #1] text when attachedImages are unavailable (e.g. TUI history)', () => {
    const html = renderToStaticMarkup(
      <ChatMessageItem
        {...base}
        interaction={{ ...base.interaction, userText: 'ช่วยเช็ค [Image #1]' }}
      />
    )
    expect(html).not.toContain('chat-attached-images')
    expect(html).toContain('[Image #1]')
  })

  it('re-renders memoized message when attachedImages arrives asynchronously', () => {
    expect(unchanged({ attachedImages: [{ id: 'img-1', name: 'a.png', src: thumb }] })).toBe(false)
  })

  it('renders a clear usage/rate-limit notice when a failed turn includes quota details', () => {
    const html = renderToStaticMarkup(
      <ChatMessageItem
        {...base}
        interaction={{
          ...base.interaction,
          status: 'failed',
          aiText: "⚠ Usage / Rate Limit Reached: CLI 'agy' failed: Quota exhausted (resets in 46m)",
        }}
      />
    )
    expect(html).toContain('turn-failure-notice is-limit')
    expect(html).toContain('Usage / Rate Limit Reached')
    expect(html).toContain('Quota exhausted (resets in 46m)')
    expect(html).toContain('Check Usage Analytics')
  })

  it('falls back to generic failed text when a failed turn has no stored reason', () => {
    const html = renderToStaticMarkup(
      <ChatMessageItem
        {...base}
        interaction={{ ...base.interaction, status: 'failed', aiText: '' }}
      />
    )
    expect(html).toContain('This turn failed. Send the prompt again to retry.')
    expect(html).not.toContain('turn-failure-notice')
  })
})

it('shows token counts beside the run time, including after persistence', () => {
  const progress: any[] = [{ type: 'RunCompleted', data: { summary: { outcome: 'VERIFIED', durationSecs: 38, inputTokens: 287200, generatedTokens: 5300, toolTimeline: [], filesChanged: [], totalTokens: 292500 } } }]
  const saved = compactAgentProgressForPersistence(progress)
  const html = renderToStaticMarkup(<ChatMessageItem {...base} interaction={{ ...base.interaction, agentActivity: saved }} />)
  expect(html).toContain('· ↑ 287.2k · ↓ 5.3k')
})

it('does not label a finished turn without tools as Working', () => {
  const progress: any[] = [{ type: 'RunCompleted', data: { summary: { outcome: 'COMPLETED', durationSecs: 4, toolTimeline: [], filesChanged: [], totalTokens: 100 } } }]
  const html = renderToStaticMarkup(<ChatMessageItem {...base} interaction={{ ...base.interaction, agentActivity: progress }} />)
  expect(html).toContain('Worked for')
  expect(html).not.toContain('modern-activity-natural-summary')
})

describe('a turn running on another surface', () => {
  const partial: AgentProgress[] = [
    { type: 'Thought', data: { thought: 'Checking the sprint notes' } },
    { type: 'ToolStart', data: { callId: 'a', action: 'read_file', input: { path: 'docs/a.md' } } },
    { type: 'ToolEnd', data: { callId: 'a', action: 'read_file', input: { path: 'docs/a.md' }, result: 'ok', status: 'success' } },
    { type: 'ToolStart', data: { callId: 'b', action: 'run_shell', input: { command: 'sleep 60' } } },
  ]
  const render = (status: 'running' | 'interrupted') => renderToStaticMarkup(
    <ChatMessageItem {...base} openActivityIds={{ '7': true }} interaction={{ ...base.interaction, aiText: '', status, agentActivity: partial }} />)

  it('shows its tools and thoughts before it finishes', () => {
    const html = render('running')
    expect(html).toContain('Checking the sprint notes')
    expect(html).toContain('sleep 60')
    expect(html).toContain('Mint is responding')
  })

  it('keeps them, without a spinning tool, once interrupted', () => {
    const html = render('interrupted')
    expect(html).toContain('sleep 60')
    expect(html).toContain('This turn was interrupted')
    const settled = settleStoppedProgress(partial)
    expect(settled).toHaveLength(5)
    expect(settled[4]).toMatchObject({ type: 'ToolEnd', data: { callId: 'b', status: 'cancelled' } })
    expect(settleStoppedProgress(settled)).toBe(settled)
  })
})
