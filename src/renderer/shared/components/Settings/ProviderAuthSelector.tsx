import React, { useState } from 'react'
import { KeyRound, ShieldCheck, Terminal, RefreshCw, LogOut, CheckCircle2, AlertCircle, Download } from 'lucide-react'
import { runtimePlatform, type ProviderAuthStatus, type ProviderConnectionTestResult } from '../../platform'

export type AuthMethodValue = 'api_key' | 'oauth' | 'cli'

interface ProviderAuthSelectorProps {
  provider: 'openai' | 'gemini'
  authMethod: AuthMethodValue
  status?: ProviderAuthStatus
  onChangeAuthMethod: (method: AuthMethodValue) => void
  onStatusUpdated: () => Promise<void> | void
  oauthClientId?: string
  oauthClientSecret?: string
  onChangeOAuthClientId?: (value: string) => void
  onChangeOAuthClientSecret?: (value: string) => void
  children?: React.ReactNode
}

const LABELS: Record<'openai' | 'gemini', {
  oauthTitle: string
  oauthSubtitle: string
  signInLabel: string
  cliName: string
  cliHint: string
}> = {
  openai: {
    oauthTitle: 'ChatGPT Subscription',
    oauthSubtitle: 'Use your paid ChatGPT subscription via Codex OAuth — no API key required',
    signInLabel: 'Sign in with ChatGPT',
    cliName: 'Codex CLI',
    cliHint: 'Uses locally installed `codex` CLI session (`codex login`)',
  },
  gemini: {
    oauthTitle: 'Google Account (OAuth)',
    oauthSubtitle: 'Use your Google / Gemini CLI OAuth session — no API key required',
    signInLabel: 'Sign in with Google',
    cliName: 'agy / Gemini CLI',
    cliHint: 'Uses locally installed `agy` (Antigravity CLI) or `gemini` CLI session',
  },
}

export const ProviderAuthSelector: React.FC<ProviderAuthSelectorProps> = ({
  provider,
  authMethod,
  status,
  onChangeAuthMethod,
  onStatusUpdated,
  oauthClientId,
  oauthClientSecret,
  onChangeOAuthClientId,
  onChangeOAuthClientSecret,
  children,
}) => {
  const [busyAction, setBusyAction] = useState<'login' | 'import' | 'disconnect' | 'test' | null>(null)
  const [feedback, setFeedback] = useState<{ ok: boolean; text: string } | null>(null)

  const meta = LABELS[provider]

  const handleSignIn = async () => {
    setBusyAction('login')
    setFeedback(null)
    try {
      const nextStatus = await runtimePlatform.startProviderOAuth(provider)
      onChangeAuthMethod('oauth')
      await onStatusUpdated()
      setFeedback({ ok: nextStatus.ready, text: nextStatus.summary || 'Signed in successfully.' })
    } catch (err) {
      setFeedback({ ok: false, text: err instanceof Error ? err.message : String(err) })
    } finally {
      setBusyAction(null)
    }
  }

  const handleImportCli = async () => {
    setBusyAction('import')
    setFeedback(null)
    try {
      const nextStatus = await runtimePlatform.importProviderCliAuth(provider)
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
      await runtimePlatform.disconnectProviderOAuth(provider)
      if (authMethod === 'oauth') {
        onChangeAuthMethod('api_key')
      }
      await onStatusUpdated()
      setFeedback({ ok: true, text: 'Disconnected stored OAuth session.' })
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

  const options: { id: AuthMethodValue; label: string; icon: React.ReactNode }[] = [
    { id: 'api_key', label: 'API Key', icon: <KeyRound size={13} /> },
    { id: 'oauth', label: meta.oauthTitle, icon: <ShieldCheck size={13} /> },
    { id: 'cli', label: meta.cliName, icon: <Terminal size={13} /> },
  ]

  return (
    <div style={{ display: 'flex', flexDirection: 'column', gap: '10px', marginTop: '4px' }}>
      <div className="setting-row" style={{ flexDirection: 'column', alignItems: 'stretch', gap: '6px' }}>
        <label style={{ fontSize: '12px', opacity: 0.85 }}>Authentication Method</label>
        <div
          role="radiogroup"
          aria-label={`${provider} authentication method`}
          style={{
            display: 'grid',
            gridTemplateColumns: 'repeat(3, minmax(0, 1fr))',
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
            <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: '8px', flexWrap: 'wrap' }}>
              <div style={{ display: 'flex', alignItems: 'center', gap: '6px', fontSize: '12px', color: '#10b981' }}>
                <CheckCircle2 size={14} />
                <span>
                  Connected{status.accountLabel ? ` (${status.accountLabel})` : ''}
                  {status.source ? ` · ${status.source}` : ''}
                </span>
              </div>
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
                {busyAction === 'login' ? 'Waiting for browser sign-in...' : meta.signInLabel}
              </button>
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
                  value={oauthClientId || ''}
                  onChange={(e) => onChangeOAuthClientId(e.target.value)}
                  placeholder="xxxx.apps.googleusercontent.com"
                />
              </div>
              <div className="setting-row" style={{ margin: 0 }}>
                <label style={{ fontSize: '12px' }}>OAuth Client Secret</label>
                <input
                  type="password"
                  value={oauthClientSecret || ''}
                  onChange={(e) => onChangeOAuthClientSecret(e.target.value)}
                  placeholder="GOCSPX-... (optional for PKCE)"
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
                : `Binary \`${status?.cli.binary || (provider === 'openai' ? 'codex' : 'gemini')}\` not found on PATH`}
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
