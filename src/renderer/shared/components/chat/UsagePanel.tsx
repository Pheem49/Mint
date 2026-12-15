import React, { useCallback, useEffect, useState } from 'react'
import { RefreshCw, Gauge, ArrowUpRight } from 'lucide-react'
import {
  runtimePlatform,
  type ProviderUsageReport,
  type UsageAnalyticsReport,
} from '../../platform'
import { SubscriptionQuotaList } from '../usage/SubscriptionQuotaSection'

export interface UsagePanelProps {
  onOpenFullDashboard?: () => void
  fullDashboardLabel?: string
}

export const UsagePanel: React.FC<UsagePanelProps> = ({
  onOpenFullDashboard,
  fullDashboardLabel = 'Full Dashboard',
}) => {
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

      <div style={{ overflowY: 'auto' }}>
        <SubscriptionQuotaList report={report} loading={loading} layout="stack" />
      </div>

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
          onClick={() => {
            if (onOpenFullDashboard) {
              onOpenFullDashboard()
            } else {
              window.dispatchEvent(new CustomEvent('mint:open-usage-dashboard'))
            }
          }}
          style={{
            display: 'inline-flex',
            alignItems: 'center',
            gap: '4px',
            padding: '4px 8px',
            fontSize: '11.5px',
          }}
        >
          <span>{fullDashboardLabel}</span>
          <ArrowUpRight size={12} />
        </button>
      </div>
    </div>
  )
}
