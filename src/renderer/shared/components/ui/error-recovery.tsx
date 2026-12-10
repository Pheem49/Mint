import { lazy, Suspense } from 'react'
import { ArrowLeft, RefreshCw } from 'lucide-react'
import { Button } from './button'
import './voice-powered-orb.css'
import './error-recovery.css'

const OrbFallback = () => (
  <div className="w-full h-full relative voice-powered-orb" data-fallback="true" aria-hidden="true">
    <span className="voice-powered-orb__fallback" />
  </div>
)

const VoicePoweredOrb = lazy(() =>
  import('./voice-powered-orb')
    .then((m) => ({ default: m.VoicePoweredOrb }))
    .catch(() => ({ default: OrbFallback })),
)

export interface ErrorRecoveryProps {
  onBackToChat: () => void
  onRefresh: () => void
}

/** The application fallback must work independently of the loaded app's theme. */
export function ErrorRecovery({ onBackToChat, onRefresh }: ErrorRecoveryProps) {
  return (
    <main className="error-recovery" style={{ flex: 1, minHeight: 0, overflowY: 'auto', color: 'var(--text-primary, #f4f4f5)' }}>
      <div className="error-recovery-content">
        <div className="error-recovery-orb" style={{ width: 'min(280px, 60vw, 34vh)', aspectRatio: '1' }}>
          <Suspense fallback={<OrbFallback />}>
            <VoicePoweredOrb animate={false} enableVoiceControl={false} hue={0} />
          </Suspense>
        </div>
        <div className="error-recovery-copy" role="alert">
          <p className="error-recovery-label">APPLICATION ERROR</p>
          <h1>Mint needs to refresh</h1>
          <p>An asset failed to load or a new version was deployed. Refreshing will load the latest version.</p>
        </div>
        <div className="error-recovery-actions">
          <Button type="button" variant="outline" size="lg" onClick={onBackToChat}>
            <ArrowLeft size={16} aria-hidden="true" />Back to Chat
          </Button>
          <Button type="button" size="lg" onClick={onRefresh}>
            <RefreshCw size={16} aria-hidden="true" />Refresh &amp; Update
          </Button>
        </div>
      </div>
    </main>
  )
}
