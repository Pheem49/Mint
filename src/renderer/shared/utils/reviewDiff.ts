import type { DiffHunk } from '../types'
import { computeLineDiff, type DiffLine } from './canvasState'

export interface ReviewLine {
  type: DiffLine['type']
  text: string
  /** The line's place in its file: the old one for a removed line. Unknown for edits saved without it. */
  number?: number
}

const split = (text: string) => text ? text.replace(/\n$/, '').split('\n') : []

/** A hunk holds the unchanged lines around an edit on both sides. This tells them apart. */
export function reviewLines(hunk: DiffHunk, created = false): ReviewLine[] {
  const before = split(hunk.oldText)
  const after = split(hunk.newText)
  const oldStart = hunk.oldStart
  const newStart = hunk.newStart ?? (created && !before.length ? 1 : undefined)
  const oldNumber = (index: number) => oldStart === undefined ? undefined : oldStart + index
  const newNumber = (index: number) => newStart === undefined ? undefined : newStart + index

  // Only the middle needs comparing, which keeps large hunks quick.
  let top = 0
  while (top < before.length && top < after.length && before[top] === after[top]) top++
  let bottom = 0
  while (bottom < before.length - top && bottom < after.length - top && before[before.length - 1 - bottom] === after[after.length - 1 - bottom]) bottom++

  const context = (index: number): ReviewLine => ({ type: 'context', text: after[index], number: newNumber(index) })
  const removed = before.slice(top, before.length - bottom)
  const added = after.slice(top, after.length - bottom)
  const middle: ReviewLine[] = !removed.length || !added.length
    ? [
        ...removed.map((text, i) => ({ type: 'remove' as const, text, number: oldNumber(top + i) })),
        ...added.map((text, i) => ({ type: 'add' as const, text, number: newNumber(top + i) })),
      ]
    : computeLineDiff(removed.join('\n'), added.join('\n')).map(line => ({
        type: line.type,
        text: line.text,
        number: line.type === 'remove' ? oldNumber(top + line.oldLine! - 1) : newNumber(top + line.newLine! - 1),
      }))

  return [
    ...after.slice(0, top).map((_, i) => context(i)),
    ...middle,
    ...after.slice(after.length - bottom).map((_, i) => context(after.length - bottom + i)),
  ]
}

/** How many unchanged lines lie between two hunks, when both know their place. */
export function linesBetween(previous: DiffHunk | undefined, next: DiffHunk): number {
  if (next.newStart === undefined) return 0
  if (!previous) return Math.max(0, next.newStart - 1)
  if (previous.newStart === undefined) return 0
  return Math.max(0, next.newStart - previous.newStart - split(previous.newText).length)
}
