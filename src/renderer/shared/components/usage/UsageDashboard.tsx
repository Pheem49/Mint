import React, { useCallback, useEffect, useMemo, useState } from 'react'
import { RefreshCw, ArrowLeft, Gauge, ChevronRight, ChevronDown } from 'lucide-react'
import {
  runtimePlatform,
  type DailyUsageBucket,
  type ModelUsageBreakdown,
  type ProviderUsageReport,
  type UsageAnalyticsReport,
} from '../../platform'
import ProviderBrandIcon from '../ui/ProviderBrandIcon'
import { SubscriptionQuotaList } from './SubscriptionQuotaSection'

interface UsageDashboardProps {
  onBack?: () => void
  compact?: boolean
}

type BreakdownTab = 'models' | 'providers' | 'daily'

const PROVIDER_COLORS: Record<string, string> = {
  gemini: '#e05a8d',
  openai: '#c084fc',
  anthropic: '#e07a52',
  deepseek: '#38bdf8',
  grok: '#4fd1c5',
  xai: '#4fd1c5',
  openrouter: '#facc15',
  ollama: '#34d399',
  local_openai: '#2dd4bf',
  huggingface: '#f472b6',
}

function colorForProvider(provider: string): string {
  return PROVIDER_COLORS[provider.toLowerCase()] || '#94a3b8'
}

function formatTokens(n: number): string {
  if (n >= 1_000_000) return `${(n / 1_000_000).toFixed(2)}M`
  if (n >= 1_000) return `${(n / 1_000).toFixed(1)}K`
  return String(n)
}

function formatUsd(n: number): string {
  if (n > 0 && n < 0.01) return `US$${n.toFixed(4)}`
  return `US$${n.toFixed(2)}`
}

function formatShortDate(dateKey: string): string {
  const parts = dateKey.split('-')
  if (parts.length !== 3) return dateKey
  const monthIdx = Number(parts[1]) - 1
  const day = Number(parts[2])
  const months = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec']
  return `${day} ${months[monthIdx] || parts[1]}`
}

function formatDateFromUnix(ts?: number | null): string {
  if (!ts) return '—'
  try {
    return new Date(ts * 1000).toLocaleDateString(undefined, {
      year: 'numeric',
      month: 'numeric',
      day: 'numeric',
    })
  } catch {
    return '—'
  }
}

function formatDateTimeFromUnix(ts?: number | null): string {
  if (!ts) return '—'
  try {
    return new Date(ts * 1000).toLocaleString(undefined, {
      year: 'numeric',
      month: 'numeric',
      day: 'numeric',
      hour: '2-digit',
      minute: '2-digit',
      second: '2-digit',
    })
  } catch {
    return '—'
  }
}

const StackedDailyChart: React.FC<{
  daily: DailyUsageBucket[]
  metric: 'cost' | 'tokens'
  providersOrder: string[]
}> = ({ daily, metric, providersOrder }) => {
  const [hoveredIdx, setHoveredIdx] = useState<number | null>(null)

  const maxVal = useMemo(() => {
    const vals = daily.map((d) => (metric === 'cost' ? d.totalCostUsd : d.totalTokens))
    return Math.max(...vals, metric === 'cost' ? 0.01 : 100)
  }, [daily, metric])

  if (daily.length === 0) {
    return (
      <div style={{ padding: '48px 16px', textAlign: 'center', opacity: 0.6, fontSize: '13px' }}>
        No daily usage data in this period yet.
      </div>
    )
  }

  const chartHeight = 204
  const yTicks = [1, 0.75, 0.5, 0.25]
  const labelStride = Math.max(1, Math.ceil(daily.length / 6))
  const hovered = hoveredIdx !== null ? daily[hoveredIdx] : null

  return (
    <div style={{ display: 'flex', flexDirection: 'column', gap: '10px', position: 'relative' }}>
      <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: '8px', flexWrap: 'wrap' }}>
        <span style={{ fontSize: '13px', fontWeight: 600 }}>
          {metric === 'cost' ? 'Daily Estimated Cost' : 'Daily Token Usage'}
        </span>
        {hovered ? (
          <span style={{ fontSize: '12px', opacity: 0.9, fontVariantNumeric: 'tabular-nums' }}>
            {formatShortDate(hovered.dateKey)} · {formatUsd(hovered.totalCostUsd)} · {formatTokens(hovered.totalTokens)} tokens
          </span>
        ) : (
          <span style={{ fontSize: '12px', opacity: 0.55 }}>Hover a bar for daily breakdown</span>
        )}
      </div>

      <div style={{ display: 'flex', gap: '10px', alignItems: 'flex-end' }}>
        {/* Y-Axis */}
        <div
          style={{
            height: `${chartHeight}px`,
            display: 'flex',
            flexDirection: 'column',
            justifyContent: 'space-between',
            fontSize: '11px',
            opacity: 0.55,
            textAlign: 'right',
            minWidth: '56px',
            paddingBottom: '4px',
            fontVariantNumeric: 'tabular-nums',
          }}
        >
          {yTicks.map((t) => (
            <span key={t}>
              {metric === 'cost' ? formatUsd(maxVal * t) : formatTokens(Math.round(maxVal * t))}
            </span>
          ))}
        </div>

        {/* Bars + subtle horizontal guide lines */}
        <div style={{ flex: 1, minWidth: 0, position: 'relative' }}>
          <div
            style={{
              height: `${chartHeight}px`,
              position: 'relative',
              display: 'flex',
              alignItems: 'flex-end',
              gap: daily.length > 40 ? '2px' : '5px',
              borderBottom: '1px solid rgba(148, 163, 184, 0.2)',
              paddingBottom: '1px',
            }}
          >
            {/* Subtle horizontal gridlines */}
            {yTicks.map((t) => (
              <div
                key={`grid-${t}`}
                aria-hidden="true"
                style={{
                  position: 'absolute',
                  left: 0,
                  right: 0,
                  bottom: `${t * 100}%`,
                  borderTop: '1px solid rgba(148, 163, 184, 0.08)',
                  pointerEvents: 'none',
                }}
              />
            ))}

            {daily.map((bucket, idx) => {
              const total = metric === 'cost' ? bucket.totalCostUsd : bucket.totalTokens
              const totalPct = Math.min(100, (total / maxVal) * 100)
              const isHovered = hoveredIdx === idx
              const slices = providersOrder
                .map((p) => ({ provider: p, slice: bucket.byProvider[p] }))
                .filter((item) => item.slice && (metric === 'cost' ? item.slice.costUsd > 0 : item.slice.totalTokens > 0))

              return (
                <div
                  key={bucket.dateKey}
                  onMouseEnter={() => setHoveredIdx(idx)}
                  onMouseLeave={() => setHoveredIdx(null)}
                  style={{
                    flex: 1,
                    height: '100%',
                    display: 'flex',
                    flexDirection: 'column',
                    justifyContent: 'flex-end',
                    alignItems: 'center',
                    cursor: 'pointer',
                    position: 'relative',
                    zIndex: 1,
                    opacity: hoveredIdx !== null && !isHovered ? 0.45 : 1,
                    transition: 'opacity 120ms ease',
                  }}
                >
                  <div
                    style={{
                      width: '100%',
                      maxWidth: '14px',
                      height: `${Math.max(total > 0 ? 3 : 0, totalPct)}%`,
                      display: 'flex',
                      flexDirection: 'column-reverse',
                      borderRadius: '4px 4px 1px 1px',
                      overflow: 'hidden',
                    }}
                  >
                    {slices.map(({ provider, slice }) => {
                      const val = metric === 'cost' ? slice.costUsd : slice.totalTokens
                      const segPct = total > 0 ? (val / total) * 100 : 0
                      return (
                        <div
                          key={provider}
                          style={{
                            width: '100%',
                            height: `${segPct}%`,
                            background: colorForProvider(provider),
                          }}
                        />
                      )
                    })}
                  </div>
                </div>
              )
            })}
          </div>

          {/* X-Axis */}
          <div
            style={{
              display: 'flex',
              justifyContent: 'space-between',
              marginTop: '6px',
              fontSize: '11px',
              opacity: 0.55,
            }}
          >
            {daily.map((b, idx) =>
              idx % labelStride === 0 || idx === daily.length - 1 ? (
                <span key={b.dateKey}>{formatShortDate(b.dateKey)}</span>
              ) : null,
            )}
          </div>
        </div>
      </div>
    </div>
  )
}

export default function UsageDashboard({ onBack, compact = false }: UsageDashboardProps) {
  const [days, setDays] = useState<number>(30)
  const [providerFilter, setProviderFilter] = useState<string>('all')
  const [metric, setMetric] = useState<'cost' | 'tokens'>('cost')
  const [breakdownTab, setBreakdownTab] = useState<BreakdownTab>('models')
  const [quotaExpanded, setQuotaExpanded] = useState(true)
  const [aboutOpen, setAboutOpen] = useState(false)
  const [analytics, setAnalytics] = useState<UsageAnalyticsReport | null>(null)
  const [quota, setQuota] = useState<ProviderUsageReport | null>(null)
  const [loading, setLoading] = useState(true)

  const refresh = useCallback(
    async (forceQuota = false, silent = false) => {
      if (!silent) setLoading(true)
      try {
        const [a, q] = await Promise.all([
          runtimePlatform.getUsageAnalytics(days, providerFilter),
          runtimePlatform.getProviderUsage(forceQuota),
        ])
        setAnalytics(a)
        setQuota(q)
      } finally {
        if (!silent) setLoading(false)
      }
    },
    [days, providerFilter],
  )

  useEffect(() => {
    void refresh(false, false)
  }, [refresh])

  // Event-driven auto-refresh: silently update analytics ~600ms after each chat reply
  // (giving SQLite's best-effort usage write time to flush) + 60s quota refresh while open.
  useEffect(() => {
    let timer: ReturnType<typeof setTimeout> | null = null
    const onUsageUpdated = () => {
      if (timer) clearTimeout(timer)
      timer = setTimeout(() => {
        void refresh(false, true)
      }, 600)
    }
    window.addEventListener('mint:usage-updated', onUsageUpdated)
    const interval = setInterval(() => {
      if (!document.hidden) void refresh(false, true)
    }, 60_000)
    return () => {
      window.removeEventListener('mint:usage-updated', onUsageUpdated)
      if (timer) clearTimeout(timer)
      clearInterval(interval)
    }
  }, [refresh])

  const providersOrder = useMemo(() => {
    const set = new Set<string>()
    for (const p of analytics?.byProvider ?? []) set.add(p.provider)
    for (const d of analytics?.daily ?? []) {
      for (const k of Object.keys(d.byProvider)) set.add(k)
    }
    return Array.from(set)
  }, [analytics])

  const hasSubscriptionQuota = (quota?.providers.length ?? 0) > 0

  const activeDailyRows = useMemo(() => {
    const totalCost = analytics?.totalCostUsd ?? 0
    const totalTok = analytics?.totals.totalTokens ?? 0
    return [...(analytics?.daily ?? [])]
      .filter((d) => d.totalTokens > 0 || d.totalCostUsd > 0)
      .reverse()
      .map((d) => {
        const turns = Object.values(d.byProvider).reduce((acc, s) => acc + (s.turns ?? 0), 0)
        const sharePct =
          totalCost > 0
            ? (d.totalCostUsd / totalCost) * 100
            : totalTok > 0
            ? (d.totalTokens / totalTok) * 100
            : 0
        return {
          ...d,
          turns,
          sharePct,
          providers: Object.keys(d.byProvider),
        }
      })
  }, [analytics])

  const modelRows: ModelUsageBreakdown[] = analytics?.byModel ?? []
  const inputTokens = analytics?.totals.inputTokens ?? 0
  const cachedTokens = analytics?.totals.cachedTokens ?? 0
  const uncachedInputTokens = Math.max(0, inputTokens - cachedTokens)

  const sectionCardStyle: React.CSSProperties = {
    padding: compact ? '14px 16px' : '20px 22px',
    borderRadius: '14px',
    border: '1px solid rgba(148, 163, 184, 0.16)',
    background: 'rgba(148, 163, 184, 0.035)',
  }

  return (
    <div
      style={{
        height: '100%',
        overflowY: 'auto',
        padding: compact ? '14px 16px 28px' : '24px 32px 44px 80px',
        maxWidth: compact ? undefined : '1160px',
        margin: compact ? undefined : '0 auto',
        display: 'flex',
        flexDirection: 'column',
        gap: compact ? '16px' : '22px',
      }}
    >
      {/* Top Bar */}
      <div
        style={{
          display: 'flex',
          alignItems: 'center',
          justifyContent: 'space-between',
          gap: '10px',
          flexWrap: 'wrap',
        }}
      >
        <div style={{ display: 'flex', alignItems: 'center', gap: '10px' }}>
          {!compact && onBack && (
            <button
              type="button"
              className="btn-secondary btn-small"
              onClick={onBack}
              style={{ display: 'inline-flex', alignItems: 'center', gap: '4px' }}
            >
              <ArrowLeft size={13} />
              <span>Chat</span>
            </button>
          )}
          <div style={{ display: 'inline-flex', alignItems: 'center', gap: '8px', fontSize: compact ? '14px' : '16px', fontWeight: 600 }}>
            <Gauge size={compact ? 15 : 18} />
            <span>Usage & Quota Analytics</span>
          </div>
        </div>

        <div style={{ display: 'flex', alignItems: 'center', gap: '8px', flexWrap: 'wrap' }}>
          <select
            aria-label="Filter provider"
            value={providerFilter}
            onChange={(e) => setProviderFilter(e.target.value)}
            style={{
              padding: '5px 10px',
              borderRadius: '8px',
              fontSize: '12.5px',
              background: 'rgba(148, 163, 184, 0.1)',
              border: '1px solid rgba(148, 163, 184, 0.22)',
              color: 'inherit',
            }}
          >
            <option value="all">All providers</option>
            <option value="gemini">Gemini</option>
            <option value="openai">OpenAI / ChatGPT</option>
            <option value="anthropic">Claude</option>
            <option value="deepseek">DeepSeek</option>
            <option value="ollama">Ollama</option>
          </select>

          <select
            aria-label="Metric"
            value={metric}
            onChange={(e) => setMetric(e.target.value as 'cost' | 'tokens')}
            style={{
              padding: '5px 10px',
              borderRadius: '8px',
              fontSize: '12.5px',
              background: 'rgba(148, 163, 184, 0.1)',
              border: '1px solid rgba(148, 163, 184, 0.22)',
              color: 'inherit',
            }}
          >
            <option value="cost">Est. Cost (USD)</option>
            <option value="tokens">Tokens</option>
          </select>

          <select
            aria-label="Time range"
            value={days}
            onChange={(e) => setDays(Number(e.target.value))}
            style={{
              padding: '5px 10px',
              borderRadius: '8px',
              fontSize: '12.5px',
              background: 'rgba(148, 163, 184, 0.1)',
              border: '1px solid rgba(148, 163, 184, 0.22)',
              color: 'inherit',
            }}
          >
            <option value={7}>Last 7 days</option>
            <option value={30}>Last 30 days</option>
            <option value={90}>Last 90 days</option>
            <option value={0}>All time</option>
          </select>

          <button
            type="button"
            className="btn-secondary btn-small"
            disabled={loading}
            onClick={() => void refresh(true)}
            style={{ display: 'inline-flex', alignItems: 'center', gap: '4px' }}
          >
            <RefreshCw size={12} className={loading ? 'spin' : undefined} />
            <span>Refresh</span>
          </button>
        </div>
      </div>

      {/* Subscription Quota Card (clean grouped Weekly + 5h/Daily limits like Subscription Usage) */}
      {(hasSubscriptionQuota || loading) && (
        <div style={{ ...sectionCardStyle, display: 'flex', flexDirection: 'column', gap: quotaExpanded ? '12px' : '0' }}>
          <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: '8px' }}>
            <button
              type="button"
              onClick={() => setQuotaExpanded((v) => !v)}
              style={{
                display: 'inline-flex',
                alignItems: 'center',
                gap: '6px',
                background: 'none',
                border: 'none',
                padding: 0,
                color: 'inherit',
                cursor: 'pointer',
                fontSize: '14px',
                fontWeight: 600,
              }}
            >
              {quotaExpanded ? <ChevronDown size={14} /> : <ChevronRight size={14} />}
              <span>Subscription Usage</span>
            </button>
            <span style={{ fontSize: '11.5px', opacity: 0.55 }}>
              {quotaExpanded ? 'Click to collapse' : 'Click to expand'}
            </span>
          </div>
          {quotaExpanded && (
            <SubscriptionQuotaList
              report={quota}
              loading={loading}
              layout={compact ? 'stack' : 'grid'}
            />
          )}
        </div>
      )}

      {/* Hero Section: Left Summary + Provider List with Brand Icons | Right Stacked Daily Bar Chart */}
      <div
        style={{
          ...sectionCardStyle,
          display: 'grid',
          gridTemplateColumns: compact ? '1fr' : 'minmax(270px, 1fr) minmax(340px, 1.85fr)',
          gap: compact ? '18px' : '28px',
          alignItems: 'start',
        }}
      >
        {/* Left: Headline + Provider Breakdown */}
        <div style={{ display: 'flex', flexDirection: 'column', gap: '18px' }}>
          <div>
            <div
              style={{
                fontSize: compact ? '28px' : '36px',
                fontWeight: 700,
                letterSpacing: '-0.025em',
                lineHeight: 1.1,
                fontVariantNumeric: 'tabular-nums',
              }}
            >
              {metric === 'cost'
                ? formatUsd(analytics?.totalCostUsd ?? 0)
                : `${formatTokens(analytics?.totals.totalTokens ?? 0)} tokens`}
            </div>
            <div style={{ fontSize: '12.5px', opacity: 0.6, marginTop: '6px' }}>
              {analytics?.totalSessions ?? 0} sessions · {analytics?.totalTurns ?? 0} turns · Estimated API · USD
            </div>
          </div>

          <div style={{ display: 'flex', flexDirection: 'column', gap: '14px' }}>
            {!analytics || analytics.byProvider.length === 0 ? (
              <div style={{ fontSize: '12.5px', opacity: 0.65 }}>
                No turns recorded yet. Start chatting to populate daily usage & cost analytics.
              </div>
            ) : (
              analytics.byProvider.map((item) => (
                <div key={item.provider} style={{ display: 'flex', flexDirection: 'column', gap: '3px' }}>
                  <div
                    style={{
                      display: 'flex',
                      alignItems: 'center',
                      justifyContent: 'space-between',
                      fontSize: '13.5px',
                      fontWeight: 600,
                      gap: '8px',
                    }}
                  >
                    <span style={{ display: 'inline-flex', alignItems: 'center', gap: '8px', minWidth: 0 }}>
                      <span
                        style={{
                          width: '7px',
                          height: '7px',
                          borderRadius: '999px',
                          background: colorForProvider(item.provider),
                          flexShrink: 0,
                        }}
                      />
                      <ProviderBrandIcon provider={item.provider} size={15} />
                      <span style={{ overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>
                        {item.label}
                      </span>
                    </span>
                    <span style={{ fontVariantNumeric: 'tabular-nums', flexShrink: 0 }}>
                      {metric === 'cost' ? formatUsd(item.costUsd) : formatTokens(item.totalTokens)}
                    </span>
                  </div>
                  <div style={{ fontSize: '12px', opacity: 0.58, paddingLeft: '15px', fontVariantNumeric: 'tabular-nums' }}>
                    {item.costSharePct.toFixed(1)}% of known cost · {formatTokens(item.totalTokens)} tokens
                  </div>
                </div>
              ))
            )}
          </div>
        </div>

        {/* Right: Stacked Daily Bar Chart */}
        <StackedDailyChart
          daily={analytics?.daily ?? []}
          metric={metric}
          providersOrder={providersOrder}
        />
      </div>

      {/* Totals Grid (3-col full / 2-col compact) */}
      <div style={{ ...sectionCardStyle, display: 'flex', flexDirection: 'column', gap: '14px' }}>
        <div style={{ fontSize: '14px', fontWeight: 600 }}>Totals</div>
        <div
          style={{
            display: 'grid',
            gridTemplateColumns: compact ? 'repeat(2, minmax(0, 1fr))' : 'repeat(3, minmax(0, 1fr))',
            gap: compact ? '14px 12px' : '18px 24px',
          }}
        >
          {[
            { label: 'Tokens (excl. cache)', value: formatTokens(analytics?.totals.uncachedTokens ?? 0) },
            { label: 'Total Processed Tokens', value: formatTokens(analytics?.totals.totalTokens ?? 0) },
            { label: 'Cached Input', value: formatTokens(cachedTokens) },
            { label: 'Uncached Input', value: formatTokens(uncachedInputTokens) },
            { label: 'Output Tokens', value: formatTokens(analytics?.totals.outputTokens ?? 0) },
            { label: 'Thinking Tokens', value: formatTokens(analytics?.totals.thinkingTokens ?? 0) },
            { label: 'Completed Turns', value: String(analytics?.totalTurns ?? 0) },
            { label: 'Active Sessions', value: String(analytics?.totalSessions ?? 0) },
          ].map((stat) => (
            <div key={stat.label} style={{ display: 'flex', flexDirection: 'column', gap: '4px' }}>
              <span style={{ fontSize: '12px', opacity: 0.6 }}>{stat.label}</span>
              <span style={{ fontSize: compact ? '16px' : '18px', fontWeight: 600, fontVariantNumeric: 'tabular-nums' }}>
                {stat.value}
              </span>
            </div>
          ))}
        </div>
      </div>

      {/* Breakdown Details Table with Segmented Tabs (Models | Providers | Daily) */}
      <div style={{ ...sectionCardStyle, display: 'flex', flexDirection: 'column', gap: '14px' }}>
        <div
          style={{
            display: 'flex',
            alignItems: 'center',
            justifyContent: 'space-between',
            gap: '10px',
            flexWrap: 'wrap',
          }}
        >
          <div style={{ fontSize: '14px', fontWeight: 600 }}>Details</div>
          <div
            role="tablist"
            aria-label="Usage breakdown dimension"
            style={{
              display: 'inline-flex',
              padding: '3px',
              borderRadius: '10px',
              background: 'rgba(148, 163, 184, 0.1)',
              border: '1px solid rgba(148, 163, 184, 0.14)',
              gap: '2px',
            }}
          >
            {(
              [
                { id: 'models', label: 'Models' },
                { id: 'providers', label: 'Providers' },
                { id: 'daily', label: 'Daily' },
              ] as const
            ).map((tab) => {
              const active = breakdownTab === tab.id
              return (
                <button
                  key={tab.id}
                  type="button"
                  role="tab"
                  aria-selected={active}
                  onClick={() => setBreakdownTab(tab.id)}
                  style={{
                    padding: '4px 12px',
                    borderRadius: '7px',
                    border: 'none',
                    fontSize: '12px',
                    fontWeight: active ? 600 : 500,
                    cursor: 'pointer',
                    color: 'inherit',
                    background: active ? 'rgba(148, 163, 184, 0.22)' : 'transparent',
                    opacity: active ? 1 : 0.65,
                    transition: 'background 120ms ease, opacity 120ms ease',
                  }}
                >
                  {tab.label}
                </button>
              )
            })}
          </div>
        </div>

        {/* Models Tab */}
        {breakdownTab === 'models' && (
          modelRows.length === 0 ? (
            <div style={{ fontSize: '12.5px', opacity: 0.6, padding: '8px 0' }}>
              No model usage recorded in this period.
            </div>
          ) : (
            <div style={{ overflowX: 'auto' }}>
              <table
                style={{
                  width: '100%',
                  borderCollapse: 'collapse',
                  fontSize: '13px',
                  fontVariantNumeric: 'tabular-nums',
                }}
              >
                <thead>
                  <tr style={{ borderBottom: '1px solid rgba(148, 163, 184, 0.14)', opacity: 0.58, fontSize: '12px' }}>
                    <th style={{ textAlign: 'left', fontWeight: 500, padding: '0 8px 10px 0' }}>Model</th>
                    <th style={{ textAlign: 'right', fontWeight: 500, padding: '0 8px 10px' }}>Cost</th>
                    <th style={{ textAlign: 'right', fontWeight: 500, padding: '0 8px 10px' }}>Share</th>
                    <th style={{ textAlign: 'right', fontWeight: 500, padding: '0 0 10px 8px' }}>Tokens</th>
                  </tr>
                </thead>
                <tbody>
                  {modelRows.map((m) => (
                    <tr
                      key={`${m.provider}:${m.model}`}
                      style={{ borderBottom: '1px solid rgba(148, 163, 184, 0.08)' }}
                    >
                      <td style={{ padding: '11px 8px 11px 0' }}>
                        <div style={{ display: 'flex', alignItems: 'center', gap: '9px' }}>
                          <ProviderBrandIcon provider={m.provider} model={m.model} size={16} />
                          <div style={{ display: 'flex', flexDirection: 'column', gap: '1px', minWidth: 0 }}>
                            <span style={{ fontWeight: 500, overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>
                              {m.model}
                            </span>
                            <span style={{ fontSize: '11px', opacity: 0.55 }}>
                              {m.turns} turns
                              {m.cachedTokens > 0 ? ` · ${formatTokens(m.cachedTokens)} cached` : ''}
                              {m.thinkingTokens > 0 ? ` · ${formatTokens(m.thinkingTokens)} thinking` : ''}
                            </span>
                          </div>
                        </div>
                      </td>
                      <td style={{ textAlign: 'right', padding: '11px 8px', whiteSpace: 'nowrap' }}>
                        {formatUsd(m.costUsd)}
                      </td>
                      <td style={{ textAlign: 'right', padding: '11px 8px', opacity: 0.75, whiteSpace: 'nowrap' }}>
                        {m.costSharePct.toFixed(1)}%
                      </td>
                      <td style={{ textAlign: 'right', padding: '11px 0 11px 8px', whiteSpace: 'nowrap' }}>
                        {formatTokens(m.totalTokens)}
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          )
        )}

        {/* Providers Tab */}
        {breakdownTab === 'providers' && (
          !analytics || analytics.byProvider.length === 0 ? (
            <div style={{ fontSize: '12.5px', opacity: 0.6, padding: '8px 0' }}>
              No provider usage recorded in this period.
            </div>
          ) : (
            <div style={{ overflowX: 'auto' }}>
              <table
                style={{
                  width: '100%',
                  borderCollapse: 'collapse',
                  fontSize: '13px',
                  fontVariantNumeric: 'tabular-nums',
                }}
              >
                <thead>
                  <tr style={{ borderBottom: '1px solid rgba(148, 163, 184, 0.14)', opacity: 0.58, fontSize: '12px' }}>
                    <th style={{ textAlign: 'left', fontWeight: 500, padding: '0 8px 10px 0' }}>Provider</th>
                    <th style={{ textAlign: 'right', fontWeight: 500, padding: '0 8px 10px' }}>Cost</th>
                    <th style={{ textAlign: 'right', fontWeight: 500, padding: '0 8px 10px' }}>Share</th>
                    <th style={{ textAlign: 'right', fontWeight: 500, padding: '0 0 10px 8px' }}>Tokens</th>
                  </tr>
                </thead>
                <tbody>
                  {analytics.byProvider.map((p) => (
                    <tr
                      key={p.provider}
                      style={{ borderBottom: '1px solid rgba(148, 163, 184, 0.08)' }}
                    >
                      <td style={{ padding: '11px 8px 11px 0' }}>
                        <div style={{ display: 'flex', alignItems: 'center', gap: '9px' }}>
                          <ProviderBrandIcon provider={p.provider} size={16} />
                          <div style={{ display: 'flex', flexDirection: 'column', gap: '1px' }}>
                            <span style={{ fontWeight: 500 }}>{p.label}</span>
                            <span style={{ fontSize: '11px', opacity: 0.55 }}>
                              {p.turns} turns · In {formatTokens(p.inputTokens)} · Out {formatTokens(p.outputTokens)}
                            </span>
                          </div>
                        </div>
                      </td>
                      <td style={{ textAlign: 'right', padding: '11px 8px', whiteSpace: 'nowrap' }}>
                        {formatUsd(p.costUsd)}
                      </td>
                      <td style={{ textAlign: 'right', padding: '11px 8px', opacity: 0.75, whiteSpace: 'nowrap' }}>
                        {p.costSharePct.toFixed(1)}%
                      </td>
                      <td style={{ textAlign: 'right', padding: '11px 0 11px 8px', whiteSpace: 'nowrap' }}>
                        {formatTokens(p.totalTokens)}
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          )
        )}

        {/* Daily Tab */}
        {breakdownTab === 'daily' && (
          activeDailyRows.length === 0 ? (
            <div style={{ fontSize: '12.5px', opacity: 0.6, padding: '8px 0' }}>
              No daily activity recorded in this period.
            </div>
          ) : (
            <div style={{ overflowX: 'auto' }}>
              <table
                style={{
                  width: '100%',
                  borderCollapse: 'collapse',
                  fontSize: '13px',
                  fontVariantNumeric: 'tabular-nums',
                }}
              >
                <thead>
                  <tr style={{ borderBottom: '1px solid rgba(148, 163, 184, 0.14)', opacity: 0.58, fontSize: '12px' }}>
                    <th style={{ textAlign: 'left', fontWeight: 500, padding: '0 8px 10px 0' }}>Date</th>
                    <th style={{ textAlign: 'right', fontWeight: 500, padding: '0 8px 10px' }}>Cost</th>
                    <th style={{ textAlign: 'right', fontWeight: 500, padding: '0 8px 10px' }}>Share</th>
                    <th style={{ textAlign: 'right', fontWeight: 500, padding: '0 0 10px 8px' }}>Tokens</th>
                  </tr>
                </thead>
                <tbody>
                  {activeDailyRows.map((d) => (
                    <tr
                      key={d.dateKey}
                      style={{ borderBottom: '1px solid rgba(148, 163, 184, 0.08)' }}
                    >
                      <td style={{ padding: '11px 8px 11px 0' }}>
                        <div style={{ display: 'flex', alignItems: 'center', gap: '8px' }}>
                          <span style={{ fontWeight: 500 }}>{formatShortDate(d.dateKey)}</span>
                          <span style={{ display: 'inline-flex', alignItems: 'center', gap: '4px' }}>
                            {d.providers.map((prov) => (
                              <ProviderBrandIcon key={prov} provider={prov} size={13} />
                            ))}
                          </span>
                          <span style={{ fontSize: '11px', opacity: 0.55 }}>{d.turns} turns</span>
                        </div>
                      </td>
                      <td style={{ textAlign: 'right', padding: '11px 8px', whiteSpace: 'nowrap' }}>
                        {formatUsd(d.totalCostUsd)}
                      </td>
                      <td style={{ textAlign: 'right', padding: '11px 8px', opacity: 0.75, whiteSpace: 'nowrap' }}>
                        {d.sharePct.toFixed(1)}%
                      </td>
                      <td style={{ textAlign: 'right', padding: '11px 0 11px 8px', whiteSpace: 'nowrap' }}>
                        {formatTokens(d.totalTokens)}
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          )
        )}
      </div>

      {/* Footer Metadata + Collapsible About Estimates */}
      <div style={{ display: 'flex', flexDirection: 'column', gap: '8px', padding: '0 2px', fontSize: '12px', opacity: 0.65 }}>
        <div>
          Tracking since {formatDateFromUnix(analytics?.firstRecordedAt)} · Updated{' '}
          {formatDateTimeFromUnix(analytics?.generatedAt)}
        </div>
        <div>
          <button
            type="button"
            onClick={() => setAboutOpen((v) => !v)}
            style={{
              display: 'inline-flex',
              alignItems: 'center',
              gap: '4px',
              background: 'none',
              border: 'none',
              padding: 0,
              color: 'inherit',
              cursor: 'pointer',
              fontSize: '12px',
              fontWeight: 500,
            }}
          >
            {aboutOpen ? <ChevronDown size={13} /> : <ChevronRight size={13} />}
            <span>About these estimates</span>
          </button>
          {aboutOpen && (
            <div style={{ marginTop: '6px', paddingLeft: '17px', lineHeight: 1.55, opacity: 0.85, maxWidth: '720px' }}>
              Dollar figures are public-API equivalent estimates calculated from recorded input, cached input, and
              output tokens per model. Local providers (Ollama, Local OpenAI) are counted as US$0.00. When using
              subscription or CLI OAuth plans (e.g. Antigravity, Claude Code, ChatGPT Codex), actual billing follows
              your plan quota shown in the rings above.
            </div>
          )}
        </div>
      </div>
    </div>
  )
}
