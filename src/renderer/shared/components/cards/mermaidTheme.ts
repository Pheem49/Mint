/**
 * Pure theme & metadata utilities for MermaidCard.
 * Resolves Mint design tokens into safe hex/rgb Mermaid themeVariables so
 * diagrams look cohesive across dark, light, midnight, studio, and monochrome modes
 * without passing CSS expressions (var()/color-mix()) that Mermaid's khroma parser rejects.
 */

export interface MermaidDiagramMeta {
  kind: string
  label: string
}

const DIAGRAM_LABELS: Array<[RegExp, string, string]> = [
  [/^(?:flowchart|graph)\b/i, 'flowchart', 'Flowchart'],
  [/^sequenceDiagram\b/i, 'sequence', 'Sequence'],
  [/^erDiagram\b/i, 'er', 'ER Diagram'],
  [/^classDiagram(?:-v2)?\b/i, 'class', 'Class'],
  [/^stateDiagram(?:-v2)?\b/i, 'state', 'State'],
  [/^gantt\b/i, 'gantt', 'Gantt'],
  [/^pie\b/i, 'pie', 'Pie Chart'],
  [/^mindmap\b/i, 'mindmap', 'Mindmap'],
  [/^timeline\b/i, 'timeline', 'Timeline'],
  [/^gitGraph\b/i, 'git', 'Git Graph'],
  [/^journey\b/i, 'journey', 'User Journey'],
  [/^quadrantChart\b/i, 'quadrant', 'Quadrant'],
  [/^requirementDiagram\b/i, 'requirement', 'Requirement'],
  [/^C4(?:Context|Container|Component|Dynamic|Deployment)\b/i, 'c4', 'C4 Diagram'],
  [/^sankey-beta\b/i, 'sankey', 'Sankey'],
  [/^xychart-beta\b/i, 'xychart', 'XY Chart'],
  [/^block-beta\b/i, 'block', 'Block'],
  [/^kanban\b/i, 'kanban', 'Kanban'],
  [/^architecture-beta\b/i, 'architecture', 'Architecture'],
]

/** Inspects Mermaid source (skipping frontmatter/comments) to identify the diagram type. */
export function detectMermaidDiagramMeta(code: string): MermaidDiagramMeta {
  const lines = code.replace(/\r\n?/g, '\n').split('\n')
  let inFrontmatter = false
  let seenContent = false

  for (const rawLine of lines) {
    const line = rawLine.trim()
    if (!line) continue
    if (!seenContent && line === '---') {
      inFrontmatter = true
      seenContent = true
      continue
    }
    if (inFrontmatter) {
      if (line === '---') inFrontmatter = false
      continue
    }
    seenContent = true
    if (line.startsWith('%%')) continue
    for (const [pattern, kind, label] of DIAGRAM_LABELS) {
      if (pattern.test(line)) return { kind, label }
    }
    break
  }

  return { kind: 'diagram', label: 'Diagram' }
}

/** Converts an arbitrary CSS color token to a plain hex string safe for Mermaid's khroma parser. */
export function normalizeHexColor(raw: string | undefined | null, fallback: string): string {
  const value = (raw || '').trim()
  if (!value) return fallback

  // #rgb -> #rrggbb
  const shortHex = value.match(/^#([0-9a-f]{3})$/i)
  if (shortHex) {
    const [r, g, b] = shortHex[1].split('')
    return `#${r}${r}${g}${g}${b}${b}`.toLowerCase()
  }

  // #rrggbb or #rrggbbaa -> strip alpha to #rrggbb for reliable Mermaid shading
  const longHex = value.match(/^#([0-9a-f]{6})(?:[0-9a-f]{2})?$/i)
  if (longHex) {
    return `#${longHex[1]}`.toLowerCase()
  }

  // rgb(r, g, b) / rgba(r, g, b, a) / rgb(r g b / a)
  const rgbMatch = value.match(/^rgba?\(\s*(\d{1,3})[\s,]+(\d{1,3})[\s,]+(\d{1,3})/i)
  if (rgbMatch) {
    const toHex = (n: string) => Math.max(0, Math.min(255, Number(n))).toString(16).padStart(2, '0')
    return `#${toHex(rgbMatch[1])}${toHex(rgbMatch[2])}${toHex(rgbMatch[3])}`
  }

  return fallback
}

/** Linearly mixes two #rrggbb hex colors (`weight` = share of `a`, 0..1). */
export function mixHex(a: string, b: string, weight: number): string {
  const pa = normalizeHexColor(a, '#000000')
  const pb = normalizeHexColor(b, '#ffffff')
  const w = Math.max(0, Math.min(1, weight))
  const parse = (hex: string) => [
    parseInt(hex.slice(1, 3), 16),
    parseInt(hex.slice(3, 5), 16),
    parseInt(hex.slice(5, 7), 16),
  ]
  const [r1, g1, b1] = parse(pa)
  const [r2, g2, b2] = parse(pb)
  const ch = (x: number, y: number) => Math.round(x * w + y * (1 - w)).toString(16).padStart(2, '0')
  return `#${ch(r1, r2)}${ch(g1, g2)}${ch(b1, b2)}`
}

export interface MermaidThemeSignature {
  theme: string
  accent: string
  accentMode: string
  rawAccent: string
  rawSurface: string
  rawCanvas: string
}

export function readCurrentThemeSignature(): MermaidThemeSignature {
  if (typeof document === 'undefined' || !document.documentElement) {
    return {
      theme: 'dark',
      accent: 'mint',
      accentMode: '',
      rawAccent: '#10b981',
      rawSurface: '#121215',
      rawCanvas: '#0a0a0c',
    }
  }
  const root = document.documentElement
  const cs = typeof getComputedStyle === 'function' ? getComputedStyle(root) : null
  const prop = (name: string, fb: string) => cs?.getPropertyValue(name)?.trim() || fb
  return {
    theme: root.getAttribute('data-theme') || 'dark',
    accent: root.getAttribute('data-accent') || 'mint',
    accentMode: root.getAttribute('data-accent-mode') || '',
    rawAccent: prop('--accent', '#10b981'),
    rawSurface: prop('--bg-surface', '#121215'),
    rawCanvas: prop('--bg-canvas', '#0a0a0c'),
  }
}

export function buildMermaidInitConfig(sig: MermaidThemeSignature) {
  const isLight = sig.theme === 'light'
  const isMonochrome = sig.accentMode === 'monochrome' || sig.accentMode === 'gray' || sig.accent === 'monochrome'

  const baseAccent = normalizeHexColor(sig.rawAccent, isLight ? '#059669' : '#10b981')
  const accent = isMonochrome
    ? (isLight ? '#334155' : '#94a3b8')
    : baseAccent

  const canvasBg = isLight
    ? '#f8fafc'
    : sig.theme === 'midnight'
      ? '#090a0e'
      : sig.theme === 'studio'
        ? '#141416'
        : '#0f1014'

  const nodeBg = isLight
    ? '#ffffff'
    : sig.theme === 'studio'
      ? '#1d1e22'
      : '#181a22'

  const nodeBgAlt = isLight
    ? '#f1f5f9'
    : sig.theme === 'studio'
      ? '#23252a'
      : '#1f222c'

  const clusterBg = isLight
    ? '#f1f5f9'
    : sig.theme === 'studio'
      ? '#17181c'
      : '#13151c'

  const nodeBorder = isLight
    ? mixHex(accent, '#cbd5e1', 0.35)
    : mixHex(accent, '#3b4254', 0.38)

  const clusterBorder = isLight ? '#cbd5e1' : '#2d3343'
  const lineColor = isLight ? '#64748b' : '#7b849b'
  const textMain = isLight ? '#0f172a' : '#eef2f7'
  const textMuted = isLight ? '#475569' : '#9aa4b8'
  const noteBg = isLight
    ? mixHex(accent, '#ffffff', 0.1)
    : mixHex(accent, '#181a22', 0.14)
  const noteBorder = isLight
    ? mixHex(accent, '#94a3b8', 0.45)
    : mixHex(accent, '#475569', 0.5)
  const erOdd = isLight ? '#ffffff' : '#161820'
  const erEven = isLight ? '#f8fafc' : '#1c1f29'

  const fontFamily = '"Inter", "Noto Sans Thai", system-ui, -apple-system, BlinkMacSystemFont, sans-serif'

  const themeVariables: Record<string, string | boolean | number> = {
    darkMode: !isLight,
    background: canvasBg,
    fontFamily,
    fontSize: '13.5px',

    // Core node & edge palette (calm elevated surfaces + crisp accent-tinted borders)
    primaryColor: nodeBg,
    primaryTextColor: textMain,
    primaryBorderColor: nodeBorder,
    secondaryColor: nodeBgAlt,
    secondaryTextColor: textMain,
    secondaryBorderColor: clusterBorder,
    tertiaryColor: clusterBg,
    tertiaryTextColor: textMain,
    tertiaryBorderColor: clusterBorder,

    mainBkg: nodeBg,
    nodeBkg: nodeBg,
    nodeBorder,
    nodeTextColor: textMain,
    textColor: textMain,
    lineColor,
    arrowheadColor: lineColor,

    // Subgraphs / clusters
    clusterBkg: clusterBg,
    clusterBorder,
    titleColor: textMain,

    // Edge labels
    edgeLabelBackground: canvasBg,

    // Sequence diagrams
    actorBkg: nodeBg,
    actorBorder: nodeBorder,
    actorTextColor: textMain,
    actorLineColor: clusterBorder,
    signalColor: lineColor,
    signalTextColor: textMain,
    labelBoxBkgColor: clusterBg,
    labelBoxBorderColor: clusterBorder,
    labelTextColor: textMain,
    loopTextColor: textMuted,
    activationBorderColor: accent,
    activationBkgColor: noteBg,
    noteBkgColor: noteBg,
    noteBorderColor: noteBorder,
    noteTextColor: textMain,

    // ER / Class / State diagrams
    attributeBackgroundColorOdd: erOdd,
    attributeBackgroundColorEven: erEven,
    classText: textMain,
    labelColor: textMain,
    altBackground: clusterBg,

    // Charts / Pie / Mindmap accents
    cScale0: mixHex(accent, nodeBg, isLight ? 0.2 : 0.28),
    cScale1: mixHex('#38bdf8', nodeBg, isLight ? 0.18 : 0.25),
    cScale2: mixHex('#818cf8', nodeBg, isLight ? 0.18 : 0.25),
    cScale3: mixHex('#f59e0b', nodeBg, isLight ? 0.18 : 0.24),
    cScale4: mixHex('#f43f5e', nodeBg, isLight ? 0.18 : 0.24),
  }

  const themeCSS = `
    .node rect, .node circle, .node ellipse, .node polygon, .node path {
      stroke-width: 1.35px;
    }
    .node rect {
      rx: 10px;
      ry: 10px;
    }
    .cluster rect {
      rx: 12px;
      ry: 12px;
      stroke-width: 1.25px;
    }
    .cluster-label .nodeLabel, .cluster-label text {
      font-weight: 600;
      letter-spacing: -0.01em;
    }
    .edgePath .path, .flowchart-link {
      stroke-width: 1.5px;
    }
    .edgeLabel rect {
      rx: 6px;
      ry: 6px;
      opacity: 0.94;
    }
    .actor {
      rx: 10px;
      ry: 10px;
      stroke-width: 1.35px;
    }
    .note {
      rx: 8px;
      ry: 8px;
    }
    .entityBox, .er.entityBox {
      rx: 8px;
      ry: 8px;
      stroke-width: 1.3px;
    }
  `

  return {
    startOnLoad: false,
    securityLevel: 'strict' as const,
    theme: 'base' as const,
    fontFamily,
    themeVariables,
    themeCSS,
    suppressErrorRendering: true,
    flowchart: {
      htmlLabels: true,
      curve: 'basis' as const,
      padding: 16,
      nodeSpacing: 46,
      rankSpacing: 54,
      useMaxWidth: false,
    },
    sequence: {
      mirrorActors: false,
      bottomMarginAdj: 12,
      messageMargin: 40,
      boxMargin: 12,
      useMaxWidth: false,
    },
    er: {
      layoutDirection: 'TB' as const,
      entityPadding: 14,
      useMaxWidth: false,
    },
    state: {
      useMaxWidth: false,
    },
    gantt: {
      useMaxWidth: false,
    },
  }
}

export interface NormalizedMermaidSvg {
  svg: string
  width: number
  height: number
}

/**
 * Extracts intrinsic viewBox dimensions from Mermaid's rendered SVG and sets
 * explicit pixel width/height on the root <svg> so our pan/zoom stage can scale
 * smoothly at arbitrary zoom levels without Mermaid's `max-width` clamping.
 */
export function normalizeMermaidSvg(rawSvg: string): NormalizedMermaidSvg {
  let width = 640
  let height = 360

  const openTagMatch = rawSvg.match(/<svg\b[^>]*>/i)
  if (!openTagMatch) {
    return { svg: rawSvg, width, height }
  }

  const openTag = openTagMatch[0]
  const viewBoxMatch = openTag.match(/viewBox\s*=\s*["']([^"']+)["']/i)
  if (viewBoxMatch) {
    const parts = viewBoxMatch[1].trim().split(/[\s,]+/).map(Number)
    if (parts.length === 4 && Number.isFinite(parts[2]) && Number.isFinite(parts[3]) && parts[2] > 0 && parts[3] > 0) {
      width = Math.ceil(parts[2])
      height = Math.ceil(parts[3])
    }
  } else {
    const wMatch = openTag.match(/\bwidth\s*=\s*["']([\d.]+)(?:px)?["']/i)
    const hMatch = openTag.match(/\bheight\s*=\s*["']([\d.]+)(?:px)?["']/i)
    if (wMatch && Number(wMatch[1]) > 0) width = Math.ceil(Number(wMatch[1]))
    if (hMatch && Number(hMatch[1]) > 0) height = Math.ceil(Number(hMatch[1]))
  }

  // Strip width/height/style attributes on the opening <svg> tag and replace with crisp intrinsic sizing
  const cleanedTag = openTag
    .replace(/\swidth\s*=\s*["'][^"']*["']/gi, '')
    .replace(/\sheight\s*=\s*["'][^"']*["']/gi, '')
    .replace(/\sstyle\s*=\s*["'][^"']*["']/gi, '')
    .replace(/<svg\b/i, `<svg width="${width}" height="${height}" style="display:block;width:${width}px;height:${height}px;max-width:none;overflow:visible;"`)

  const svg = rawSvg.slice(0, openTagMatch.index!) + cleanedTag + rawSvg.slice(openTagMatch.index! + openTag.length)
  return { svg, width, height }
}
