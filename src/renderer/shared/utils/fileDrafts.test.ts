import { expect, test } from 'vitest'
import { draftKey, getFileDraft, sameText, setFileDraft } from './fileDrafts'

test('one file has one key', () => {
  expect(draftKey('/work/app/', '/work/app/src/a.ts')).toBe(draftKey('/work/app', 'src/a.ts'))
  expect(draftKey('/work/app', '/work/app-two/a.ts')).not.toBe(draftKey('/work/app', '-two/a.ts'))
  expect(draftKey('/one', 'a.ts')).not.toBe(draftKey('/two', 'a.ts'))
})

test('typing back the original text leaves no draft', () => {
  const key = draftKey('/work', 'a.txt')
  setFileDraft(key, { content: 'a\nB\n', baseline: 'a\r\nb\r\n' })
  expect(getFileDraft(key)?.content).toBe('a\nB\n')
  setFileDraft(key, { content: 'a\nb\n', baseline: 'a\r\nb\r\n' })
  expect(getFileDraft(key)).toBeUndefined()
  expect(sameText('a\r\nb', 'a\nb')).toBe(true)
})
