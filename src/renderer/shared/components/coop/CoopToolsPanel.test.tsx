import React from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it } from 'vitest'
import type { CoopRoom } from '../../coop/types'
import CoopToolsPanel, { createCoopToolTab } from './CoopToolsPanel'

const noop = () => {}
const asyncNoop = async () => {}

const channelRoom: CoopRoom = {
  id: 'room-1',
  kind: 'channel',
  name: 'general',
  topic: 'Team room',
  workspacePath: null,
  routingMode: 'lead',
  leadAgentId: 'agent-1',
  memberAgentIds: ['agent-1'],
  folderName: null,
  createdAt: 0,
  updatedAt: 0,
}

const dmRoom: CoopRoom = {
  ...channelRoom,
  id: 'dm-1',
  kind: 'dm',
  name: 'Gemini',
}

const baseProps = {
  open: true,
  room: channelRoom,
  tabs: [createCoopToolTab('team'), createCoopToolTab('usage')],
  activeTabId: 'team' as const,
  panelWidth: 360,
  agents: [],
  delegations: [],
  settingsConfig: {},
  availableProviders: [],
  onSelectTab: noop,
  onOpenTool: noop,
  onCloseTab: noop,
  onCloseOtherTabs: noop,
  onCloseAllTabs: noop,
  onClosePanel: noop,
  onResizePanel: noop,
  onMentionAgent: noop,
  onOpenDm: noop,
  onEditAgent: noop,
  onDeleteAgent: asyncNoop,
  onSaveAgent: asyncNoop,
  onSaveRoom: asyncNoop,
  onDeleteRoom: asyncNoop,
}

describe('CoopToolsPanel', () => {
  it('renders nothing when closed', () => {
    const html = renderToStaticMarkup(<CoopToolsPanel {...baseProps} open={false} />)
    expect(html).toBe('')
  })

  it('renders tabs, launcher controls, and resize handle when open', () => {
    const html = renderToStaticMarkup(<CoopToolsPanel {...baseProps} />)
    expect(html).toContain('role="tablist"')
    expect(html).toContain('Team &amp; Tasks')
    expect(html).toContain('Usage Analytics')
    expect(html).toContain('aria-label="Open Co-op tool"')
    expect(html).toContain('aria-label="Maximize tools"')
    expect(html).toContain('tool-surface-resize-handle')
  })

  it('shows the Co-op launcher with Team & Tasks, Room Settings, and Usage Analytics when all tabs are closed', () => {
    const html = renderToStaticMarkup(
      <CoopToolsPanel {...baseProps} tabs={[]} activeTabId={null} />,
    )
    expect(html).toContain('Co-op Tools')
    expect(html).toContain('Team &amp; Tasks')
    expect(html).toContain('Room Settings')
    expect(html).toContain('Usage Analytics')
  })

  it('hides Room Settings from launcher and tabs when viewing a DM room', () => {
    const html = renderToStaticMarkup(
      <CoopToolsPanel
        {...baseProps}
        room={dmRoom}
        tabs={[createCoopToolTab('team'), createCoopToolTab('settings')]}
        activeTabId="settings"
      />,
    )
    expect(html).toContain('Team &amp; Tasks')
    expect(html).not.toContain('Room Settings')
  })
})
