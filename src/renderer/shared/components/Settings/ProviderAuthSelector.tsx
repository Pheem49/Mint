import React, { useEffect, useState } from 'react'
import {
  KeyRound,
  ShieldCheck,
  Terminal,
  RefreshCw,
  LogOut,
  CheckCircle2,
  AlertCircle,
  Download,
  ExternalLink,
  Copy,
  Clock,
  X,
} from 'lucide-react'
import {
  runtimePlatform,
  type OAuthSessionStart,
  type ProviderAuthStatus,
  type ProviderConnectionTestResult,
} from '../../platform'

function formatExpiryLabel(expiresAt?: number | null): { text: string; expired: boolean } | null {
  if (!expiresAt) return null
  const diff = expiresAt - Math.floor(Date.now() / 1000)
  if (diff <= 0) return { text: 'Expired', expired: true }
  if (diff < 3600) return { text: `Expires in ${Math.max(1, Math.floor(diff / 60))}m`, expired: false }
  if (diff < 86400) return { text: `Expires in ${Math.floor(diff / 3600)}h`, expired: false }
  return { text: `Expires in ${Math.floor(diff / 86400)}d`, expired: false }
}

export type AuthMethodValue = 'api_key' | 'oauth' | 'cli'
export type SupportedAuthProvider = 'openai' | 'gemini' | 'anthropic'

interface ProviderAuthSelectorProps {
  provider: SupportedAuthProvider
  authMethod: AuthMethodValue
  supportedMethods?: AuthMethodValue[]
  status?: ProviderAuthStatus
  onChangeAuthMethod: (method: AuthMethodValue) => void
  onStatusUpdated: () => Promise<void> | void
  oauthClientId?: string
  oauthClientSecret?: string
  onChangeOAuthClientId?: (value: string) => void
  onChangeOAuthClientSecret?: (value: string) => void
  children?: React.ReactNode
}

const DEFAULT_SUPPORTED_METHODS: Record<SupportedAuthProvider, AuthMethodValue[]> = {
  openai: ['api_key', 'oauth', 'cli'],
  gemini: ['api_key', 'oauth', 'cli'],
  anthropic: ['api_key', 'cli'],
}

const LABELS: Record<SupportedAuthProvider, {
  oauthTitle: string
  oauthSubtitle: string
  signInLabel: string
  cliName: string
  cliHint: string
  cliBinaryFallback: string
}> = {
  openai: {
    oauthTitle: 'ChatGPT Subscription',
    oauthSubtitle: 'Use your paid ChatGPT subscription via Codex OAuth — no API key required',
    signInLabel: 'Sign in with ChatGPT',
    cliName: 'Codex CLI',
    cliHint: 'Uses locally installed `codex` CLI session (`codex login`)',
    cliBinaryFallback: 'codex',
  },
  gemini: {
    oauthTitle: 'Google Account (OAuth)',
    oauthSubtitle: 'Use your own Google Cloud OAuth Client ID (GEMINI_OAUTH_CLIENT_ID) — no API key required',
    signInLabel: 'Sign in with Google',
    cliName: 'agy / Gemini CLI',
    cliHint: 'Uses locally installed `agy` (Antigravity CLI) or `gemini` CLI session',
    cliBinaryFallback: 'gemini',
  },
  anthropic: {
    oauthTitle: 'Subscription (OAuth)',
    oauthSubtitle: 'OAuth sign-in is not available for Anthropic',
    signInLabel: 'Sign in with Anthropic',
    cliName: 'Claude Code CLI',
    cliHint: 'Uses locally installed `claude` CLI session (`claude login`)',
    cliBinaryFallback: 'claude',
  },
}

export const ProviderAuthSelector: React.FC<ProviderAuthSelectorProps> = ({
  provider,
  authMethod,
  supportedMethods,
  status,
  onChangeAuthMethod,
  onStatusUpdated,
  oauthClientId,
  oauthClientSecret,
  onChangeOAuthClientId,
  onChangeOAuthClientSecret,
  children,
}) => {
  const [busyAction, setBusyAction] = useState<
    'login' | 'manual' | 'refresh' | 'import' | 'disconnect' | 'test' | null
  >(null)
  const [feedback, setFeedback] = useState<{ ok: boolean; text: string } | null>(null)
  const [pendingSession, setPendingSession] = useState<OAuthSessionStart | null>(null)
  const [manualCallbackInput, setManualCallbackInput] = useState('')
  const [copiedUrl, setCopiedUrl] = useState(false)

  const meta = LABELS[provider]

  // Poll pending split OAuth session until completed, failed, expired, or cancelled.
  useEffect(() => {
    if (!pendingSession) return
    let cancelled = false
    const interval = window.setInterval(async () => {
      if (cancelled) return
      try {
        const poll = await runtimePlatform.pollProviderOAuth(pendingSession.sessionId)
        if (cancelled) return
        if (poll.state === 'completed') {
          setPendingSession(null)
          setManualCallbackInput('')
          setBusyAction(null)
          onChangeAuthMethod('oauth')
          await onStatusUpdated()
          setFeedback({
            ok: true,
            text: poll.status?.summary || 'Signed in successfully.',
          })
        } else if (poll.state === 'failed') {
          setPendingSession(null)
          setBusyAction(null)
          setFeedback({ ok: false, text: poll.error || 'OAuth sign-in failed.' })
        } else if (poll.state === 'not_found') {
          setPendingSession(null)
          setBusyAction(null)
        }
      } catch {
        // Ignore transient network errors while polling
      }
    }, 1500)
    return () => {
      cancelled = true
      window.clearInterval(interval)
    }
  }, [pendingSession, onChangeAuthMethod, onStatusUpdated])

  const handleSignIn = async () => {
    setBusyAction('login')
    setFeedback(null)
    setManualCallbackInput('')
    try {
      const isDesktop = runtimePlatform.isTauriRuntime()
      const session = await runtimePlatform.beginProviderOAuth(provider, isDesktop)
      setPendingSession(session)
      if (!isDesktop && typeof window !== 'undefined') {
        window.open(session.authorizeUrl, '_blank', 'noopener,noreferrer')
      }
      setFeedback({
        ok: true,
        text: session.loopbackActive
          ? 'Finish sign-in in your browser, or paste the callback URL below if connecting remotely.'
          : 'Open the sign-in link in your browser, then paste the redirected callback URL below.',
      })
    } catch (err) {
      setPendingSession(null)
      setFeedback({ ok: false, text: err instanceof Error ? err.message : String(err) })
    } finally {
      setBusyAction(null)
    }
  }

  const handleCompleteManual = async () => {
    if (!pendingSession || !manualCallbackInput.trim()) return
    setBusyAction('manual')
    setFeedback(null)
    try {
      const nextStatus = await runtimePlatform.completeProviderOAuthManual(
        pendingSession.sessionId,
        manualCallbackInput.trim(),
      )
      setPendingSession(null)
      setManualCallbackInput('')
      onChangeAuthMethod('oauth')
      await onStatusUpdated()
      setFeedback({ ok: nextStatus.ready, text: nextStatus.summary || 'Signed in successfully.' })
    } catch (err) {
      setFeedback({ ok: false, text: err instanceof Error ? err.message : String(err) })
    } finally {
      setBusyAction(null)
    }
  }

  const handleRefreshToken = async () => {
    setBusyAction('refresh')
    setFeedback(null)
    try {
      const nextStatus = await runtimePlatform.refreshProviderOAuth(provider)
      await onStatusUpdated()
      setFeedback({ ok: nextStatus.ready, text: nextStatus.summary || 'Refreshed OAuth token.' })
    } catch (err) {
      setFeedback({ ok: false, text: err instanceof Error ? err.message : String(err) })
    } finally {
      setBusyAction(null)
    }
  }

  const handleCopyAuthorizeUrl = async () => {
    if (!pendingSession) return
    try {
      await navigator.clipboard.writeText(pendingSession.authorizeUrl)
      setCopiedUrl(true)
      window.setTimeout(() => setCopiedUrl(false), 1800)
    } catch {
      // ignore clipboard errors
    }
  }

  const handleImportCli = async () => {
    setBusyAction('import')
    setFeedback(null)
    try {
      const nextStatus = await runtimePlatform.importProviderCliAuth(provider)
      setPendingSession(null)
      onChangeAuthMethod('oauth')
      await onStatusUpdated()
      setFeedback({ ok: nextStatus.ready, text: nextStatus.summary || 'Imported CLI session.' })
    } catch (err) {
      setFeedback({ ok: false, text: err instanceof Error ? err.message : String(err) })
    } finally {
      setBusyAction(null)
    }
  }

  const handleDisconnect = async () => {
    setBusyAction('disconnect')
    setFeedback(null)
    try {
      const res = await runtimePlatform.disconnectProviderOAuth(provider)
      setPendingSession(null)
      if (authMethod === 'oauth') {
        onChangeAuthMethod('api_key')
      }
      await onStatusUpdated()
      const cleanDetail = res?.detail
        ? res.detail.replace(/\*\*/g, '')
        : 'Disconnected stored OAuth session.'
      setFeedback({ ok: true, text: cleanDetail })
    } catch (err) {
      setFeedback({ ok: false, text: err instanceof Error ? err.message : String(err) })
    } finally {
      setBusyAction(null)
    }
  }

  const handleTest = async () => {
    setBusyAction('test')
    setFeedback(null)
    try {
      const res: ProviderConnectionTestResult = await runtimePlatform.testProviderConnection(provider, authMethod)
      setFeedback({ ok: res.ok, text: res.detail })
    } catch (err) {
      setFeedback({ ok: false, text: err instanceof Error ? err.message : String(err) })
    } finally {
      setBusyAction(null)
    }
  }

  const effectiveMethods: AuthMethodValue[] = (() => {
    const raw =
      supportedMethods && supportedMethods.length > 0
        ? supportedMethods
        : status?.supportedMethods && status.supportedMethods.length > 0
          ? (status.supportedMethods.filter(
              (m): m is AuthMethodValue => m === 'api_key' || m === 'oauth' || m === 'cli',
            ))
          : DEFAULT_SUPPORTED_METHODS[provider]
    return raw.length > 0 ? raw : DEFAULT_SUPPORTED_METHODS[provider]
  })()

  const allOptions: { id: AuthMethodValue; label: string; icon: React.ReactNode }[] = [
    { id: 'api_key', label: 'API Key', icon: <KeyRound size={13} /> },
    { id: 'oauth', label: meta.oauthTitle, icon: <ShieldCheck size={13} /> },
    { id: 'cli', label: meta.cliName, icon: <Terminal size={13} /> },
  ]
  const options = allOptions.filter((opt) => effectiveMethods.includes(opt.id))

  return (
    <div style={{ display: 'flex', flexDirection: 'column', gap: '10px', marginTop: '4px' }}>
      <div className="setting-row" style={{ flexDirection: 'column', alignItems: 'stretch', gap: '6px' }}>
        <label style={{ fontSize: '12px', opacity: 0.85 }}>Authentication Method</label>
        <div
          role="radiogroup"
          aria-label={`${provider} authentication method`}
          style={{
            display: 'grid',
            gridTemplateColumns: `repeat(${Math.max(1, options.length)}, minmax(0, 1fr))`,
            gap: '6px',
          }}
        >
          {options.map((opt) => {
            const active = authMethod === opt.id
            return (
              <button
                key={opt.id}
                type="button"
                role="radio"
                aria-checked={active}
                onClick={() => {
                  onChangeAuthMethod(opt.id)
                  setFeedback(null)
                }}
                style={{
                  display: 'flex',
                  alignItems: 'center',
                  justifyContent: 'center',
                  gap: '6px',
                  padding: '8px 10px',
                  borderRadius: '8px',
                  fontSize: '12px',
                  fontWeight: active ? 600 : 500,
                  cursor: 'pointer',
                  border: active
                    ? '1px solid var(--accent-color, #10b981)'
                    : '1px solid rgba(148, 163, 184, 0.25)',
                  background: active
                    ? 'rgba(16, 185, 129, 0.14)'
                    : 'rgba(148, 163, 184, 0.06)',
                  color: 'inherit',
                  transition: 'all 120ms ease',
                }}
              >
                {opt.icon}
                <span style={{ whiteSpace: 'nowrap', overflow: 'hidden', textOverflow: 'ellipsis' }}>
                  {opt.label}
                </span>
              </button>
            )
          })}
        </div>
      </div>

      {authMethod === 'api_key' && children}

      {authMethod === 'oauth' && (
        <div
          style={{
            display: 'flex',
            flexDirection: 'column',
            gap: '8px',
            padding: '10px 12px',
            borderRadius: '8px',
            border: '1px solid rgba(148, 163, 184, 0.2)',
            background: 'rgba(148, 163, 184, 0.05)',
          }}
        >
          <div style={{ fontSize: '12px', opacity: 0.85 }}>{meta.oauthSubtitle}</div>
          {status?.oauthConnected ? (
            <div style={{ display: 'flex', flexDirection: 'column', gap: '8px' }}>
              <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: '8px', flexWrap: 'wrap' }}>
                <div style={{ display: 'flex', alignItems: 'center', gap: '6px', fontSize: '12px', color: '#10b981', flexWrap: 'wrap' }}>
                  <CheckCircle2 size={14} />
                  <span>
                    Connected{status.accountLabel ? ` (${status.accountLabel})` : ''}
                    {status.source ? ` · ${status.source}` : ''}
                  </span>
                  {(() => {
                    const exp = formatExpiryLabel(status.expiresAt)
                    if (!exp) return null
                    return (
                      <span
                        style={{
                          display: 'inline-flex',
                          alignItems: 'center',
                          gap: '3px',
                          fontSize: '11px',
                          padding: '1px 6px',
                          borderRadius: '999px',
                          border: exp.expired
                            ? '1px solid rgba(239, 68, 68, 0.45)'
                            : '1px solid rgba(148, 163, 184, 0.3)',
                          color: exp.expired ? '#ef4444' : 'inherit',
                          opacity: exp.expired ? 1 : 0.85,
                        }}
                      >
                        <Clock size={10} />
                        {exp.text}
                      </span>
                    )
                  })()}
                </div>
                <div style={{ display: 'flex', gap: '6px', flexWrap: 'wrap' }}>
                  <button
                    type="button"
                    className="btn-secondary btn-small"
                    disabled={busyAction !== null}
                    onClick={handleRefreshToken}
                    style={{ display: 'inline-flex', alignItems: 'center', gap: '4px' }}
                  >
                    <RefreshCw size={12} />
                    {busyAction === 'refresh' ? 'Refreshing...' : 'Refresh'}
                  </button>
                  <button
                    type="button"
                    className="btn-secondary btn-small"
                    disabled={busyAction !== null}
                    onClick={handleSignIn}
                    style={{ display: 'inline-flex', alignItems: 'center', gap: '4px' }}
                  >
                    <ShieldCheck size={12} />
                    Re-sign in
                  </button>
                  <button
                    type="button"
                    className="btn-secondary btn-small"
                    disabled={busyAction !== null}
                    onClick={handleDisconnect}
                    style={{ display: 'inline-flex', alignItems: 'center', gap: '4px' }}
                  >
                    <LogOut size={12} />
                    Disconnect
                  </button>
                </div>
              </div>
            </div>
          ) : (
            <div style={{ display: 'flex', gap: '8px', flexWrap: 'wrap' }}>
              <button
                type="button"
                className="btn-primary btn-small"
                disabled={busyAction !== null}
                onClick={handleSignIn}
                style={{ display: 'inline-flex', alignItems: 'center', gap: '6px' }}
              >
                <ShieldCheck size={13} />
                {busyAction === 'login' ? 'Starting sign-in...' : meta.signInLabel}
              </button>
              {provider === 'openai' && (
                <button
                  type="button"
                  className="btn-secondary btn-small"
                  disabled={busyAction !== null}
                  onClick={handleImportCli}
                  style={{ display: 'inline-flex', alignItems: 'center', gap: '6px' }}
                >
                  <Download size={13} />
                  {busyAction === 'import' ? 'Importing...' : `Import ${meta.cliName} Session`}
                </button>
              )}
            </div>
          )}
          {pendingSession && (
            <div
              style={{
                display: 'flex',
                flexDirection: 'column',
                gap: '6px',
                marginTop: '4px',
                padding: '8px 10px',
                borderRadius: '6px',
                border: '1px solid rgba(16, 185, 129, 0.35)',
                background: 'rgba(16, 185, 129, 0.06)',
              }}
            >
              <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: '6px' }}>
                <span style={{ fontSize: '11.5px', fontWeight: 600 }}>
                  Waiting for OAuth sign-in (Remote / Manual Fallback)
                </span>
                <button
                  type="button"
                  className="btn-secondary btn-small"
                  onClick={() => {
                    setPendingSession(null)
                    setManualCallbackInput('')
                  }}
                  style={{ display: 'inline-flex', alignItems: 'center', gap: '3px', padding: '2px 6px' }}
                >
                  <X size={11} />
                  Cancel
                </button>
              </div>
              <div style={{ display: 'flex', gap: '6px', flexWrap: 'wrap' }}>
                <a
                  href={pendingSession.authorizeUrl}
                  target="_blank"
                  rel="noopener noreferrer"
                  className="btn-secondary btn-small"
                  style={{ display: 'inline-flex', alignItems: 'center', gap: '4px', textDecoration: 'none' }}
                >
                  <ExternalLink size={11} />
                  Open Sign-in Page
                </a>
                <button
                  type="button"
                  className="btn-secondary btn-small"
                  onClick={handleCopyAuthorizeUrl}
                  style={{ display: 'inline-flex', alignItems: 'center', gap: '4px' }}
                >
                  <Copy size={11} />
                  {copiedUrl ? 'Copied URL' : 'Copy URL'}
                </button>
              </div>
              <div style={{ display: 'flex', gap: '6px', alignItems: 'center' }}>
                <input
                  type="text"
                  value={manualCallbackInput}
                  onChange={(e) => setManualCallbackInput(e.target.value)}
                  placeholder="Paste redirected callback URL (http://localhost:...) or code"
                  style={{ flex: 1, fontSize: '12px' }}
                />
                <button
                  type="button"
                  className="btn-primary btn-small"
                  disabled={busyAction !== null || !manualCallbackInput.trim()}
                  onClick={handleCompleteManual}
                >
                  {busyAction === 'manual' ? 'Completing...' : 'Complete'}
                </button>
              </div>
            </div>
          )}
          {provider === 'gemini' && onChangeOAuthClientId && onChangeOAuthClientSecret && (
            <div
              style={{
                display: 'flex',
                flexDirection: 'column',
                gap: '6px',
                marginTop: '4px',
                paddingTop: '8px',
                borderTop: '1px solid rgba(148, 163, 184, 0.16)',
              }}
            >
              <div style={{ fontSize: '11.5px', opacity: 0.72 }}>
                Google Cloud OAuth Credentials (save settings before signing in)
              </div>
              <div className="setting-row" style={{ margin: 0 }}>
                <label style={{ fontSize: '12px' }}>OAuth Client ID</label>
                <input
                  type="text"
                  name="mint-gemini-oauth-client-id"
                  value={oauthClientId || ''}
                  onChange={(e) => onChangeOAuthClientId(e.target.value)}
                  placeholder="xxxx.apps.googleusercontent.com"
                  autoComplete="off"
                  spellCheck={false}
                  data-lpignore="true"
                  data-1p-ignore="true"
                  data-bwignore="true"
                />
              </div>
              <div className="setting-row" style={{ margin: 0 }}>
                <label style={{ fontSize: '12px' }}>OAuth Client Secret</label>
                <input
                  type="password"
                  name="mint-gemini-oauth-client-secret"
                  value={oauthClientSecret || ''}
                  onChange={(e) => onChangeOAuthClientSecret(e.target.value)}
                  placeholder="GOCSPX-... (optional for PKCE)"
                  autoComplete="new-password"
                  spellCheck={false}
                  data-lpignore="true"
                  data-1p-ignore="true"
                  data-bwignore="true"
                />
              </div>
            </div>
          )}
        </div>
      )}

      {authMethod === 'cli' && (
        <div
          style={{
            display: 'flex',
            flexDirection: 'column',
            gap: '6px',
            padding: '10px 12px',
            borderRadius: '8px',
            border: '1px solid rgba(148, 163, 184, 0.2)',
            background: 'rgba(148, 163, 184, 0.05)',
            fontSize: '12px',
          }}
        >
          <div style={{ opacity: 0.85 }}>{meta.cliHint}</div>
          <div style={{ display: 'flex', alignItems: 'center', gap: '6px', color: status?.cli.installed ? '#10b981' : '#f59e0b' }}>
            {status?.cli.installed ? <CheckCircle2 size={14} /> : <AlertCircle size={14} />}
            <span>
              {status?.cli.installed
                ? `Detected \`${status.cli.binary}\`${status.cli.version ? ` (${status.cli.version})` : ''}`
                : `Binary \`${status?.cli.binary || meta.cliBinaryFallback}\` not found on PATH`}
            </span>
          </div>
        </div>
      )}

      <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: '8px', flexWrap: 'wrap' }}>
        <button
          type="button"
          className="btn-secondary btn-small"
          disabled={busyAction !== null}
          onClick={handleTest}
          style={{ display: 'inline-flex', alignItems: 'center', gap: '5px' }}
        >
          <RefreshCw size={12} />
          {busyAction === 'test' ? 'Testing...' : 'Test Connection'}
        </button>
        {feedback && (
          <span
            style={{
              fontSize: '12px',
              color: feedback.ok ? '#10b981' : '#ef4444',
              flex: 1,
              textAlign: 'right',
            }}
          >
            {feedback.text}
          </span>
        )}
      </div>
    </div>
  )
}
