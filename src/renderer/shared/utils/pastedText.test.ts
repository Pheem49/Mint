import { describe, expect, it } from 'vitest'
import {
  collapsePasteTokens,
  expandPasteTokens,
  insertPastedText,
  makePasteToken,
  pastedTextLabel,
  pruneMissingPastes,
  splitDisplayValueByTokens,
} from './pastedText'

describe('long clipboard text on Desktop and Web', () => {
  it('collapses seven lines while retaining the complete submitted value', () => {
    const result = insertPastedText('before selection after', 7, 16, 'a\rb\rc\rd\re\rf\rg')
    expect(result.collapsed).toBe(true)
    expect(result.value).toBe('before a\nb\nc\nd\ne\nf\ng after')
    expect(result.text).toBe('a\nb\nc\nd\ne\nf\ng')
    expect(result.caret).toBe(20)
  })
  it('keeps six lines inline and normalizes mixed clipboard line endings', () => {
    const result = insertPastedText('', 0, 0, 'a\r\nb\rc\nd\ne\nf\r\n')
    expect(result.collapsed).toBe(false)
    expect(result.value).toBe('a\nb\nc\nd\ne\nf\n')
  })
  it('counts Unicode characters rather than UTF-16 units in the badge', () => {
    expect(pastedTextLabel('🙂\na\nb\nc\nd\ne\nf')).toBe('[Pasted Content 13 chars]')
  })
  it('expands and collapses inline paste tokens while allowing text before and after', () => {
    const longText = 'line1\nline2\nline3\nline4\nline5\nline6\nline7'
    const token = makePasteToken(longText, [])
    expect(token).toBe('[Pasted Content 41 chars]')
    const pastes = [{ token, text: longText }]
    const display = `อันนี้คืออะไร ${token} ช่วยสรุป`
    const full = expandPasteTokens(display, pastes)
    expect(full).toBe(`อันนี้คืออะไร ${longText} ช่วยสรุป`)
    expect(collapsePasteTokens(full, pastes)).toBe(display)
  })
  it('deduplicates tokens with identical character counts and prunes deleted tokens', () => {
    const first = makePasteToken('1234567', [])
    const second = makePasteToken('abcdefg', [first])
    expect(first).toBe('[Pasted Content 7 chars]')
    expect(second).toBe('[Pasted Content 7 chars #2]')
    const pruned = pruneMissingPastes(`hello ${second}`, [
      { token: first, text: '1234567' },
      { token: second, text: 'abcdefg' },
    ])
    expect(pruned).toEqual([{ token: second, text: 'abcdefg' }])
  })
  it('splits display text into plain text and paste token segments', () => {
    const token = '[Pasted Content 937 chars]'
    expect(splitDisplayValueByTokens(`อันนี้คืออะไร ${token} ต่อ`, [token])).toEqual([
      { text: 'อันนี้คืออะไร ', isToken: false },
      { text: token, isToken: true },
      { text: ' ต่อ', isToken: false },
    ])
  })
})
