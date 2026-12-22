// What a share link opens (C1.27, AWD-340): one page, sheet, whiteboard or
// artifact, read-only, with no app around it and no sign-in. A link that
// stopped working says so. Someone signed in to the thing's workspace can
// save a copy to their own space.
import { useQuery } from '@tanstack/react-query'
import { lazy, Suspense, useEffect, useState } from 'react'
import { useParams } from 'react-router-dom'

import { apiUrl } from '../api/client'
import { callOp, newRequestId } from '../api/ops'
import { thingHref } from '../app/thingHref'
import { BrandMark } from '../auth/AuthLayout'
import { Banner, Button, ButtonLink, describeError, formatFullDate, formatRelative } from '../ui'
import { Markdown } from '../ui/markdown'
import { shareKeys, type SharedKind } from './keys'
import { cellText, gridOf, type SharedTab } from './sharedSheet'
import './sharedView.css'

const SharedArtifactFrame = lazy(() => import('../artifacts/SharedArtifactFrame').then((module) => ({ default: module.SharedArtifactFrame })))

type Common = { id: string; title: string; updatedAt: string; workspaceId?: string; workspaceSlug?: string; via: 'shared' | 'public' }
type SharedThing = Common &
  (
    | { kind: 'page'; body: string; pictures: string[] }
    | { kind: 'sheet'; tabs: SharedTab[]; truncated: boolean }
    | { kind: 'whiteboard'; picture: string; width: number; height: number }
    | { kind: 'artifact'; summary?: string; design: number; frameUrl?: string; unavailable?: 'no_content_site' | 'busy' }
  )

const NOUN: Record<SharedKind, string> = { page: 'page', sheet: 'sheet', whiteboard: 'whiteboard', artifact: 'artifact' }

async function read(path: string, credentials: RequestCredentials, via: 'shared' | 'public'): Promise<SharedThing> {
  const response = await fetch(apiUrl(path), { credentials })
  if (!response.ok) throw new Error(String(response.status))
  return { ...((await response.json()) as SharedThing), via }
}

/** Where each way of opening a link is read from; a page's pictures are read under the same one. */
const OPENED_AT = { shared: '/api/v1/shared', public: '/api/v1/public/things' } as const

/** With a session the link opens as the reader, who may then save a copy; without one, a public link opens for anyone. */
async function open(token: string, dark: boolean): Promise<SharedThing> {
  const named = `${encodeURIComponent(token)}${dark ? '?dark=true' : ''}`
  try {
    return await read(`${OPENED_AT.shared}/${named}`, 'include', 'shared')
  } catch {
    return read(`${OPENED_AT.public}/${named}`, 'omit', 'public')
  }
}

export function SharedView() {
  const { token = '' } = useParams()
  // A whiteboard's picture is drawn for the page's theme as it was when the link opened.
  const [dark] = useState(() => getComputedStyle(document.documentElement).colorScheme.includes('dark'))
  const opened = useQuery({
    queryKey: shareKeys.opened(token, dark),
    queryFn: () => open(token, dark),
    retry: false,
    staleTime: Infinity,
    refetchOnWindowFocus: false,
  })
  const thing = opened.data
  const title = thing?.title
  useEffect(() => {
    if (title) document.title = title
  }, [title])

  return (
    <main className="aw-ppage" data-kind={thing?.kind}>
      <article className="aw-ppage__card">
        {opened.isPending ? (
          <p aria-busy="true" className="aw-ppage__quiet">
            Opening the link…
          </p>
        ) : !thing ? (
          <>
            <h1 className="aw-ppage__title">This link doesn’t work</h1>
            <p className="aw-ppage__quiet">
              It may have expired or been turned off, what it opened may have moved, or it opens only for people signed in here. Ask whoever sent it for a
              new one, or <a href={`/sign-in?returnTo=${encodeURIComponent(`/p/${token}`)}`}>sign in</a>.
            </p>
          </>
        ) : (
          <>
            <header className="aw-ppage__head">
              <div>
                <h1 className="aw-ppage__title">{thing.title}</h1>
                <p className="aw-ppage__quiet">
                  Updated{' '}
                  <time dateTime={thing.updatedAt} title={formatFullDate(thing.updatedAt)}>
                    {formatRelative(thing.updatedAt)}
                  </time>
                  {thing.kind === 'artifact' && thing.summary ? ` · ${thing.summary}` : ''}
                </p>
              </div>
              {thing.workspaceId && thing.workspaceSlug ? <SaveCopy thing={thing} token={token} workspace={{ id: thing.workspaceId, slug: thing.workspaceSlug }} /> : null}
            </header>
            <Shown thing={thing} token={token} />
          </>
        )}
      </article>
      <p className="aw-ppage__brand">
        <BrandMark size={18} />
        <span>Shared from Agent Workspace</span>
      </p>
    </main>
  )
}

/** The id of the file an embed names, when it names one of the page's own. */
const fileOf = (href: string) => /^\/files\/([0-9a-f-]{36})$/i.exec(href)?.[1].toLowerCase()

function Shown({ thing, token }: { thing: SharedThing; token: string }) {
  switch (thing.kind) {
    case 'page':
      return (
        <Markdown
          className="aw-doc"
          empty="Nothing here yet."
          // A picture the page shows is read through the link. Another file of the page is only named:
          // the link doesn't serve it, so a link to it would open nothing. Anything else stays a link.
          renderEmbed={(embed) => {
            const file = fileOf(embed.href)
            if (!file) return undefined
            if (!thing.pictures.includes(file)) {
              return (
                <p className="aw-ppage__file">
                  {embed.label || 'A file'} <span className="aw-ppage__quiet">· a file kept with the original</span>
                </p>
              )
            }
            return (
              <figure className="aw-ppage__picture">
                <img alt={embed.label} loading="lazy" src={apiUrl(`${OPENED_AT[thing.via]}/${encodeURIComponent(token)}/files/${file}`)} />
              </figure>
            )
          }}
          source={withoutTitle(thing.body, thing.title)}
        />
      )
    case 'sheet':
      return <SharedSheetView tabs={thing.tabs} title={thing.title} truncated={thing.truncated} />
    case 'whiteboard':
      // Shown as a picture, so nothing in the drawing runs or loads anything.
      return (
        <img
          alt={`The whiteboard “${thing.title}”`}
          className="aw-ppage__board"
          height={thing.height}
          src={`data:image/svg+xml;charset=utf-8,${encodeURIComponent(thing.picture)}`}
          width={thing.width}
        />
      )
    case 'artifact':
      return thing.frameUrl ? (
        <>
          <Suspense fallback={<p className="aw-ppage__quiet">Opening the design…</p>}>
            <SharedArtifactFrame design={thing.design} title={thing.title} url={thing.frameUrl} />
          </Suspense>
          <p className="aw-ppage__quiet">Shown on its own: a shared view doesn’t read the workspace’s data or collect votes and responses.</p>
        </>
      ) : (
        <Banner tone="info">
          {thing.unavailable === 'busy' ? 'This link is open in too many places right now. Try again in a little while.' : 'This server can’t show artifacts yet.'}
        </Banner>
      )
  }
}

/** The most rows and columns of a shared sheet drawn at once. */
const MOST_ROWS = 500
const MOST_COLUMNS = 50

function SharedSheetView({ tabs, title, truncated }: { tabs: SharedTab[]; title: string; truncated: boolean }) {
  const [at, setAt] = useState(0)
  const tab = tabs[Math.min(at, tabs.length - 1)]
  if (!tab) return <p className="aw-ppage__quiet">This sheet is empty.</p>
  const grid = gridOf(tab, MOST_ROWS, MOST_COLUMNS)
  return (
    <div className="aw-psheet">
      {tabs.length > 1 ? (
        <div aria-label="Tabs" className="aw-psheet__tabs" role="tablist">
          {tabs.map((entry, index) => (
            <button aria-selected={index === at} className="aw-psheet__tab" key={`${index}-${entry.name}`} onClick={() => setAt(index)} role="tab" type="button">
              {entry.name}
            </button>
          ))}
        </div>
      ) : null}
      {grid.rows.length === 0 ? (
        <p className="aw-ppage__quiet">This tab is empty.</p>
      ) : (
        <div className="aw-psheet__scroll" role="region" aria-label={`${title}, ${tab.name}`} tabIndex={0}>
          <table className="aw-psheet__table">
            <thead>
              <tr>
                <th aria-hidden="true" />
                {grid.columns.map((name) => (
                  <th key={name} scope="col">
                    {name}
                  </th>
                ))}
              </tr>
            </thead>
            <tbody>
              {grid.rows.map((row) => (
                <tr key={row.number}>
                  <th scope="row">{row.number}</th>
                  {row.cells.map((cell, index) => (
                    <td data-numeric={cell?.numeric || undefined} key={index}>
                      {cell ? cellText(cell) : ''}
                    </td>
                  ))}
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
      {truncated || grid.cut ? <p className="aw-ppage__quiet">This is the start of a bigger sheet. A shared view shows its first rows and columns.</p> : null}
    </div>
  )
}

/** "Save to my space": a copy of what the link shows, where only the reader can open it. */
function SaveCopy({ thing, token, workspace }: { thing: SharedThing; token: string; workspace: { id: string; slug: string } }) {
  const [requestId] = useState(() => newRequestId())
  const [busy, setBusy] = useState(false)
  const [failed, setFailed] = useState<string | null>(null)
  const [saved, setSaved] = useState<{ kind: string; id: string } | null>(null)
  const save = () => {
    setBusy(true)
    setFailed(null)
    void callOp('shared_thing_duplicate', { token, toSpaceId: 'me' }, { requestId, workspaceId: workspace.id })
      .then(
        (copy) => setSaved({ kind: copy.kind, id: copy.id }),
        (error: unknown) => setFailed(`It wasn’t saved. ${describeError(error).message}`),
      )
      .finally(() => setBusy(false))
  }
  return (
    <div className="aw-ppage__save">
      {saved ? (
        <ButtonLink icon="arrow-right" to={thingHref(saved.kind, saved.id, workspace.slug)} variant="primary">
          Open your copy
        </ButtonLink>
      ) : (
        <Button busy={busy} icon="copy" onClick={save} title={`A copy of this ${NOUN[thing.kind]} that only you can open`}>
          Save to my space
        </Button>
      )}
      {saved ? (
        <p className="aw-ppage__quiet" role="status">
          Saved to My space. {leftBehind(thing)}Only you can open the copy.
        </p>
      ) : null}
      {failed ? (
        <p className="aw-ppage__quiet aw-ppage__failed" role="alert">
          {failed}
        </p>
      ) : null}
    </div>
  )
}

/** What a copy made here doesn't hold, said once it is saved: a copy is what the link shows and no more. */
function leftBehind(thing: SharedThing) {
  if (thing.kind === 'sheet' && thing.truncated) return 'It holds the start of the sheet, as shown here. '
  if (thing.kind === 'page') {
    const named = [...thing.body.matchAll(/\/files\/([0-9a-f-]{36})/gi)].map((match) => match[1].toLowerCase())
    if (named.some((id) => !thing.pictures.includes(id))) return 'It holds the page’s words and pictures. Its other files stay with the original. '
  }
  return ''
}

/** A body that opens with the page's own title as a heading doesn't say it twice. */
function withoutTitle(body: string, title: string) {
  const match = /^\s*#\s+(.+?)\s*#*\s*(?:\n|$)/.exec(body)
  return match && match[1].trim() === title.trim() ? body.slice(match[0].length).replace(/^\s*\n/, '') : body
}

export default SharedView
