import React, { useCallback, useEffect, useMemo, useState } from 'react'
import { RefreshCw, ArrowLeft, Gauge } from 'lucide-react'
import {
  runtimePlatform,
  type DailyUsageBucket,
  type ProviderUsageReport,
  type UsageAnalyticsReport,
} from '../../platform'

interface UsageDashboardProps {
  onBack?: () => void
  compact?: boolean
}

const PROVIDER_COLORS: Record<string, string> = {
  gemini: '#ec4899',
  openai: '#a78bfa',
  anthropic: '#fb923c',
  deepseek: '#38bdf8',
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

const MiniRing: React.FC<{ fraction: number; label: string }> = ({ fraction, label }) => {
  const clamped = Math.max(0, Math.min(1, fraction))
  const r = 6.5
  const c = 2 * Math.PI * r
  const offset = c * (1 - clamped)
  const color = clamped >= 0.5 ? '#22c55e' : clamped >= 0.2 ? '#f59e0b' : '#ef4444'
  const pct = Math.round(clamped * 100)
  return (
    <span
      title={`${label}: ${pct}% remaining`}
      style={{
        display: 'inline-flex',
        alignItems: 'center',
        gap: '5px',
        padding: '3px 8px',
        borderRadius: '999px',
        border: '1px solid rgba(148, 163, 184, 0.2)',
        background: 'rgba(148, 163, 184, 0.06)',
        fontSize: '12px',
        fontVariantNumeric: 'tabular-nums',
      }}
    >
      <svg width="16" height="16" viewBox="0 0 16 16" aria-hidden="true">
        <circle cx="8" cy="8" r={r} fill="none" stroke="rgba(148,163,184,0.25)" strokeWidth="2.2" />
        <circle
          cx="8"
          cy="8"
          r={r}
          fill="none"
          stroke={color}
          strokeWidth="2.2"
          strokeDasharray={c}
          strokeDashoffset={offset}
          strokeLinecap="round"
          transform="rotate(-90 8 8)"
        />
      </svg>
      <span>{label}</span>
      <strong>{pct}%</strong>
    </span>
  )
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

  const chartHeight = 200
  const yTicks = [1, 0.75, 0.5, 0.25]
  const labelStride = Math.max(1, Math.ceil(daily.length / 6))
  const hovered = hoveredIdx !== null ? daily[hoveredIdx] : null

  return (
    <div style={{ display: 'flex', flexDirection: 'column', gap: '8px', position: 'relative' }}>
      <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between' }}>
        <span style={{ fontSize: '13px', fontWeight: 600 }}>
          {metric === 'cost' ? 'Daily Estimated Cost' : 'Daily Token Usage'}
        </span>
        {hovered ? (
          <span style={{ fontSize: '12px', opacity: 0.85, fontVariantNumeric: 'tabular-nums' }}>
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
            minWidth: '54px',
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

        {/* Bars */}
        <div style={{ flex: 1, minWidth: 0 }}>
          <div
            style={{
              height: `${chartHeight}px`,
              display: 'flex',
              alignItems: 'flex-end',
              gap: daily.length > 40 ? '2px' : '5px',
              borderBottom: '1px solid rgba(148, 163, 184, 0.18)',
              paddingBottom: '2px',
            }}
          >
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
                    opacity: hoveredIdx !== null && !isHovered ? 0.55 : 1,
                    transition: 'opacity 100ms ease',
                  }}
                >
                  <div
                    style={{
                      width: '100%',
                      maxWidth: '16px',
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

  const compactQuotaBadges = useMemo(() => {
    const out: { key: string; label: string; fraction: number }[] = []
    for (const card of quota?.providers ?? []) {
      for (const group of card.groups) {
        const fiveH = group.buckets.find((b) => b.window === '5h')
        if (fiveH) {
          const shortLabel = group.name.includes('Antigravity')
            ? group.name.includes('Claude')
              ? 'agy 3P 5h'
              : 'agy Gemini 5h'
            : group.name.includes('Codex') || group.name.includes('ChatGPT')
            ? 'Codex 5h'
            : `${group.name.split(' ')[0]} 5h`
          out.push({
            key: `${card.provider}-${group.name}-5h`,
            label: shortLabel,
            fraction: fiveH.remainingFraction,
          })
        }
      }
    }
    return out.slice(0, 4)
  }, [quota])

  return (
    <div
      style={{
        height: '100%',
        overflowY: 'auto',
        padding: compact ? '14px 16px 28px' : '24px 32px 40px 80px',
        maxWidth: compact ? undefined : '1240px',
        margin: compact ? undefined : '0 auto',
        display: 'flex',
        flexDirection: 'column',
        gap: compact ? '14px' : '20px',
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
          {compactQuotaBadges.map((b) => (
            <MiniRing key={b.key} fraction={b.fraction} label={b.label} />
          ))}

          <select
            aria-label="Filter provider"
            value={providerFilter}
            onChange={(e) => setProviderFilter(e.target.value)}
            style={{
              padding: '5px 10px',
              borderRadius: '8px',
              fontSize: '12.5px',
              background: 'rgba(148, 163, 184, 0.1)',
              border: '1px solid rgba(148, 163, 184, 0.25)',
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
              border: '1px solid rgba(148, 163, 184, 0.25)',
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
              border: '1px solid rgba(148, 163, 184, 0.25)',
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

      {/* Main Hero Grid: Left Breakdown + Right Daily Stacked Chart */}
      <div
        style={{
          display: 'grid',
          gridTemplateColumns: compact ? '1fr' : 'minmax(260px, 1fr) minmax(320px, 1.8fr)',
          gap: compact ? '18px' : '24px',
          padding: compact ? '14px' : '20px',
          borderRadius: '14px',
          border: '1px solid rgba(148, 163, 184, 0.18)',
          background: 'rgba(148, 163, 184, 0.04)',
        }}
      >
        {/* Left: Headline + Provider Breakdown */}
        <div style={{ display: 'flex', flexDirection: 'column', gap: '14px' }}>
          <div>
            <div style={{ fontSize: compact ? '26px' : '34px', fontWeight: 700, letterSpacing: '-0.02em', fontVariantNumeric: 'tabular-nums' }}>
              {metric === 'cost'
                ? formatUsd(analytics?.totalCostUsd ?? 0)
                : `${formatTokens(analytics?.totals.totalTokens ?? 0)} tokens`}
            </div>
            <div style={{ fontSize: '12.5px', opacity: 0.65, marginTop: '4px' }}>
              {analytics?.totalSessions ?? 0} sessions · {analytics?.totalTurns ?? 0} turns · Estimated API equivalent (USD)
            </div>
          </div>

          <div style={{ display: 'flex', flexDirection: 'column', gap: '12px' }}>
            {!analytics || analytics.byProvider.length === 0 ? (
              <div style={{ fontSize: '12.5px', opacity: 0.65 }}>
                No turns recorded yet. Start chatting to populate daily usage & cost analytics.
              </div>
            ) : (
              analytics.byProvider.map((item) => (
                <div key={item.provider} style={{ display: 'flex', flexDirection: 'column', gap: '2px' }}>
                  <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', fontSize: '13.5px', fontWeight: 600 }}>
                    <span style={{ display: 'inline-flex', alignItems: 'center', gap: '8px' }}>
                      <span
                        style={{
                          width: '8px',
                          height: '8px',
                          borderRadius: '999px',
                          background: colorForProvider(item.provider),
                          display: 'inline-block',
                        }}
                      />
                      <span>{item.label}</span>
                    </span>
                    <span style={{ fontVariantNumeric: 'tabular-nums' }}>
                      {metric === 'cost' ? formatUsd(item.costUsd) : formatTokens(item.totalTokens)}
                    </span>
                  </div>
                  <div style={{ fontSize: '11.5px', opacity: 0.6, paddingLeft: '16px' }}>
                    {item.costSharePct.toFixed(1)}% of total · {formatTokens(item.totalTokens)} tokens · {item.turns} turns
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

      {/* Bottom Totals Grid */}
      <div
        style={{
          padding: '18px 20px',
          borderRadius: '14px',
          border: '1px solid rgba(148, 163, 184, 0.18)',
          background: 'rgba(148, 163, 184, 0.04)',
          display: 'flex',
          flexDirection: 'column',
          gap: '14px',
        }}
      >
        <div style={{ fontSize: '14px', fontWeight: 600 }}>Totals</div>
        <div
          style={{
            display: 'grid',
            gridTemplateColumns: compact ? 'repeat(2, minmax(0, 1fr))' : 'repeat(auto-fit, minmax(180px, 1fr))',
            gap: compact ? '12px' : '16px',
          }}
        >
          {[
            { label: 'Tokens (excl. cache)', value: formatTokens(analytics?.totals.uncachedTokens ?? 0) },
            { label: 'Total Processed Tokens', value: formatTokens(analytics?.totals.totalTokens ?? 0) },
            { label: 'Input Tokens', value: formatTokens(analytics?.totals.inputTokens ?? 0) },
            { label: 'Output Tokens', value: formatTokens(analytics?.totals.outputTokens ?? 0) },
            { label: 'Cached Input', value: formatTokens(analytics?.totals.cachedTokens ?? 0) },
            { label: 'Thinking Tokens', value: formatTokens(analytics?.totals.thinkingTokens ?? 0) },
            { label: 'Completed Turns', value: String(analytics?.totalTurns ?? 0) },
            { label: 'Active Sessions', value: String(analytics?.totalSessions ?? 0) },
          ].map((stat) => (
            <div key={stat.label} style={{ display: 'flex', flexDirection: 'column', gap: '4px' }}>
              <span style={{ fontSize: '12px', opacity: 0.65 }}>{stat.label}</span>
              <span style={{ fontSize: '18px', fontWeight: 600, fontVariantNumeric: 'tabular-nums' }}>
                {stat.value}
              </span>
            </div>
          ))}
        </div>
      </div>
    </div>
  )
}
