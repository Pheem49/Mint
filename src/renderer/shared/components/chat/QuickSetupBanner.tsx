import { useEffect, useState } from 'react'
import { runtimePlatform, type DetectedProvider, type EnvironmentDiscovery } from '../../platform'

interface QuickSetupBannerProps {
  onApplyProvider: (item: DetectedProvider) => Promise<void> | void
}

export function QuickSetupBanner({ onApplyProvider }: QuickSetupBannerProps) {
  const [discovery, setDiscovery] = useState<EnvironmentDiscovery | null>(null)
  const [dismissed, setDismissed] = useState(false)
  const [applyingProvider, setApplyingProvider] = useState<string | null>(null)

  useEffect(() => {
    let active = true
    runtimePlatform
      .discoverEnvironment()
      .then((res) => {
        if (active) setDiscovery(res)
      })
      .catch(() => {})
    return () => {
      active = false
    }
  }, [])

  if (dismissed || !discovery || discovery.hasConfiguredProvider) {
    return null
  }

  const handleApply = async (item: DetectedProvider) => {
    setApplyingProvider(item.provider)
    try {
      await onApplyProvider(item)
      setDiscovery({ ...discovery, hasConfiguredProvider: true })
    } finally {
      setApplyingProvider(null)
    }
  }

  return (
    <div
      className="quick-setup-banner"
      role="region"
      aria-label="Quick provider setup"
      style={{
        marginTop: '14px',
        padding: '12px 14px',
        borderRadius: '12px',
        border: '1px solid var(--border-default, rgba(255,255,255,0.12))',
        background: 'var(--bg-surface-soft, rgba(255,255,255,0.04))',
        maxWidth: '520px',
        width: '100%',
        textAlign: 'left',
        fontSize: '13px',
      }}
    >
      <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: '8px', marginBottom: '8px' }}>
        <strong style={{ fontSize: '13px', color: 'var(--text-main)' }}>
          {discovery.detected.length > 0
            ? 'Detected on your machine — 1-click setup'
            : 'Connect a local model or API key to get started'}
        </strong>
        <button
          type="button"
          onClick={() => setDismissed(true)}
          aria-label="Dismiss quick setup"
          style={{
            background: 'transparent',
            border: 0,
            color: 'var(--text-muted)',
            cursor: 'pointer',
            fontSize: '12px',
            padding: '2px 6px',
          }}
        >
          Dismiss
        </button>
      </div>
      {discovery.detected.length > 0 ? (
        <div style={{ display: 'flex', flexWrap: 'wrap', gap: '8px' }}>
          {discovery.detected.map((item) => {
            const key = `${item.provider}:${item.baseUrl || item.source}`
            const busy = applyingProvider === item.provider
            return (
              <button
                key={key}
                type="button"
                disabled={busy}
                onClick={() => {
                  void handleApply(item)
                }}
                style={{
                  padding: '6px 12px',
                  borderRadius: '999px',
                  border: '1px solid var(--accent, #22d3ee)',
                  background: 'color-mix(in srgb, var(--accent, #22d3ee) 14%, transparent)',
                  color: 'var(--text-main)',
                  fontSize: '12.5px',
                  fontWeight: 500,
                  cursor: busy ? 'wait' : 'pointer',
                }}
              >
                {busy ? 'Connecting…' : `Use ${item.label}${item.defaultModel ? ` · ${item.defaultModel}` : ''}`}
              </button>
            )
          })}
        </div>
      ) : (
        <button
          type="button"
          onClick={() => window.dispatchEvent(new CustomEvent('mint:open-settings'))}
          style={{
            padding: '6px 12px',
            borderRadius: '8px',
            border: '1px solid var(--border-default, rgba(255,255,255,0.16))',
            background: 'var(--bg-surface, rgba(255,255,255,0.06))',
            color: 'var(--text-main)',
            fontSize: '12.5px',
            cursor: 'pointer',
          }}
        >
          Open Settings
        </button>
      )}
    </div>
  )
}
