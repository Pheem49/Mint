import React, { useState, useMemo, useRef, useEffect, useLayoutEffect } from 'react'
import { createPortal } from 'react-dom'
import type { WebSearchSource } from '../../utils/agentActivity'
import { resolveApiProxyUrl, resolveMediaUrl } from '../../utils/markdown'
import { runtimePlatform } from '../../platform'
import '../../css/sources-block.css'

export interface SourcesBlockProps {
  sources: WebSearchSource[]
}

export interface DomainGroup {
  domain: string
  displayDomain: string
  faviconUrl: string
  items: WebSearchSource[]
}

/**
 * Groups web search sources by their domain name.
 * e.g., multiple results from `tmd.go.th` will be combined into 1 DomainGroup.
 */
export function groupSourcesByDomain(sources: WebSearchSource[]): DomainGroup[] {
  const groupsMap = new Map<string, DomainGroup>()

  for (const src of sources) {
    const domainKey = src.domain.toLowerCase().trim()
    if (!groupsMap.has(domainKey)) {
      // Format display domain (e.g., facebook.com -> facebook, instagram.com -> instagram)
      let displayDomain = domainKey
      if (/^[^.]+\.com$/i.test(displayDomain)) {
        displayDomain = displayDomain.replace(/\.com$/i, '')
      } else if (/^[^.]+\.org$/i.test(displayDomain)) {
        displayDomain = displayDomain.replace(/\.org$/i, '')
      } else if (/^[^.]+\.net$/i.test(displayDomain)) {
        displayDomain = displayDomain.replace(/\.net$/i, '')
      }

      groupsMap.set(domainKey, {
        domain: src.domain,
        displayDomain,
        faviconUrl: src.faviconUrl,
        items: [src],
      })
    } else {
      groupsMap.get(domainKey)!.items.push(src)
    }
  }

  return Array.from(groupsMap.values())
}

export const SourcesBlock: React.FC<SourcesBlockProps> = React.memo(function SourcesBlock({ sources }) {
  const [isExpanded, setIsExpanded] = useState(false)
  const [openDropdownDomain, setOpenDropdownDomain] = useState<string | null>(null)
  const [popoverPos, setPopoverPos] = useState<{
    top: number
    left: number
    width: number
    maxHeight: number
  }>({ top: 0, left: 0, width: 280, maxHeight: 320 })
  const cardRefs = useRef<Map<string, HTMLDivElement>>(new Map())
  const popoverRef = useRef<HTMLDivElement | null>(null)

  const domainGroups = useMemo(() => {
    const groups = groupSourcesByDomain(sources)
    // Show groups whose card will render a thumbnail first (stable sort keeps
    // original ordering within each bucket).
    return [...groups].sort((a, b) => {
      const aHasImage = a.items[0]?.imageUrl ? 1 : 0
      const bHasImage = b.items[0]?.imageUrl ? 1 : 0
      return bHasImage - aHasImage
    })
  }, [sources])

  const updatePopoverPosition = (domain: string) => {
    const el = cardRefs.current.get(domain)
    if (!el) return
    const r = el.getBoundingClientRect()
    if (r.bottom < 0 || r.top > window.innerHeight) {
      setOpenDropdownDomain(null)
      return
    }
    const popoverWidth = Math.min(280, window.innerWidth - 32)
    const below = Math.max(0, window.innerHeight - r.bottom - 12)
    const above = Math.max(0, r.top - 12)
    const openUpward = below < 240 && above > below
    const maxHeight = Math.min(320, openUpward ? above : below)

    let left = r.left
    if (left + popoverWidth > window.innerWidth - 16) {
      left = Math.max(16, r.right - popoverWidth)
    }
    left = Math.max(16, Math.min(left, window.innerWidth - popoverWidth - 16))

    const top = openUpward ? Math.max(8, r.top - 6 - maxHeight) : r.bottom + 6

    setPopoverPos({
      top,
      left,
      width: popoverWidth,
      maxHeight,
    })
  }

  const toggleDropdown = (domain: string) => {
    if (openDropdownDomain === domain) {
      setOpenDropdownDomain(null)
      return
    }
    updatePopoverPosition(domain)
    setOpenDropdownDomain(domain)
  }

  useLayoutEffect(() => {
    if (!openDropdownDomain) return
    updatePopoverPosition(openDropdownDomain)

    const onScrollOrResize = (e: Event) => {
      if (popoverRef.current?.contains(e.target as Node)) return
      updatePopoverPosition(openDropdownDomain)
    }

    window.addEventListener('resize', onScrollOrResize)
    window.addEventListener('scroll', onScrollOrResize, true)
    return () => {
      window.removeEventListener('resize', onScrollOrResize)
      window.removeEventListener('scroll', onScrollOrResize, true)
    }
  }, [openDropdownDomain])

  useEffect(() => {
    if (!openDropdownDomain) return

    const handlePointerDown = (e: PointerEvent) => {
      const target = e.target as Node
      const currentCardEl = cardRefs.current.get(openDropdownDomain)
      if (
        popoverRef.current &&
        !popoverRef.current.contains(target) &&
        (!currentCardEl || !currentCardEl.contains(target))
      ) {
        setOpenDropdownDomain(null)
      }
    }

    const handleKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        setOpenDropdownDomain(null)
      }
    }

    document.addEventListener('pointerdown', handlePointerDown)
    document.addEventListener('keydown', handleKeyDown)
    return () => {
      document.removeEventListener('pointerdown', handlePointerDown)
      document.removeEventListener('keydown', handleKeyDown)
    }
  }, [openDropdownDomain])

  if (!sources || sources.length === 0) return null

  const MAX_INITIAL_CARDS = 3

  const visibleGroups = isExpanded ? domainGroups : domainGroups.slice(0, MAX_INITIAL_CARDS)

  // Calculate remaining total sources count for "View X more" badge
  const shownSourcesCount = domainGroups
    .slice(0, MAX_INITIAL_CARDS)
    .reduce((sum, g) => sum + g.items.length, 0)
  const remainingSourcesCount = sources.length - shownSourcesCount
  const hiddenGroups = domainGroups.slice(MAX_INITIAL_CARDS)
  const activeGroup = openDropdownDomain ? domainGroups.find((g) => g.domain === openDropdownDomain) : null

  return (
    <div
      className="sources-block"
      style={{
        display: 'flex',
        flexDirection: 'column',
        gap: '10px',
        marginBottom: '12px',
        marginTop: '4px',
        position: openDropdownDomain ? 'relative' : undefined,
        zIndex: openDropdownDomain ? 30 : undefined,
      }}
    >
      {/* Header */}
      <div style={{ display: 'flex', alignItems: 'center', gap: '8px' }}>
        <svg
          width="16"
          height="16"
          viewBox="0 0 24 24"
          fill="none"
          stroke="currentColor"
          strokeWidth="2"
          strokeLinecap="round"
          strokeLinejoin="round"
          style={{ color: 'var(--text-muted)' }}
        >
          <path d="M4 19.5v-15A2.5 2.5 0 0 1 6.5 2H20v20H6.5a2.5 2.5 0 0 1 0-5H20" />
        </svg>
        <span style={{ fontSize: '0.85rem', fontWeight: 600, color: 'var(--text-primary)', letterSpacing: '0.01em' }}>
          Sources
        </span>
      </div>

      {/* Domain Cards Container (wraps to next line if exceeding frame width) */}
      <div
        className="sources-cards"
        style={{
          display: 'flex',
          flexWrap: 'wrap',
          gap: '8px',
        }}
      >
        {visibleGroups.map((group, groupIdx) => {
          const primaryItem = group.items[0]
          const extraCount = group.items.length - 1
          const isDropdownOpen = openDropdownDomain === group.domain

          const activeGroup = openDropdownDomain ? domainGroups.find((g) => g.domain === openDropdownDomain) : null

  return (
            <div
              key={group.domain}
              ref={(el) => {
                if (el) cardRefs.current.set(group.domain, el)
                else cardRefs.current.delete(group.domain)
              }}
              className={`source-card-group${isDropdownOpen ? ' is-open' : ''}`}
              style={{
                zIndex: isDropdownOpen ? 50 : undefined,
              }}
            >
              <div
                className="source-card"
                style={{
                  justifyContent: 'space-between',
                  borderRadius: 'var(--radius-xl, 18px)',
                  background: 'var(--bg-surface-soft)',
                  border: '1px solid var(--border-subtle)',
                  transition: 'all 0.15s ease',
                  cursor: 'pointer',
                  minHeight: '68px',
                  boxSizing: 'border-box',
                  overflow: 'hidden',
                }}
                onClick={(e) => {
                  // If extra items exist and click was on the badge or dropdown toggle, toggle dropdown
                  const target = e.target as HTMLElement
                  if (extraCount > 0 && target.closest('.extra-badge-btn')) {
                    e.stopPropagation()
                    toggleDropdown(group.domain)
                    return
                  }
                  // Otherwise open primary link
                  void runtimePlatform.openExternal(primaryItem.url).catch((err) => {
                    console.error('Failed to open source URL:', err)
                    window.open(primaryItem.url, '_blank', 'noopener,noreferrer')
                  })
                }}
                onMouseEnter={(e) => {
                  const el = e.currentTarget
                  el.style.background = 'var(--bg-surface-hover)'
                  el.style.borderColor = 'var(--border-strong)'
                  el.style.transform = 'translateY(-1px)'
                }}
                onMouseLeave={(e) => {
                  const el = e.currentTarget
                  el.style.background = 'var(--bg-surface-soft)'
                  el.style.borderColor = 'var(--border-subtle)'
                  el.style.transform = 'translateY(0)'
                }}
              >
                {/* Thumbnail (if this source has an associated image) */}
                {primaryItem.imageUrl && (
                  <div className="source-card-thumbnail" style={{ overflow: 'hidden', background: 'var(--bg-surface-raised)', flexShrink: 0 }}>
                    <img
                      src={resolveMediaUrl(primaryItem.imageUrl)}
                      alt={primaryItem.title}
                      loading="lazy"
                      referrerPolicy="no-referrer"
                      style={{ width: '100%', height: '100%', objectFit: 'cover', display: 'block' }}
                      onError={(e) => {
                        const img = e.currentTarget as HTMLImageElement
                        const rawImage = primaryItem.imageUrl
                        if (rawImage && !img.dataset.proxyAttempted) {
                          img.dataset.proxyAttempted = '1'
                          const resolved = resolveMediaUrl(rawImage)
                          if (/^https?:\/\//.test(resolved)) {
                            img.src = resolveApiProxyUrl(resolved, primaryItem.url)
                            return
                          }
                        }
                        if (img.parentElement) img.parentElement.style.display = 'none'
                      }}
                    />
                  </div>
                )}

                <div className="source-card-content" style={{ display: 'flex', flexDirection: 'column', flex: 1, padding: '10px 12px' }}>
                  {/* Title */}
                  <div
                    title={primaryItem.title}
                    style={{
                      fontSize: '0.8rem',
                      fontWeight: 500,
                      color: 'var(--text-primary)',
                      lineHeight: '1.3',
                      display: '-webkit-box',
                      WebkitLineClamp: 2,
                      WebkitBoxOrient: 'vertical',
                      overflow: 'hidden',
                      marginBottom: '8px',
                      wordBreak: 'break-word',
                    }}
                  >
                    {primaryItem.title}
                  </div>

                  {/* Bottom Row */}
                  <div
                    style={{
                      display: 'flex',
                      alignItems: 'center',
                      justifyContent: 'space-between',
                      marginTop: 'auto',
                      paddingTop: '2px',
                    }}
                  >
                    <div style={{ display: 'flex', alignItems: 'center', gap: '6px', overflow: 'hidden', marginRight: '6px' }}>
                      <img
                        src={group.faviconUrl}
                        alt=""
                        width={14}
                        height={14}
                        style={{ borderRadius: 'var(--radius-xs, 6px)', flexShrink: 0 }}
                        onError={(e) => { (e.currentTarget as HTMLImageElement).style.display = 'none' }}
                      />
                      <span
                        style={{
                          fontSize: '0.73rem',
                          color: 'var(--text-muted)',
                          overflow: 'hidden',
                          textOverflow: 'ellipsis',
                          whiteSpace: 'nowrap',
                        }}
                      >
                        {group.displayDomain}
                      </span>
                    </div>

                    {extraCount > 0 ? (
                      <button
                        type="button"
                        className="extra-badge-btn"
                        title={`${extraCount} extra page${extraCount > 1 ? 's' : ''} from ${group.domain} — click to view`}
                        style={{
                          fontSize: '0.68rem',
                          fontWeight: 600,
                          color: 'var(--interactive-fg)',
                          background: 'var(--accent-subtle)',
                          border: '1px solid var(--accent-border)',
                          padding: '1px 6px',
                          borderRadius: 'var(--radius-xs, 6px)',
                          flexShrink: 0,
                          cursor: 'pointer',
                          display: 'flex',
                          alignItems: 'center',
                          gap: '2px',
                        }}
                        onClick={(e) => {
                          e.stopPropagation()
                          toggleDropdown(group.domain)
                        }}
                      >
                        +{extraCount}
                      </button>
                    ) : (
                      <span style={{ fontSize: '0.7rem', color: 'var(--text-muted)', fontWeight: 500, flexShrink: 0 }}>
                        •{groupIdx + 1}
                      </span>
                    )}
                  </div>
                </div>
              </div>
            </div>
          )
        })}

        {/* Overflow "View X more" Card */}
        {!isExpanded && remainingSourcesCount > 0 && (
          <button
            type="button"
            className="sources-more-button"
            aria-expanded={false}
            onClick={() => setIsExpanded(true)}
            style={{
              display: 'flex',
              alignItems: 'center',
              justifyContent: 'space-between',
              padding: '10px 14px',
              borderRadius: 'var(--radius-xl, 18px)',
              background: 'var(--bg-surface-soft)',
              border: '1px solid var(--border-subtle)',
              cursor: 'pointer',
              transition: 'all 0.15s ease',
              boxSizing: 'border-box',
            }}
            onMouseEnter={(e) => {
              const el = e.currentTarget
              el.style.background = 'var(--bg-surface-hover)'
              el.style.borderColor = 'var(--border-strong)'
              el.style.transform = 'translateY(-1px)'
            }}
            onMouseLeave={(e) => {
              const el = e.currentTarget
              el.style.background = 'var(--bg-surface-soft)'
              el.style.borderColor = 'var(--border-subtle)'
              el.style.transform = 'translateY(0)'
            }}
          >
            {/* Stacked Favicons */}
            <div style={{ display: 'flex', alignItems: 'center' }}>
              {hiddenGroups.slice(0, 3).map((grp, idx) => (
                <img
                  key={idx}
                  src={grp.faviconUrl}
                  alt=""
                  width={18}
                  height={18}
                  style={{
                    borderRadius: '50%',
                    border: '1.5px solid var(--bg-surface)',
                    marginLeft: idx === 0 ? 0 : '-6px',
                    background: 'var(--bg-surface-raised)',
                    objectFit: 'cover',
                  }}
                  onError={(e) => { (e.currentTarget as HTMLImageElement).style.display = 'none' }}
                />
              ))}
            </div>

            <span style={{ fontSize: '0.78rem', fontWeight: 500, color: 'var(--text-secondary)', marginLeft: '8px' }}>
              View {remainingSourcesCount} more
            </span>
          </button>
        )}
      </div>

      {/* Collapse button when expanded */}
      {isExpanded && domainGroups.length > MAX_INITIAL_CARDS && (
        <div style={{ display: 'flex', justifyContent: 'flex-start', marginTop: '4px' }}>
          <button
            type="button"
            onClick={() => {
              setIsExpanded(false)
              setOpenDropdownDomain(null)
            }}
            style={{
              background: 'var(--bg-surface-soft)',
              border: '1px solid var(--border-subtle)',
              borderRadius: 'var(--radius-sm, 8px)',
              padding: '4px 10px',
              color: 'var(--text-secondary)',
              fontSize: '0.73rem',
              fontWeight: 500,
              cursor: 'pointer',
              transition: 'background 0.15s',
            }}
            onMouseEnter={(e) => { (e.currentTarget as HTMLButtonElement).style.background = 'var(--bg-surface-hover)' }}
            onMouseLeave={(e) => { (e.currentTarget as HTMLButtonElement).style.background = 'var(--bg-surface-soft)' }}
          >
            Show less
          </button>
        </div>
      )}

      {/* Sub-links Popover Dropdown portaled to document.body so it floats on top of everything */}
      {activeGroup && typeof document !== 'undefined' && createPortal(
        <div
          ref={popoverRef}
          className="source-links-popover"
          style={{
            position: 'fixed',
            top: popoverPos.top,
            left: popoverPos.left,
            width: popoverPos.width,
            maxHeight: popoverPos.maxHeight,
            background: 'var(--bg-overlay)',
            border: '1px solid var(--border-default)',
            borderRadius: 'var(--radius-lg, 14px)',
            boxShadow: '0 16px 36px rgba(0, 0, 0, 0.55), 0 4px 12px rgba(0, 0, 0, 0.4)',
            zIndex: 10000,
            padding: '6px',
            display: 'flex',
            flexDirection: 'column',
            gap: '4px',
            boxSizing: 'border-box',
            overflow: 'hidden',
          }}
          onClick={(e) => e.stopPropagation()}
        >
          <div
            style={{
              display: 'flex',
              alignItems: 'center',
              justifyContent: 'space-between',
              padding: '4px 6px',
              borderBottom: '1px solid var(--border-subtle)',
              flexShrink: 0,
            }}
          >
            <span style={{ fontSize: '0.72rem', fontWeight: 600, color: 'var(--text-muted)' }}>
              All links from {activeGroup.domain} ({activeGroup.items.length})
            </span>
            <button
              type="button"
              style={{
                background: 'none',
                border: 'none',
                color: 'var(--text-muted)',
                cursor: 'pointer',
                fontSize: '0.85rem',
                padding: '0 4px',
                lineHeight: 1,
                borderRadius: 'var(--radius-xs, 6px)',
              }}
              onClick={() => setOpenDropdownDomain(null)}
              aria-label="Close"
            >
              ✕
            </button>
          </div>
          <div
            className="source-links-popover-list"
            style={{
              flex: 1,
              overflowY: 'auto',
              display: 'flex',
              flexDirection: 'column',
              gap: '4px',
              paddingRight: '2px',
              overscrollBehavior: 'contain',
            }}
          >
            {activeGroup.items.map((item, itemIdx) => (
              <a
                key={itemIdx}
                href={item.url}
                target="_blank"
                rel="noopener noreferrer"
                style={{
                  display: 'flex',
                  flexDirection: 'column',
                  gap: '2px',
                  padding: '6px 8px',
                  borderRadius: 'var(--radius-sm, 8px)',
                  color: 'var(--text-primary)',
                  textDecoration: 'none',
                  fontSize: '0.75rem',
                  background: 'var(--bg-surface-soft)',
                  transition: 'background 0.15s',
                  flexShrink: 0,
                }}
                onClick={(e) => {
                  e.preventDefault()
                  void runtimePlatform.openExternal(item.url).catch((err) => {
                    console.error('Failed to open source URL:', err)
                    window.open(item.url, '_blank', 'noopener,noreferrer')
                  })
                }}
                onMouseEnter={(e) => { (e.currentTarget as HTMLAnchorElement).style.background = 'var(--bg-surface-hover)' }}
                onMouseLeave={(e) => { (e.currentTarget as HTMLAnchorElement).style.background = 'var(--bg-surface-soft)' }}
              >
                <div style={{ fontWeight: 500, overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>
                  {itemIdx + 1}. {item.title}
                </div>
                <div style={{ fontSize: '0.68rem', color: 'var(--text-muted)', overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>
                  {item.url}
                </div>
              </a>
            ))}
          </div>
        </div>,
        document.body
      )}
    </div>
  )
})

export default SourcesBlock
