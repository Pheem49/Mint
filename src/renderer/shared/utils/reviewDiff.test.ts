import { describe, expect, it } from 'vitest'
import { linesBetween, reviewLines } from './reviewDiff'

const hunk = { oldText: '.hero {\n  color: red;\n}\n\n', newText: '.hero {\n  color: blue;\n  gap: 1px;\n}\n\n', oldStart: 12, newStart: 14 }

describe('reviewLines', () => {
  it('marks only what changed and keeps the real line numbers', () => {
    expect(reviewLines(hunk).map(line => [line.type, line.number, line.text])).toEqual([
      ['context', 14, '.hero {'],
      ['remove', 13, '  color: red;'],
      ['add', 15, '  color: blue;'],
      ['add', 16, '  gap: 1px;'],
      ['context', 17, '}'],
      ['context', 18, ''],
    ])
  })

  it('leaves the number out when an edit was saved without its place', () => {
    expect(reviewLines({ oldText: 'a', newText: 'b' })).toEqual([
      { type: 'remove', text: 'a', number: undefined },
      { type: 'add', text: 'b', number: undefined },
    ])
    expect(reviewLines({ oldText: '', newText: 'a\nb' }, true).map(line => line.number)).toEqual([1, 2])
  })

  it('counts the lines hidden between hunks', () => {
    expect(linesBetween(undefined, hunk)).toBe(13)
    expect(linesBetween(hunk, { oldText: 'x\n', newText: 'x\n', newStart: 30 })).toBe(11)
    expect(linesBetween({ oldText: 'a', newText: 'b' }, { oldText: 'a', newText: 'b' })).toBe(0)
  })
})
