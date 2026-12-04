import React, { useCallback, useEffect, useState } from 'react'
import { RefreshCw, Gauge, ArrowUpRight } from 'lucide-react'
import {
  runtimePlatform,
  type ProviderUsageReport,
  type UsageAnalyticsReport,
  type UsageBucket,
} from '../../platform'

function ringColorForFraction(fraction: number): string {
  if (fraction >= 0.5) return '#22c55e'
  if (fraction >= 0.2) return '#f59e0b'
  return '#ef4444'
}

const QuotaRing: React.FC<{ fraction: number }> = ({ fraction }) => {
  const clamped = Math.max(0, Math.min(1, fraction))
  const radius = 8
  const circumference = 2 * Math.PI * radius
  const dashOffset = circumference * (1 - clamped)
  const color = ringColorForFraction(clamped)

  return (
    <svg width="20" height="20" viewBox="0 0 20 20" aria-hidden="true" style={{ flexShrink: 0 }}>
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

const BucketRow: React.FC<{ bucket: UsageBucket }> = ({ bucket }) => {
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
          <div style={{ fontSize: '11.5px', opacity: 0.6, marginTop: '2px' }}>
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

export const UsagePanel: React.FC = () => {
  const [report, setReport] = useState<ProviderUsageReport | null>(null)
  const [summary30d, setSummary30d] = useState<UsageAnalyticsReport | null>(null)
  const [loading, setLoading] = useState(true)
  const [refreshing, setRefreshing] = useState(false)

  const load = useCallback(async (forceRefresh = false) => {
    if (forceRefresh) {
      setRefreshing(true)
    } else {
      setLoading(true)
    }
    try {
      const [data, stats] = await Promise.all([
        runtimePlatform.getProviderUsage(forceRefresh),
        runtimePlatform.getUsageAnalytics(30),
      ])
      setReport(data)
      setSummary30d(stats)
    } catch {
      setReport({ providers: [], fetchedAt: 0 })
    } finally {
      setLoading(false)
      setRefreshing(false)
    }
  }, [])

  useEffect(() => {
    void load(false)
  }, [load])

  return (
    <div className="model-detail-container" style={{ display: 'flex', flexDirection: 'column', gap: '10px' }}>
      <div
        style={{
          display: 'flex',
          alignItems: 'center',
          justifyContent: 'space-between',
          paddingBottom: '6px',
          borderBottom: '1px solid rgba(148, 163, 184, 0.16)',
        }}
      >
        <div style={{ display: 'inline-flex', alignItems: 'center', gap: '6px', fontSize: '13px', fontWeight: 600 }}>
          <Gauge size={14} />
          <span>Subscription Usage</span>
        </div>
        <button
          type="button"
          className="btn-secondary btn-small"
          disabled={loading || refreshing}
          onClick={() => void load(true)}
          title="Refresh quota usage"
          style={{
            display: 'inline-flex',
            alignItems: 'center',
            gap: '4px',
            padding: '3px 8px',
            fontSize: '11.5px',
          }}
        >
          <RefreshCw size={11} className={refreshing ? 'spin' : undefined} />
          <span>{refreshing ? 'Refreshing...' : 'Refresh'}</span>
        </button>
      </div>

      {loading ? (
        <div style={{ fontSize: '12.5px', opacity: 0.7, padding: '16px 4px', textAlign: 'center' }}>
          Fetching subscription quota...
        </div>
      ) : !report || report.providers.length === 0 ? (
        <div style={{ fontSize: '12px', opacity: 0.7, padding: '12px 4px', lineHeight: 1.5 }}>
          No OAuth or CLI subscription providers detected yet. Sign in via Settings or install <code>agy</code> CLI to view quota limits.
        </div>
      ) : (
        <div style={{ display: 'flex', flexDirection: 'column', gap: '12px', overflowY: 'auto' }}>
          {report.providers.map((card, cardIdx) => (
            <div
              key={`${card.provider}-${card.source}-${cardIdx}`}
              style={{
                display: 'flex',
                flexDirection: 'column',
                gap: '8px',
                paddingTop: cardIdx > 0 ? '10px' : 0,
                borderTop: cardIdx > 0 ? '1px solid rgba(148, 163, 184, 0.16)' : undefined,
              }}
            >
              {card.error ? (
                <div style={{ fontSize: '12px', color: '#f59e0b' }}>
                  <strong>{card.label}:</strong> {card.error}
                </div>
              ) : (
                card.groups.map((group, groupIdx) => (
                  <div
                    key={`${group.name}-${groupIdx}`}
                    style={{
                      paddingTop: groupIdx > 0 ? '8px' : 0,
                      borderTop: groupIdx > 0 ? '1px solid rgba(148, 163, 184, 0.12)' : undefined,
                    }}
                  >
                    <div
                      style={{
                        fontSize: '12px',
                        fontWeight: 600,
                        opacity: 0.65,
                        marginBottom: '4px',
                      }}
                    >
                      {group.name}
                    </div>
                    {group.buckets.map((bucket) => (
                      <BucketRow key={bucket.id || bucket.name} bucket={bucket} />
                    ))}
                  </div>
                ))
              )}
            </div>
          ))}
        </div>
      )}

      <div
        style={{
          marginTop: 'auto',
          paddingTop: '8px',
          borderTop: '1px solid rgba(148, 163, 184, 0.16)',
          display: 'flex',
          alignItems: 'center',
          justifyContent: 'space-between',
          gap: '8px',
        }}
      >
        <span style={{ fontSize: '11.5px', opacity: 0.68, fontVariantNumeric: 'tabular-nums' }}>
          {summary30d && summary30d.totalTurns > 0
            ? `30d: ${
                summary30d.totals.totalTokens >= 1_000_000
                  ? `${(summary30d.totals.totalTokens / 1_000_000).toFixed(2)}M`
                  : summary30d.totals.totalTokens >= 1_000
                  ? `${(summary30d.totals.totalTokens / 1_000).toFixed(1)}K`
                  : summary30d.totals.totalTokens
              } tok · ~US$${summary30d.totalCostUsd.toFixed(2)}`
            : '30d analytics ready'}
        </span>
        <button
          type="button"
          className="btn-secondary btn-small"
          onClick={() => window.dispatchEvent(new CustomEvent('mint:open-usage-dashboard'))}
          style={{
            display: 'inline-flex',
            alignItems: 'center',
            gap: '4px',
            padding: '4px 8px',
            fontSize: '11.5px',
          }}
        >
          <span>Full Dashboard</span>
          <ArrowUpRight size={12} />
        </button>
      </div>
    </div>
  )
}
