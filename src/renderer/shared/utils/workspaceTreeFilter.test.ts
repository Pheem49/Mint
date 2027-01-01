import { describe, expect, it } from 'vitest'
import type { WorkspaceTreeEntry } from '../types'
import { filterWorkspaceTree, flattenWorkspaceTree } from './workspaceTreeFilter'

const file = (path: string): WorkspaceTreeEntry => ({ name: path.split('/').pop()!, path, kind: 'file', children: [] })
const folder = (path: string, children: WorkspaceTreeEntry[]): WorkspaceTreeEntry => ({ ...file(path), kind: 'directory', children })
const tree = [folder('assets', [folder('assets/photos', [file('assets/photos/Cat.png'), file('assets/photos/dog.png')])]), folder('src', [file('src/main.rs')]), file('README.md')]

describe('workspace tree filter', () => {
  it('returns the tree untouched without a query', () => { expect(filterWorkspaceTree(tree, '  ').entries).toBe(tree) })
  it('keeps a match with the folders leading to it, opened', () => {
    const result = filterWorkspaceTree(tree, 'cat')
    expect(result.entries).toHaveLength(1)
    expect(result.entries[0].children[0].children.map(entry => entry.name)).toEqual(['Cat.png'])
    expect([...result.open].sort()).toEqual(['assets', 'assets/photos'])
  })
  it('narrows by folder when several words are typed', () => {
    expect(filterWorkspaceTree(tree, 'assets png').matches).toBe(2)
    expect(filterWorkspaceTree(tree, 'src png').matches).toBe(0)
    expect(filterWorkspaceTree(tree, 'photos/dog').matches).toBe(1)
  })
  it('stops at the limit and says so', () => {
    const many = Array.from({ length: 10 }, (_, index) => file(`${index}.png`))
    expect(filterWorkspaceTree(many, 'png', 4)).toMatchObject({ matches: 4, truncated: true })
    expect(filterWorkspaceTree(many, 'png', 10).truncated).toBe(false)
  })
})

describe('workspace tree rows', () => {
  it('lists only what is inside open folders, with its depth', () => {
    expect(flattenWorkspaceTree(tree, new Set()).map(row => row.entry.path)).toEqual(['assets', 'src', 'README.md'])
    expect(flattenWorkspaceTree(tree, new Set(['src'])).map(row => [row.entry.path, row.level])).toEqual([['assets', 0], ['src', 0], ['src/main.rs', 1], ['README.md', 0]])
  })
  it('says how much of a very large folder is not listed', () => {
    const rows = flattenWorkspaceTree([{ ...folder('big', [file('big/a.png')]), hidden: 12 }], new Set(['big']))
    expect(rows[2]).toMatchObject({ hidden: 12, level: 1 })
  })
})
