import { describe, expect, it } from 'vitest'
import { renderToStaticMarkup } from 'react-dom/server'
import CompanionMarkdown from './CompanionMarkdown'

describe('CompanionMarkdown', () => {
  it('renders bold, italic, inline code, alerts, lists, and safe links', () => {
    const md = [
      '> [!NOTE]',
      '> **หัวข้อ** กับ `xiaoyaoyaoyao12`',
      '',
      '- *ข้อหนึ่ง*',
      '- ดูเพิ่มที่ [X](https://x.com/example)',
    ].join('\n')

    const html = renderToStaticMarkup(<CompanionMarkdown text={md} />)
    expect(html).toContain('Note')
    expect(html).toContain('<strong')
    expect(html).toContain('<code')
    expect(html).toContain('xiaoyaoyaoyao12')
    expect(html).toContain('<em')
    expect(html).toContain('href="https://x.com/example"')
    expect(html).not.toContain('[!NOTE]')
    expect(html).not.toContain('**หัวข้อ**')
  })

  it('renders fenced code blocks without inline-parsing their contents', () => {
    const md = '```ts\nconst a = "**not bold**"\n```'
    const html = renderToStaticMarkup(<CompanionMarkdown text={md} />)
    expect(html).toContain('<pre')
    expect(html).toContain('const a = &quot;**not bold**&quot;')
    expect(html).not.toContain('<strong')
  })
})
