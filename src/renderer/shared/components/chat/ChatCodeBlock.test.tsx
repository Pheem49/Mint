import { describe, expect, it } from 'vitest'
import { renderToStaticMarkup } from 'react-dom/server'
import { ChatCodeBlock } from './ChatCodeBlock'

describe('ChatCodeBlock', () => {
  it('hides line numbers and toggle button for short snippets of 5 lines or fewer by default', () => {
    const code5Lines = [
      '# ImageMagick snippet',
      'mkdir -p optimized',
      'for img in *.jpg; do',
      '  convert "$img" -resize 2000x "$img"',
      'done',
    ].join('\n')

    const markup = renderToStaticMarkup(<ChatCodeBlock code={code5Lines} language="bash" />)
    expect(markup).not.toContain('chat-code-line-num')
    expect(markup).not.toContain('chat-code-toggle-lines-btn')
  })

  it('hides line numbers by default for longer chat blocks while exposing a clear Lines toggle button', () => {
    const code6Lines = [
      'def fn():',
      '    line1 = 1',
      '    line2 = 2',
      '    line3 = 3',
      '    line4 = 4',
      '    return line1 + line4',
    ].join('\n')

    const markup = renderToStaticMarkup(<ChatCodeBlock code={code6Lines} language="python" />)
    expect(markup).not.toContain('chat-code-line-num')
    expect(markup).toContain('chat-code-toggle-lines-btn')
    expect(markup).toContain('aria-pressed="false"')
    expect(markup).toContain('Show line numbers')
    expect(markup).toContain('Lines')
    expect(markup).not.toContain('>#<')
  })

  it('shows line numbers by default when defaultShowLineNumbers is enabled (e.g. file previews)', () => {
    const code3Lines = ['const a = 1', 'const b = 2', 'export default a + b'].join('\n')

    const markup = renderToStaticMarkup(
      <ChatCodeBlock code={code3Lines} language="typescript" defaultShowLineNumbers />,
    )
    expect(markup).toContain('chat-code-line-num')
    expect(markup).toContain('chat-code-toggle-lines-btn is-active')
    expect(markup).toContain('aria-pressed="true"')
    expect(markup).toContain('Hide line numbers')
  })
})
