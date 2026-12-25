import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { applyTheme } from './themeManager'

describe('theme surface settings', () => {
  let attributes: Map<string, string>
  let properties: Map<string, string>

  beforeEach(() => {
    attributes = new Map()
    properties = new Map()
    // The Node test environment supplies only the DOM boundary used by applyTheme.
    vi.stubGlobal('document', {
      documentElement: {
        setAttribute: (name: string, value: string) => attributes.set(name, value),
        style: {
          setProperty: (name: string, value: string) => properties.set(name, value),
          removeProperty: (name: string) => properties.delete(name),
        },
      },
      body: { style: {} },
    })
  })

  afterEach(() => vi.unstubAllGlobals())

  it.each([undefined, 'glass', 'opaque'])('uses opaque surfaces when blur is disabled and surfaceStyle is %s', (surfaceStyle) => {
    applyTheme({ theme: 'dark', surfaceStyle, glassBlur: 'none' })
    expect(attributes.get('data-surface')).toBe('opaque')
    expect(properties.get('--glass-blur')).toBe('none')
  })

  it('applies the chosen font to everything that reads --font-ui', () => {
    applyTheme({ theme: 'dark', fontFamily: 'system-ui' })
    expect(properties.get('--font-ui')).toBe('system-ui')
  })

  it('preserves enabled glass surfaces and the selected blur', () => {
    applyTheme({ theme: 'dark', surfaceStyle: 'glass', glassBlur: 'blur(24px)' })
    expect(attributes.get('data-surface')).toBe('glass')
    expect(properties.get('--glass-blur')).toBe('blur(24px)')
  })

  it('keeps explicit opaque surfaces solid despite a saved blur value', () => {
    applyTheme({ theme: 'light', surfaceStyle: 'opaque', glassBlur: 'blur(16px)' })
    expect(attributes.get('data-surface')).toBe('opaque')
    expect(properties.get('--glass-blur')).toBe('none')
  })

  it('sets data-accent-mode to monochrome for pure white accent', () => {
    applyTheme({ theme: 'dark', accentColor: '#ffffff' })
    expect(attributes.get('data-accent-mode')).toBe('monochrome')
  })

  it('sets data-accent-mode to gray for neutral gray accents', () => {
    applyTheme({ theme: 'dark', accentColor: '#52525b' })
    expect(attributes.get('data-accent-mode')).toBe('gray')
  })

  it('sets data-accent-mode to color for standard color accents', () => {
    applyTheme({ theme: 'dark', accentColor: '#10b981' })
    expect(attributes.get('data-accent-mode')).toBe('color')
  })

  it('correctly sets data-theme to studio when studio theme is selected', () => {
    applyTheme({ theme: 'studio' })
    expect(attributes.get('data-theme')).toBe('studio')
  })

  it('sets centralized text color and derived tokens when textColor is provided', () => {
    applyTheme({ theme: 'dark', textColor: '#f8fafc' })
    expect(properties.get('--text-main')).toBe('#f8fafc')
    expect(properties.get('--text-chat')).toBe('#f8fafc')
    expect(properties.get('--text-primary')).toBe('#f8fafc')
    expect(properties.get('--text-soft')).toBe('color-mix(in srgb, #f8fafc 82%, transparent)')
    expect(properties.get('--text-secondary')).toBe('color-mix(in srgb, #f8fafc 82%, transparent)')
    expect(properties.get('--text-muted')).toBe('color-mix(in srgb, #f8fafc 58%, transparent)')
  })

  it('sets custom text color when another color is chosen', () => {
    applyTheme({ theme: 'dark', textColor: '#f5f5f4' })
    expect(properties.get('--text-main')).toBe('#f5f5f4')
    expect(properties.get('--text-chat')).toBe('#f5f5f4')
    expect(properties.get('--text-primary')).toBe('#f5f5f4')
  })
})
