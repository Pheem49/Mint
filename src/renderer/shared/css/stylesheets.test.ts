import { existsSync, readdirSync, readFileSync } from 'node:fs'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { describe, expect, it } from 'vitest'

const root = fileURLToPath(new URL('../..', import.meta.url))
const read = (folder: string) => readdirSync(join(root, folder), { recursive: true, encoding: 'utf8' })
  .filter(file => file.endsWith('.css'))
  .map(file => readFileSync(join(root, folder, file), 'utf8').replace(/\/\*[\s\S]*?\*\//g, ''))
  .join('\n')

// Neither mistake fails a build: the browser just shows a still spinner or a fallback font.
describe.each([['Desktop', 'src'], ['Web', 'src-web']])('%s stylesheets', (_surface, folder) => {
  const css = read('shared') + read(folder)

  it('define every animation they use', () => {
    const defined = new Set(Array.from(css.matchAll(/@keyframes\s+([\w-]+)/g), match => match[1]))
    const missing = Array.from(css.matchAll(/[\s;{]animation(?:-name)?:\s*([^;}]+)/g), match => match[1].trim())
      .filter(value => !/^(none|inherit|unset|initial)\b/.test(value) && !value.includes('var('))
      .filter(value => !value.split(/[\s,]+/).some(word => defined.has(word)))
    expect(missing).toEqual([])
  })

  it('point at font files that ship', () => {
    const fonts = Array.from(css.matchAll(/url\(['"]?(\/fonts\/[^'")]+)/g), match => match[1])
    expect(fonts.length).toBeGreaterThan(0)
    expect(fonts.filter(font => !existsSync(join(root, 'public', font)))).toEqual([])
  })
})
