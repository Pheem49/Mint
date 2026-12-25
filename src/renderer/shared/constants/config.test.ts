import { readFileSync } from 'node:fs'
import { describe, expect, it } from 'vitest'
import { DEFAULT_CONFIG, migrateFontFamily } from './config'

describe('migrateFontFamily', () => {
  it('keeps every font offered in Settings', () => {
    const source = readFileSync(new URL('../components/Settings/ThemeTab.tsx', import.meta.url), 'utf8')
    const picker = source.match(/aria-label="Font family"[\s\S]*?<\/SelectField>/)?.[0] ?? ''
    const offered = Array.from(picker.matchAll(/<option value="([^"]+)"/g), match => match[1])
    expect(offered.length).toBeGreaterThan(1)
    expect(offered.map(fontFamily => migrateFontFamily({ fontFamily, fontDefaultVersion: 2 }).fontFamily)).toEqual(offered)
  })

  it('moves the previous default to the system font once', () => {
    const fontFamily = "'IBM Plex Sans Thai', 'Noto Sans Thai', 'Inter', ui-sans-serif, system-ui, sans-serif"
    const migrated = migrateFontFamily<Record<string, any>>({ fontFamily })
    expect(migrated.fontFamily).toBe(DEFAULT_CONFIG.fontFamily)
    expect(migrateFontFamily({ ...migrated, fontFamily }).fontFamily).toBe(fontFamily)
  })

  it('keeps another font chosen before the default changed', () => {
    const fontFamily = "'Inter', 'Noto Sans Thai', ui-sans-serif, system-ui, sans-serif"
    expect(migrateFontFamily({ fontFamily }).fontFamily).toBe(fontFamily)
  })

  it('still replaces fonts that are no longer bundled', () => {
    expect(migrateFontFamily({ fontFamily: "'Kanit', sans-serif" }).fontFamily).toBe(DEFAULT_CONFIG.fontFamily)
  })
})
