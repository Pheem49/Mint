import React, { useEffect, useId, useRef, useState } from 'react'
import { catalogPlatform, type WikiOverview, type WikiPage } from '../../platform'
import '../../css/settings/memory.css'

interface MemoryTabProps {
  userName: string
  setUserName: (val: string) => void
  userPreferences: string
  setUserPreferences: (val: string) => void
  wikiPath?: string
  setWikiPath?: (val: string) => void
}

type WikiSubTab = 'pages' | 'inbox' | 'log'

export default function MemoryTab({
  userName,
  setUserName,
  userPreferences,
  setUserPreferences,
  wikiPath = '',
  setWikiPath,
}: MemoryTabProps) {
  const id = useId()
  const [editing, setEditing] = useState(false)
  const modeButton = useRef<HTMLButtonElement>(null)
  const hasPreferences = Boolean(userPreferences.trim())

  const [overview, setOverview] = useState<WikiOverview | null>(null)
  const [wikiTab, setWikiTab] = useState<WikiSubTab>('pages')
  const [searchQuery, setSearchQuery] = useState('')
  const [selectedPage, setSelectedPage] = useState<WikiPage | null>(null)
  const [pageDraft, setPageDraft] = useState('')
  const [editingPage, setEditingPage] = useState(false)
  const [newPagePath, setNewPagePath] = useState('')
  const [creatingPage, setCreatingPage] = useState(false)
  const [busyAction, setBusyAction] = useState<string | null>(null)
  const [statusMessage, setStatusMessage] = useState<string | null>(null)
  const [lintReport, setLintReport] = useState<string | null>(null)

  const loadOverview = async () => {
    try {
      const data = await catalogPlatform.wikiOverview()
      setOverview(data)
    } catch {
      // Non-fatal in static/test environments without backend
    }
  }

  useEffect(() => {
    void loadOverview()
  }, [])

  const openPage = async (path: string) => {
    try {
      setBusyAction('read')
      const page = await catalogPlatform.wikiReadPage(path)
      setSelectedPage(page)
      setPageDraft(page.rawContent)
      setEditingPage(false)
      setCreatingPage(false)
      setStatusMessage(null)
    } catch (e: any) {
      setStatusMessage(e?.message || 'Failed to read wiki page.')
    } finally {
      setBusyAction(null)
    }
  }

  const savePage = async () => {
    const targetPath = creatingPage ? newPagePath.trim() : selectedPage?.path
    if (!targetPath) return
    try {
      setBusyAction('save')
      const saved = await catalogPlatform.wikiWritePage({
        path: targetPath,
        rawContent: pageDraft,
      })
      setSelectedPage(saved)
      setPageDraft(saved.rawContent)
      setEditingPage(false)
      setCreatingPage(false)
      setNewPagePath('')
      setStatusMessage(`Saved ${saved.path}`)
      await loadOverview()
    } catch (e: any) {
      setStatusMessage(e?.message || 'Failed to save wiki page.')
    } finally {
      setBusyAction(null)
    }
  }

  const deletePage = async (path: string) => {
    try {
      setBusyAction('delete')
      await catalogPlatform.wikiDeletePage(path)
      if (selectedPage?.path === path) {
        setSelectedPage(null)
        setEditingPage(false)
      }
      setStatusMessage(`Deleted ${path}`)
      await loadOverview()
    } catch (e: any) {
      setStatusMessage(e?.message || 'Failed to delete wiki page.')
    } finally {
      setBusyAction(null)
    }
  }

  const handleIngest = async () => {
    try {
      setBusyAction('ingest')
      const report = await catalogPlatform.wikiIngest()
      setStatusMessage(report || 'Compiled inbox into wiki.')
      await loadOverview()
    } catch (e: any) {
      setStatusMessage(e?.message || 'Wiki ingest failed.')
    } finally {
      setBusyAction(null)
    }
  }

  const handleLint = async () => {
    try {
      setBusyAction('lint')
      const report = await catalogPlatform.wikiLint()
      setLintReport(report)
      setWikiTab('log')
      await loadOverview()
    } catch (e: any) {
      setStatusMessage(e?.message || 'Wiki lint failed.')
    } finally {
      setBusyAction(null)
    }
  }

  const handlePromote = async (inboxId: string) => {
    try {
      setBusyAction(`promote:${inboxId}`)
      const report = await catalogPlatform.wikiPromoteInbox(inboxId)
      setStatusMessage(report || `Promoted ${inboxId}`)
      await loadOverview()
    } catch (e: any) {
      setStatusMessage(e?.message || 'Failed to promote inbox item.')
    } finally {
      setBusyAction(null)
    }
  }

  const handleOpenFolder = async () => {
    try {
      const folder = await catalogPlatform.wikiOpenFolder()
      if (folder) setStatusMessage(`Wiki folder: ${folder}`)
    } catch (e: any) {
      setStatusMessage(e?.message || 'Unable to open wiki folder.')
    }
  }

  const filteredPages = (overview?.pages || []).filter((p) => {
    const q = searchQuery.trim().toLowerCase()
    if (!q) return true
    return (
      p.title.toLowerCase().includes(q) ||
      p.path.toLowerCase().includes(q) ||
      p.summary.toLowerCase().includes(q) ||
      p.tags.some((t) => t.toLowerCase().includes(q))
    )
  })

  return (
    <div className="tab-pane active memory-tab">
      <header className="memory-intro">
        <p className="section-kicker">Across all sessions and projects</p>
        <h2>What Mint remembers about you</h2>
        <p>Your profile and Obsidian-ready LLM Wiki follow you across CLI, Web, and Desktop.</p>
      </header>

      <section className="memory-name-section" aria-labelledby={`${id}-name-label`}>
        <label id={`${id}-name-label`} htmlFor={`${id}-name`}>What should Mint call you?</label>
        <input
          id={`${id}-name`}
          type="text"
          autoComplete="nickname"
          value={userName}
          onChange={(e) => setUserName(e.target.value)}
          placeholder="Your name or nickname"
          aria-describedby={`${id}-name-hint`}
        />
        <p id={`${id}-name-hint`} className="memory-helper">Stored in <code>profile.md</code> and used when talking with you.</p>
      </section>

      <section className="memory-instructions-section" aria-labelledby={`${id}-instructions-heading`}>
        <div className="memory-section-heading">
          <div>
            <h3 id={`${id}-instructions-heading`}>How Mint should respond</h3>
            <p className="memory-helper">Your preferred language, tone, and everyday instructions.</p>
          </div>
          <button
            ref={modeButton}
            type="button"
            className="btn-secondary memory-mode-button"
            aria-controls={`${id}-instructions`}
            onClick={() => {
              setEditing(!editing)
              if (editing) modeButton.current?.focus()
            }}
          >
            {editing ? 'Reading view' : hasPreferences ? 'Edit instructions' : 'Add instructions'}
          </button>
        </div>

        <div id={`${id}-instructions`} className="memory-instructions-content">
          {editing ? (
            <>
              <label className="memory-editor-label" htmlFor={`${id}-editor`}>Response preferences & instructions</label>
              <textarea
                id={`${id}-editor`}
                className="memory-editor"
                autoFocus
                rows={10}
                value={userPreferences}
                onChange={(e) => setUserPreferences(e.target.value)}
                placeholder={'Talk in Thai.\nKeep explanations concise.\nExplain coding concepts step by step.'}
                aria-describedby={`${id}-edit-hint`}
              />
              <p id={`${id}-edit-hint`} className="memory-helper">Write one instruction per line for easier reading. Select Save Settings to save your changes.</p>
            </>
          ) : hasPreferences ? (
            <div className="memory-reading-frame" tabIndex={0} role="region" aria-label="Response preferences and instructions">{userPreferences}</div>
          ) : (
            <div className="memory-empty">
              <p>No response preferences added yet.</p>
              <p className="memory-helper">Add the language, tone, or habits you want Mint to remember.</p>
            </div>
          )}
        </div>
      </section>

      <section className="memory-wiki-section" aria-labelledby={`${id}-wiki-heading`}>
        <div className="memory-section-heading">
          <div>
            <h3 id={`${id}-wiki-heading`}>LLM Wiki Knowledge Base</h3>
            <p className="memory-helper">
              Markdown pages with <code>[[wikilinks]]</code>, <code>index.md</code>, and <code>log.md</code> — open directly in Obsidian.
            </p>
          </div>
          <div className="wiki-actions-row">
            <button
              type="button"
              className="btn-secondary"
              disabled={busyAction !== null}
              onClick={handleOpenFolder}
            >
              Open Folder
            </button>
            <button
              type="button"
              className="btn-secondary"
              disabled={busyAction !== null}
              onClick={handleIngest}
            >
              {busyAction === 'ingest' ? 'Compiling…' : 'Compile Inbox'}
            </button>
            <button
              type="button"
              className="btn-secondary"
              disabled={busyAction !== null}
              onClick={handleLint}
            >
              {busyAction === 'lint' ? 'Linting…' : 'Run Lint'}
            </button>
          </div>
        </div>

        {setWikiPath && (
          <div className="wiki-path-row">
            <label htmlFor={`${id}-wiki-path`}>Wiki Folder Path (optional Obsidian vault)</label>
            <input
              id={`${id}-wiki-path`}
              type="text"
              value={wikiPath}
              onChange={(e) => setWikiPath(e.target.value)}
              placeholder={overview?.wikiPath || '~/.config/mint/wiki'}
            />
            <p className="memory-helper">Leave blank to use the default Mint wiki folder. Click Save Settings to apply a custom path.</p>
          </div>
        )}

        <div className="wiki-subtabs" role="tablist" aria-label="LLM Wiki views">
          <button
            type="button"
            role="tab"
            aria-selected={wikiTab === 'pages'}
            className={`wiki-subtab ${wikiTab === 'pages' ? 'active' : ''}`}
            onClick={() => setWikiTab('pages')}
          >
            Pages ({overview?.pages.length ?? 0})
          </button>
          <button
            type="button"
            role="tab"
            aria-selected={wikiTab === 'inbox'}
            className={`wiki-subtab ${wikiTab === 'inbox' ? 'active' : ''}`}
            onClick={() => setWikiTab('inbox')}
          >
            Inbox ({overview?.inbox.length ?? 0})
          </button>
          <button
            type="button"
            role="tab"
            aria-selected={wikiTab === 'log'}
            className={`wiki-subtab ${wikiTab === 'log' ? 'active' : ''}`}
            onClick={() => setWikiTab('log')}
          >
            Log & Health
          </button>
        </div>

        {statusMessage && (
          <div className="wiki-status-banner" role="status">{statusMessage}</div>
        )}

        {wikiTab === 'pages' && (
          <div className="wiki-pages-panel">
            <div className="wiki-toolbar">
              <input
                type="search"
                value={searchQuery}
                onChange={(e) => setSearchQuery(e.target.value)}
                placeholder="Filter wiki pages by title, path, or tag…"
              />
              <button
                type="button"
                className="btn-secondary"
                onClick={() => {
                  setCreatingPage(true)
                  setSelectedPage(null)
                  setNewPagePath('pages/new-note.md')
                  setPageDraft('---\ntitle: "New Note"\ntags: ["note"]\n---\n\n# New Note\n\n')
                  setEditingPage(true)
                }}
              >
                New Page
              </button>
            </div>

            {filteredPages.length === 0 ? (
              <div className="memory-empty">
                <p>No wiki pages yet.</p>
                <p className="memory-helper">Use <code>/remember &lt;note&gt;</code>, click New Page, or let Mint auto-capture notes from your sessions.</p>
              </div>
            ) : (
              <div className="wiki-page-list">
                {filteredPages.map((page) => (
                  <div
                    key={page.path}
                    className={`wiki-page-row ${selectedPage?.path === page.path ? 'selected' : ''}`}
                  >
                    <button
                      type="button"
                      className="wiki-page-open"
                      onClick={() => openPage(page.path)}
                    >
                      <span className="wiki-page-title">{page.title}</span>
                      <span className="wiki-page-meta">
                        <code>{page.path}</code>
                        {page.summary ? ` — ${page.summary}` : ''}
                      </span>
                    </button>
                    {!page.isRepoLocal && (
                      <button
                        type="button"
                        className="btn-secondary wiki-delete-btn"
                        disabled={busyAction !== null}
                        onClick={() => deletePage(page.path)}
                      >
                        Delete
                      </button>
                    )}
                  </div>
                ))}
              </div>
            )}

            {(selectedPage || creatingPage) && (
              <div className="wiki-page-viewer">
                <div className="wiki-viewer-header">
                  {creatingPage ? (
                    <input
                      type="text"
                      value={newPagePath}
                      onChange={(e) => setNewPagePath(e.target.value)}
                      placeholder="pages/topic.md"
                    />
                  ) : (
                    <strong>{selectedPage?.path}</strong>
                  )}
                  <div className="wiki-actions-row">
                    {!creatingPage && !selectedPage?.isRepoLocal && (
                      <button
                        type="button"
                        className="btn-secondary"
                        onClick={() => setEditingPage(!editingPage)}
                      >
                        {editingPage ? 'Preview' : 'Edit Markdown'}
                      </button>
                    )}
                    {(editingPage || creatingPage) && (
                      <button
                        type="button"
                        className="btn-primary"
                        disabled={busyAction !== null}
                        onClick={savePage}
                      >
                        {busyAction === 'save' ? 'Saving…' : 'Save Page'}
                      </button>
                    )}
                  </div>
                </div>
                {editingPage || creatingPage ? (
                  <textarea
                    className="memory-editor wiki-markdown-editor"
                    rows={12}
                    value={pageDraft}
                    onChange={(e) => setPageDraft(e.target.value)}
                  />
                ) : (
                  <pre className="memory-reading-frame wiki-page-preview">{selectedPage?.rawContent}</pre>
                )}
              </div>
            )}
          </div>
        )}

        {wikiTab === 'inbox' && (
          <div className="wiki-inbox-panel">
            {(overview?.inbox.length ?? 0) === 0 ? (
              <div className="memory-empty">
                <p>Wiki inbox is empty.</p>
                <p className="memory-helper">Auto-captured notes and quarantined subagent findings appear here before being compiled into pages.</p>
              </div>
            ) : (
              <div className="wiki-page-list">
                {overview!.inbox.map((item) => (
                  <div key={item.id} className="wiki-inbox-row">
                    <div className="wiki-inbox-content">
                      <div className="wiki-page-meta">
                        <strong>{item.agentId ? `via ${item.agentId}` : 'main inbox'}</strong>
                        {' · '}
                        <code>{item.id}</code>
                      </div>
                      <p className="wiki-inbox-text">{item.content}</p>
                    </div>
                    <button
                      type="button"
                      className="btn-secondary"
                      disabled={busyAction !== null}
                      onClick={() => handlePromote(item.id)}
                    >
                      Promote & Compile
                    </button>
                  </div>
                ))}
              </div>
            )}
          </div>
        )}

        {wikiTab === 'log' && (
          <div className="wiki-log-panel">
            {lintReport && (
              <pre className="memory-reading-frame wiki-lint-output">{lintReport}</pre>
            )}
            {(overview?.recentLog.length ?? 0) === 0 ? (
              <div className="memory-empty">
                <p>No wiki activity logged yet.</p>
              </div>
            ) : (
              <div className="memory-reading-frame">
                {overview!.recentLog.join('\n')}
              </div>
            )}
          </div>
        )}
      </section>

      <aside className="memory-scope-note" aria-label="About this memory">
        <strong>About this memory</strong>
        <p>Long-term memory is stored as plain Markdown files in your LLM Wiki folder (<code>profile.md</code>, <code>index.md</code>, <code>pages/</code>, <code>projects/</code>). Conversation history remains in SQLite for fast search and live sync.</p>
      </aside>
    </div>
  )
}
