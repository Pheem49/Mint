import { useCallback, useEffect, useState } from 'react'

export interface CanvasVersion {
  version: number
  content: string
  label: string
  createdAt: number
}

export interface CanvasEditProposal {
  startLine: number
  endLine: number
  originalText: string
  proposedText: string
  instruction: string
}

export interface CanvasEditRequest {
  path: string
  fullContent: string
  startLine: number
  endLine: number
  selectedText: string
  instruction: string
}

export interface DiffLine {
  type: 'context' | 'add' | 'remove'
  text: string
  oldLine?: number
  newLine?: number
}

/** Replace 1-based inclusive line range `[startLine, endLine]` in `fullContent`. */
export function applyLineRangeEdit(
  fullContent: string,
  startLine: number,
  endLine: number,
  replacement: string,
): string {
  const lines = fullContent.split('\n')
  const startIdx = Math.max(0, Math.min(lines.length, startLine - 1))
  const endIdx = Math.max(startIdx, Math.min(lines.length, endLine))
  const replacementLines = replacement.split('\n')
  return [
    ...lines.slice(0, startIdx),
    ...replacementLines,
    ...lines.slice(endIdx),
  ].join('\n')
}

/** Compute a simple line-by-line diff using LCS. */
export function computeLineDiff(oldText: string, newText: string): DiffLine[] {
  const a = oldText.split('\n')
  const b = newText.split('\n')
  const m = a.length
  const n = b.length

  // Guard against huge inputs by falling back to whole-block diff
  if (m * n > 250_000) {
    return [
      ...a.map((text, i) => ({ type: 'remove' as const, text, oldLine: i + 1 })),
      ...b.map((text, i) => ({ type: 'add' as const, text, newLine: i + 1 })),
    ]
  }

  const dp: number[][] = Array.from({ length: m + 1 }, () => new Array(n + 1).fill(0))
  for (let i = m - 1; i >= 0; i--) {
    for (let j = n - 1; j >= 0; j--) {
      dp[i][j] = a[i] === b[j] ? dp[i + 1][j + 1] + 1 : Math.max(dp[i + 1][j], dp[i][j + 1])
    }
  }

  const result: DiffLine[] = []
  let i = 0
  let j = 0
  while (i < m && j < n) {
    if (a[i] === b[j]) {
      result.push({ type: 'context', text: a[i], oldLine: i + 1, newLine: j + 1 })
      i++
      j++
    } else if (dp[i + 1][j] >= dp[i][j + 1]) {
      result.push({ type: 'remove', text: a[i], oldLine: i + 1 })
      i++
    } else {
      result.push({ type: 'add', text: b[j], newLine: j + 1 })
      j++
    }
  }
  while (i < m) {
    result.push({ type: 'remove', text: a[i], oldLine: i + 1 })
    i++
  }
  while (j < n) {
    result.push({ type: 'add', text: b[j], newLine: j + 1 })
    j++
  }
  return result
}

/** Inject a lightweight runtime error listener into sandboxed HTML `srcDoc`. */
export function injectIframeErrorBridge(html: string): string {
  const bridge = `<script>
(function(){
  if (window.__mintErrorBridge) return;
  window.__mintErrorBridge = true;
  function send(msg, line) {
    try { window.parent.postMessage({ source: 'mint-artifact', type: 'runtime-error', message: String(msg || 'Unknown error'), line: line || null }, '*'); } catch (_) {}
  }
  window.addEventListener('error', function(e) { send(e.message || (e.error && e.error.message), e.lineno); });
  window.addEventListener('unhandledrejection', function(e) { send(e.reason && (e.reason.message || e.reason)); });
})();
</script>`
  if (/<head[^>]*>/i.test(html)) {
    return html.replace(/<head[^>]*>/i, (m) => `${m}\n${bridge}`)
  }
  if (/<html[^>]*>/i.test(html)) {
    return html.replace(/<html[^>]*>/i, (m) => `${m}\n<head>${bridge}</head>`)
  }
  return `${bridge}\n${html}`
}

export function useCanvasHistory(initialContent: string, resetKey: string) {
  const [versions, setVersions] = useState<CanvasVersion[]>(() => [
    { version: 1, content: initialContent, label: 'Initial', createdAt: Date.now() },
  ])
  const [index, setIndex] = useState(0)

  useEffect(() => {
    setVersions([{ version: 1, content: initialContent, label: 'Initial', createdAt: Date.now() }])
    setIndex(0)
  }, [resetKey])

  const current = versions[index] ?? versions[versions.length - 1]
  const currentContent = current?.content ?? initialContent

  const pushVersion = useCallback((content: string, label = 'Edit') => {
    setVersions((prev) => {
      const head = prev.slice(0, index + 1)
      if (head[head.length - 1]?.content === content) return prev
      const nextVer: CanvasVersion = {
        version: head.length + 1,
        content,
        label,
        createdAt: Date.now(),
      }
      const next = [...head, nextVer]
      setIndex(next.length - 1)
      return next
    })
  }, [index])

  const selectVersion = useCallback((versionNumber: number) => {
    setIndex((prevIdx) => {
      const found = versions.findIndex((v) => v.version === versionNumber)
      return found >= 0 ? found : prevIdx
    })
  }, [versions])

  const canUndo = index > 0
  const canRedo = index < versions.length - 1
  const undo = useCallback(() => setIndex((i) => Math.max(0, i - 1)), [])
  const redo = useCallback(() => setIndex((i) => Math.min(versions.length - 1, i + 1)), [versions.length])

  return {
    versions,
    activeVersion: current?.version ?? 1,
    currentContent,
    pushVersion,
    selectVersion,
    undo,
    redo,
    canUndo,
    canRedo,
  }
}
