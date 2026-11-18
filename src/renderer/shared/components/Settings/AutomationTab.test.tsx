import { describe, expect, it } from 'vitest'
import { renderToStaticMarkup } from 'react-dom/server'
import { DEFAULT_CONFIG } from '../../constants/config'
import AutomationTab from './AutomationTab'

describe('AutomationTab remote coding setup', () => {
  it('promotes Telegram, Slack, and LINE with Test Connection and groups secondary channels', () => {
    const html = renderToStaticMarkup(
      <AutomationTab config={DEFAULT_CONFIG} updateField={() => {}} />,
    )
    expect(html).toContain('Require Mobile Approval')
    expect(html).toContain('Recommended for Remote Coding')
    expect(html).toContain('Telegram Bot API')
    expect(html).toContain('Slack Socket Mode')
    expect(html).toContain('LINE Messaging Webhook')
    expect(html).toContain('Test Connection')
    expect(html).toContain('More Channels (Discord, WhatsApp)')
  })
})
