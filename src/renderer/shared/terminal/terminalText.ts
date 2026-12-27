import type { IBuffer, IMarker } from '@xterm/xterm'

const MAX_LINES = 300

/**
 * What a command printed: the text below the line it was typed on, with wrapped
 * rows joined. `typedLines` is how many lines from the marker are the command itself.
 */
export function outputSince(buffer: IBuffer, marker: IMarker | undefined, typedLines: number, atPrompt: boolean): string {
  const cleared = !marker || marker.isDisposed || marker.line < 0
  const start = cleared ? 0 : marker.line
  let end = buffer.baseY + buffer.cursorY
  if (atPrompt) {
    while (end > start && buffer.getLine(end)?.isWrapped) end--
    end--
  }
  const lines: string[] = []
  // Long output: only its end is shown, so only its end is read.
  let row = Math.max(start, end - MAX_LINES * 4)
  let toSkip = row === start && !cleared ? typedLines : 0
  let skipping = false
  for (; row <= end; row++) {
    const line = buffer.getLine(row)
    if (!line) continue
    const text = line.translateToString(!buffer.getLine(row + 1)?.isWrapped)
    if (line.isWrapped && (skipping || lines.length > 0)) {
      if (!skipping) lines[lines.length - 1] += text
      continue
    }
    skipping = toSkip > 0
    if (skipping) toSkip--
    else lines.push(text)
  }
  while (lines.length && !lines[lines.length - 1].trim()) lines.pop()
  return lines.slice(-MAX_LINES).join('\n')
}
