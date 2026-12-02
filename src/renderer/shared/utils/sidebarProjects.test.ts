import { describe, it, expect } from 'vitest'
import { getProjectInfo, promoteProjectToTop, sortProjectGroups } from './sidebarProjects'

describe('getProjectInfo', () => {
  it('extracts id and name while trimming trailing slashes', () => {
    expect(getProjectInfo('/home/user/Cosplay/')).toEqual({ id: '/home/user/Cosplay', name: 'Cosplay' })
    expect(getProjectInfo('C:\\work\\Mint-CLI\\')).toEqual({ id: 'C:\\work\\Mint-CLI', name: 'Mint-CLI' })
  })

  it('returns null for empty paths', () => {
    expect(getProjectInfo(null)).toBeNull()
    expect(getProjectInfo(undefined)).toBeNull()
    expect(getProjectInfo('   ')).toBeNull()
  })
})

describe('promoteProjectToTop', () => {
  it('returns the same reference if already at top', () => {
    const order = ['Cosplay', 'pheem49', 'ChuChu MAGIC']
    expect(promoteProjectToTop(order, 'Cosplay')).toBe(order)
  })

  it('moves an existing project to the top without duplicating it', () => {
    const order = ['pheem49', 'ChuChu MAGIC', 'Cosplay']
    expect(promoteProjectToTop(order, 'Cosplay')).toEqual(['Cosplay', 'pheem49', 'ChuChu MAGIC'])
  })

  it('prepends a new project to the top', () => {
    const order = ['pheem49', 'ChuChu MAGIC']
    expect(promoteProjectToTop(order, 'Cosplay')).toEqual(['Cosplay', 'pheem49', 'ChuChu MAGIC'])
  })
})

describe('sortProjectGroups', () => {
  it('respects projectOrder first and falls back to most recent session timestamp', () => {
    const groups = [
      { id: '/a', name: 'Alpha', sessions: [{ updatedAt: '2026-12-01T10:00:00Z' }] },
      { id: '/b', name: 'Beta', sessions: [{ updatedAt: '2026-12-02T10:00:00Z' }] },
      { id: '/c', name: 'Gamma', sessions: [{ updatedAt: '2026-11-30T10:00:00Z' }] },
    ]

    // With no custom order, most recently updated session (/b) comes first
    expect(sortProjectGroups(groups, []).map((g) => g.id)).toEqual(['/b', '/a', '/c'])

    // With custom/MRU order, /c is promoted to top
    expect(sortProjectGroups(groups, ['/c']).map((g) => g.id)).toEqual(['/c', '/b', '/a'])
  })
})
