import React from 'react'
import type { CliUsageSummary, ProviderUsageReport, UsageBucket } from '../../platform'
import ProviderBrandIcon from '../ui/ProviderBrandIcon'

function formatCompactTokens(n: number): string {
  if (n >= 1_000_000) return `${(n / 1_000_000).toFixed(2)}M`
  if (n >= 1_000) return `${(n / 1_000).toFixed(1)}K`
  return String(n)
}

const CliUsageStatsBody: React.FC<{ stats: CliUsageSummary }> = ({ stats }) => {
  const windows = [stats.today, stats.last7d]
  return (
    <div style={{ display: 'flex', flexDirection: 'column', gap: '8px', marginTop: '2px' }}>
      <div style={{ display: 'grid', gridTemplateColumns: 'repeat(2, minmax(0, 1fr))', gap: '8px' }}>
        {windows.map((w) => (
          <div
            key={w.label}
            style={{
              padding: '8px 10px',
              borderRadius: '8px',
              background: 'rgba(148, 163, 184, 0.06)',
              border: '1px solid rgba(148, 163, 184, 0.12)',
              display: 'flex',
              flexDirection: 'column',
              gap: '3px',
            }}
          >
            <div style={{ fontSize: '11px', fontWeight: 600, opacity: 0.65 }}>{w.label}</div>
            <div style={{ fontSize: '14px', fontWeight: 700, fontVariantNumeric: 'tabular-nums' }}>
              {formatCompactTokens(w.totalTokens)} tok
            </div>
            <div style={{ fontSize: '11px', opacity: 0.72, fontVariantNumeric: 'tabular-nums' }}>
              {Math.round(w.cacheHitPct)}% cache · {w.costUsd === 0 ? 'Free' : `$${w.costUsd.toFixed(2)}`}
            </div>
            <div style={{ fontSize: '10.5px', opacity: 0.56, fontVariantNumeric: 'tabular-nums' }}>
              {w.sessions} sessions · {w.prompts} prompts
            </div>
          </div>
        ))}
      </div>

      {stats.topModels && stats.topModels.length > 0 && (
        <div style={{ display: 'flex', flexDirection: 'column', gap: '4px', paddingTop: '2px' }}>
          <div style={{ fontSize: '11px', fontWeight: 600, opacity: 0.6 }}>Models (7d)</div>
          {stats.topModels.map((m) => (
            <div
              key={m.model}
              style={{
                display: 'flex',
                alignItems: 'center',
                justifyContent: 'space-between',
                gap: '8px',
                fontSize: '12px',
                padding: '3px 0',
              }}
            >
              <span
                style={{
                  minWidth: 0,
                  overflow: 'hidden',
                  textOverflow: 'ellipsis',
                  whiteSpace: 'nowrap',
                  fontWeight: 500,
                }}
                title={m.model}
              >
                {m.model}
              </span>
              <span
                style={{
                  flexShrink: 0,
                  fontSize: '11.5px',
                  opacity: 0.75,
                  fontVariantNumeric: 'tabular-nums',
                }}
              >
                {formatCompactTokens(m.totalTokens)} · {Math.round(m.cacheHitPct)}% cache ·{' '}
                {m.costUsd === 0 ? 'Free' : `$${m.costUsd.toFixed(2)}`}
              </span>
            </div>
          ))}
        </div>
      )}
    </div>
  )
}

export function ringColorForFraction(fraction: number): string {
  if (fraction >= 0.5) return '#22c55e'
  if (fraction >= 0.2) return '#f59e0b'
  return '#ef4444'
}

export const QuotaRing: React.FC<{ fraction: number; size?: number }> = ({ fraction, size = 20 }) => {
  const clamped = Math.max(0, Math.min(1, fraction))
  const radius = 8
  const circumference = 2 * Math.PI * radius
  const dashOffset = circumference * (1 - clamped)
  const color = ringColorForFraction(clamped)

  return (
    <svg width={size} height={size} viewBox="0 0 20 20" aria-hidden="true" style={{ flexShrink: 0 }}>
      <circle
        cx="10"
        cy="10"
        r={radius}
        fill="none"
        stroke="rgba(148, 163, 184, 0.22)"
        strokeWidth="2.4"
      />
      <circle
        cx="10"
        cy="10"
        r={radius}
        fill="none"
        stroke={color}
        strokeWidth="2.4"
        strokeDasharray={circumference}
        strokeDashoffset={dashOffset}
        strokeLinecap="round"
        transform="rotate(-90 10 10)"
      />
    </svg>
  )
}

export const QuotaBucketRow: React.FC<{ bucket: UsageBucket }> = ({ bucket }) => {
  const pct = Math.round(Math.max(0, Math.min(1, bucket.remainingFraction)) * 100)
  return (
    <div
      style={{
        display: 'flex',
        alignItems: 'center',
        justifyContent: 'space-between',
        gap: '12px',
        padding: '6px 0',
      }}
    >
      <div style={{ minWidth: 0 }}>
        <div style={{ fontSize: '13px', fontWeight: 500, lineHeight: 1.3 }}>{bucket.name}</div>
        {bucket.resetInLabel && (
          <div style={{ fontSize: '11.5px', opacity: 0.58, marginTop: '2px' }}>
            {bucket.resetInLabel}
          </div>
        )}
      </div>
      <div style={{ display: 'inline-flex', alignItems: 'center', gap: '8px', flexShrink: 0 }}>
        <span style={{ fontSize: '13px', fontWeight: 600, fontVariantNumeric: 'tabular-nums' }}>
          {pct}%
        </span>
        <QuotaRing fraction={bucket.remainingFraction} />
      </div>
    </div>
  )
}

function inferIconTarget(provider: string, groupName: string): { provider: string; model: string } {
  const g = groupName.toLowerCase()
  if (g.includes('claude')) return { provider: 'anthropic', model: 'claude' }
  if (g.includes('codex') || g.includes('chatgpt') || g.includes('gpt')) {
    return { provider: 'openai', model: 'gpt' }
  }
  if (g.includes('gemini')) return { provider: 'gemini', model: 'gemini' }
  return { provider, model: groupName }
}

interface SubscriptionQuotaListProps {
  report: ProviderUsageReport | null
  loading?: boolean
  layout?: 'stack' | 'grid'
}

export const SubscriptionQuotaList: React.FC<SubscriptionQuotaListProps> = ({
  report,
  loading = false,
  layout = 'stack',
}) => {
  if (loading && (!report || report.providers.length === 0)) {
    return (
      <div style={{ fontSize: '12.5px', opacity: 0.65, padding: '14px 4px', textAlign: 'center' }}>
        Fetching subscription quota...
      </div>
    )
  }

  if (!report || report.providers.length === 0) {
    return (
      <div style={{ fontSize: '12px', opacity: 0.65, padding: '8px 2px', lineHeight: 1.5 }}>
        No CLI subscription quota providers detected yet. Install <code>agy</code> (Antigravity), <code>claude</code> (Claude Code), or <code>codex</code> CLI to view quota limits.
      </div>
    )
  }

  // Flatten provider cards into renderable groups, CLI usage stats cards, and error notices
  const items: Array<
    | { kind: 'error'; key: string; label: string; error: string }
    | { kind: 'stats'; key: string; provider: string; label: string; stats: CliUsageSummary }
    | {
        kind: 'group'
        key: string
        provider: string
        name: string
        subtitle?: string
        buckets: UsageBucket[]
      }
  > = []

  report.providers.forEach((card, cardIdx) => {
    if (card.error) {
      items.push({
        kind: 'error',
        key: `err-${card.provider}-${cardIdx}`,
        label: card.label,
        error: card.error,
      })
    } else {
      if (card.stats) {
        items.push({
          kind: 'stats',
          key: `stats-${card.provider}-${cardIdx}`,
          provider: card.provider,
          label: `${card.label} Usage`,
          stats: card.stats,
        })
      }
      card.groups.forEach((group, groupIdx) => {
        items.push({
          kind: 'group',
          key: `${card.provider}-${group.name}-${cardIdx}-${groupIdx}`,
          provider: card.provider,
          name: group.name,
          subtitle: card.source === 'claude_cli' ? group.description ?? undefined : undefined,
          buckets: group.buckets,
        })
      })
    }
  })

  if (layout === 'grid') {
    return (
      <div
        style={{
          display: 'grid',
          gridTemplateColumns: 'repeat(auto-fit, minmax(260px, 1fr))',
          gap: '12px',
        }}
      >
        {items.map((item) => {
          if (item.kind === 'error') {
            return (
              <div
                key={item.key}
                style={{
                  padding: '12px 14px',
                  borderRadius: '10px',
                  border: '1px solid rgba(245, 158, 11, 0.25)',
                  background: 'rgba(245, 158, 11, 0.06)',
                  fontSize: '12px',
                  color: '#f59e0b',
                }}
              >
                <strong>{item.label}:</strong> {item.error}
              </div>
            )
          }
          if (item.kind === 'stats') {
            return (
              <div
                key={item.key}
                style={{
                  padding: '12px 14px',
                  borderRadius: '10px',
                  border: '1px solid rgba(148, 163, 184, 0.14)',
                  background: 'rgba(148, 163, 184, 0.03)',
                  display: 'flex',
                  flexDirection: 'column',
                  gap: '6px',
                }}
              >
                <div
                  style={{
                    display: 'inline-flex',
                    alignItems: 'center',
                    gap: '7px',
                    fontSize: '12px',
                    fontWeight: 600,
                    opacity: 0.78,
                  }}
                >
                  <ProviderBrandIcon provider={item.provider} model={item.provider} size={14} />
                  <span>{item.label}</span>
                </div>
                <CliUsageStatsBody stats={item.stats} />
              </div>
            )
          }
          const icon = inferIconTarget(item.provider, item.name)
          return (
            <div
              key={item.key}
              style={{
                padding: '12px 14px',
                borderRadius: '10px',
                border: '1px solid rgba(148, 163, 184, 0.14)',
                background: 'rgba(148, 163, 184, 0.03)',
                display: 'flex',
                flexDirection: 'column',
                gap: '4px',
              }}
            >
              <div
                style={{
                  display: 'flex',
                  alignItems: 'center',
                  justifyContent: 'space-between',
                  gap: '8px',
                  marginBottom: '4px',
                }}
              >
                <div
                  style={{
                    display: 'inline-flex',
                    alignItems: 'center',
                    gap: '7px',
                    fontSize: '12px',
                    fontWeight: 600,
                    opacity: 0.72,
                  }}
                >
                  <ProviderBrandIcon provider={icon.provider} model={icon.model} size={14} />
                  <span>{item.name}</span>
                </div>
                {item.subtitle && (
                  <span style={{ fontSize: '10.5px', opacity: 0.5 }}>{item.subtitle}</span>
                )}
              </div>
              {item.buckets.map((bucket) => (
                <QuotaBucketRow key={bucket.id || bucket.name} bucket={bucket} />
              ))}
            </div>
          )
        })}
      </div>
    )
  }

  return (
    <div style={{ display: 'flex', flexDirection: 'column', gap: '10px' }}>
      {items.map((item, idx) => {
        if (item.kind === 'error') {
          return (
            <div
              key={item.key}
              style={{
                fontSize: '12px',
                color: '#f59e0b',
                paddingTop: idx > 0 ? '8px' : 0,
                borderTop: idx > 0 ? '1px solid rgba(148, 163, 184, 0.14)' : undefined,
              }}
            >
              <strong>{item.label}:</strong> {item.error}
            </div>
          )
        }
        if (item.kind === 'stats') {
          return (
            <div
              key={item.key}
              style={{
                paddingTop: idx > 0 ? '10px' : 0,
                borderTop: idx > 0 ? '1px solid rgba(148, 163, 184, 0.14)' : undefined,
              }}
            >
              <div
                style={{
                  display: 'inline-flex',
                  alignItems: 'center',
                  gap: '7px',
                  fontSize: '12px',
                  fontWeight: 600,
                  opacity: 0.72,
                  marginBottom: '6px',
                }}
              >
                <ProviderBrandIcon provider={item.provider} model={item.provider} size={14} />
                <span>{item.label}</span>
              </div>
              <CliUsageStatsBody stats={item.stats} />
            </div>
          )
        }
        const icon = inferIconTarget(item.provider, item.name)
        return (
          <div
            key={item.key}
            style={{
              paddingTop: idx > 0 ? '10px' : 0,
              borderTop: idx > 0 ? '1px solid rgba(148, 163, 184, 0.14)' : undefined,
            }}
          >
            <div
              style={{
                display: 'flex',
                alignItems: 'center',
                justifyContent: 'space-between',
                gap: '8px',
                marginBottom: '4px',
              }}
            >
              <div
                style={{
                  display: 'inline-flex',
                  alignItems: 'center',
                  gap: '7px',
                  fontSize: '12px',
                  fontWeight: 600,
                  opacity: 0.68,
                }}
              >
                <ProviderBrandIcon provider={icon.provider} model={icon.model} size={14} />
                <span>{item.name}</span>
              </div>
              {item.subtitle && (
                <span style={{ fontSize: '10.5px', opacity: 0.48 }}>{item.subtitle}</span>
              )}
            </div>
            {item.buckets.map((bucket) => (
              <QuotaBucketRow key={bucket.id || bucket.name} bucket={bucket} />
            ))}
          </div>
        )
      })}
    </div>
  )
}
