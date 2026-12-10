import { describe, expect, it } from 'vitest'
import { renderToStaticMarkup } from 'react-dom/server'
import MermaidCard from './MermaidCard'
import {
  buildMermaidInitConfig,
  detectMermaidDiagramMeta,
  mixHex,
  normalizeHexColor,
  normalizeMermaidSvg,
} from './mermaidTheme'

describe('mermaidTheme utilities', () => {
  it('detects diagram kinds while skipping comments and frontmatter', () => {
    expect(detectMermaidDiagramMeta('flowchart TB\n  A --> B')).toEqual({
      kind: 'flowchart',
      label: 'Flowchart',
    })
    expect(
      detectMermaidDiagramMeta('---\ntitle: Auth\n---\n%% comment\nsequenceDiagram\n  A->>B: hi'),
    ).toEqual({
      kind: 'sequence',
      label: 'Sequence',
    })
    expect(detectMermaidDiagramMeta('%% schema\nerDiagram\n  USER ||--o{ POST : writes')).toEqual({
      kind: 'er',
      label: 'ER Diagram',
    })
    expect(detectMermaidDiagramMeta('mindmap\n  root((Mint))')).toEqual({
      kind: 'mindmap',
      label: 'Mindmap',
    })
    expect(detectMermaidDiagramMeta('unknownSyntax\n  foo')).toEqual({
      kind: 'diagram',
      label: 'Diagram',
    })
  })

  it('normalizes CSS colors to safe #rrggbb hex values for Mermaid khroma', () => {
    expect(normalizeHexColor('#fff', '#000000')).toBe('#ffffff')
    expect(normalizeHexColor('#10b98180', '#000000')).toBe('#10b981')
    expect(normalizeHexColor('rgba(16, 185, 129, 0.5)', '#000000')).toBe('#10b981')
    expect(normalizeHexColor('color-mix(in srgb, red 50%, blue)', '#10b981')).toBe('#10b981')
    expect(mixHex('#000000', '#ffffff', 0.5)).toBe('#808080')
  })

  it('builds safe hex Mermaid themeVariables across dark, light, and monochrome modes', () => {
    const hexRe = /^#[0-9a-f]{6}$/
    for (const sig of [
      { theme: 'dark', accent: 'mint', accentMode: '', rawAccent: '#10b981', rawSurface: '#121215', rawCanvas: '#0a0a0c' },
      { theme: 'light', accent: 'indigo', accentMode: '', rawAccent: '#6366f1', rawSurface: '#ffffff', rawCanvas: '#f8fafc' },
      { theme: 'dark', accent: 'monochrome', accentMode: 'monochrome', rawAccent: '#ffffff', rawSurface: '#121215', rawCanvas: '#0a0a0c' },
      { theme: 'studio', accent: 'cyan', accentMode: '', rawAccent: 'rgb(6, 182, 212)', rawSurface: '#161616', rawCanvas: '#101010' },
    ]) {
      const cfg = buildMermaidInitConfig(sig)
      expect(cfg.theme).toBe('base')
      expect(cfg.securityLevel).toBe('strict')
      expect(cfg.flowchart.useMaxWidth).toBe(false)
      // Nodes should use calm elevated surface fills rather than neon accent fills
      expect(cfg.themeVariables.primaryColor).not.toBe(sig.rawAccent)
      for (const [key, val] of Object.entries(cfg.themeVariables)) {
        if (typeof val === 'string' && key !== 'fontFamily' && key !== 'fontSize') {
          expect(val, `${sig.theme}/${sig.accent} ${key}`).toMatch(hexRe)
        }
      }
    }
  })

  it('extracts viewBox dimensions and removes max-width clamping on rendered SVGs', () => {
    const raw = '<svg id="mermaid-diagram-1" width="100%" style="max-width: 1200px;" viewBox="0 0 1200.4 640.2"><g/></svg>'
    const norm = normalizeMermaidSvg(raw)
    expect(norm.width).toBe(1201)
    expect(norm.height).toBe(641)
    expect(norm.svg).toContain('width="1201"')
    expect(norm.svg).toContain('height="641"')
    expect(norm.svg).toContain('max-width:none')
    expect(norm.svg).not.toContain('max-width: 1200px')
  })
})

describe('MermaidCard component', () => {
  it('renders header metadata, Diagram/Code switcher, and loading status on initial SSR markup', () => {
    const html = renderToStaticMarkup(<MermaidCard code={'flowchart TB\n  A["Start"] --> B["End"]'} />)
    expect(html).toContain('mermaid-card')
    expect(html).toContain('Flowchart')
    expect(html).toContain('Mermaid')
    expect(html).toContain('Diagram')
    expect(html).toContain('Code')
    expect(html).toContain('Rendering flowchart')
  })
})
