// Share one thing (C1.27, AWD-340). A page is shared with someone in this
// workspace who isn't in its space, or by a link; a sheet, a whiteboard and
// an artifact by a link. Either way they read that one thing and nothing
// else; a public link opens it without signing in.
import { useEffect, useState } from 'react'
import { useQuery, useQueryClient } from '@tanstack/react-query'

import { sharedUrl } from '../app/href'
import { useWorkspaceId } from '../app/workspace'
import { callOp, newRequestId } from '../api/ops'
import { projectLocationHref } from '../projects/locations'
import { Banner, Button, Checkbox, Dialog, SelectField, TextField, describeError, formatDateTime, showToast } from '../ui'
import type { ShareLevel } from '../memory/api'
import { shareKeys, type SharedKind } from './keys'
import './share.css'

/** What a link shows of each kind, said where the link is made. */
const SHOWS: Record<SharedKind, { noun: string; note: string }> = {
  page: { noun: 'page', note: 'They get this page and nothing else in its space.' },
  sheet: { noun: 'sheet', note: 'A link shows this sheet’s values as they are now, without its formulas, comments or history, and nothing else in its space.' },
  whiteboard: { noun: 'whiteboard', note: 'A link shows a picture of this whiteboard as it is now, and nothing else in its space.' },
  artifact: { noun: 'artifact', note: 'A link shows this artifact’s current design on its own: without the data it reads here, and without votes or responses.' },
}

const LEVELS: { value: ShareLevel; label: string }[] = [
  { value: 'see', label: 'Can read' },
  { value: 'comment', label: 'Can comment' },
  { value: 'edit', label: 'Can edit' },
]

function LevelPicker({ compact = true, label, onChange, value }: { compact?: boolean; label: string; onChange: (level: ShareLevel) => void; value: ShareLevel }) {
  return (
    <SelectField aria-label={label} compact={compact} onChange={(event) => onChange(event.target.value as ShareLevel)} value={value}>
      {LEVELS.map((level) => (
        <option key={level.value} value={level.value}>
          {level.label}
        </option>
      ))}
    </SelectField>
  )
}

export function ShareDialog({
  onClose,
  thing,
}: {
  onClose: () => void
  /** What is shared. A page names its space, for the address sent to people it is shared with. */
  thing: { kind: SharedKind; id: string; title: string; projectId?: string }
}) {
  const queryClient = useQueryClient()
  const { kind, id } = thing
  const { noun, note } = SHOWS[kind]
  const withPeople = kind === 'page'
  const shares = useQuery({
    queryKey: shareKeys.of(kind, id),
    queryFn: ({ signal }) => callOp('thing_share_list', { kind, id }, { signal }),
  })
  const [query, setQuery] = useState('')
  const [search, setSearch] = useState('')
  useEffect(() => {
    const timer = window.setTimeout(() => setSearch(query.trim()), 200)
    return () => window.clearTimeout(timer)
  }, [query])
  // Only people of the page's workspace can be shared with, so only they are offered.
  const workspaceId = useWorkspaceId()
  const people = useQuery({
    queryKey: shareKeys.people(workspaceId, search),
    queryFn: ({ signal }) => callOp('people_search', { query: search, limit: 6 }, { signal, workspaceId: workspaceId ?? undefined }),
    enabled: withPeople && search.length > 0,
  })
  const [level, setLevel] = useState<ShareLevel>('comment')
  const [publicLink, setPublicLink] = useState(true)
  const [made, setMade] = useState<{ url: string; public: boolean } | null>(null)
  const [busy, setBusy] = useState<string | null>(null)
  const [error, setError] = useState<string | null>(null)

  const changed = (view: Awaited<ReturnType<typeof callOp<'thing_share_list'>>>) => {
    queryClient.setQueryData(shareKeys.of(kind, id), view)
  }
  const run = (key: string, action: () => Promise<void>, failed: string) => {
    setBusy(key)
    setError(null)
    void action()
      .catch((reason: unknown) => setError(`${failed} ${describeError(reason).message}`))
      .finally(() => setBusy(null))
  }
  // A level changed keeps the share's end date.
  const share = (accountId: string, name: string, as: ShareLevel, changing = false, expiresAt?: string | null) =>
    run(
      `share-${accountId}`,
      async () => {
        changed(
          await callOp('thing_share_add', { kind, id, account: accountId, level: as, ...(expiresAt ? { expiresAt } : {}) }, { requestId: newRequestId() }),
        )
        if (changing) return
        setQuery('')
        showToast({ tone: 'success', title: `Shared with ${name}` })
      },
      changing ? 'It wasn’t changed.' : 'It wasn’t shared.',
    )
  const unshare = (input: { account?: string; link?: string }) =>
    run(
      `remove-${input.account ?? input.link}`,
      async () => changed(await callOp('thing_share_remove', { kind, id, ...input }, { requestId: newRequestId() })),
      'It wasn’t stopped.',
    )
  const makeLink = () =>
    run(
      'link',
      async () => {
        const link = await callOp('thing_link_create', { kind, id, public: publicLink }, { requestId: newRequestId() })
        if (link.token) setMade({ url: sharedUrl(link.token), public: publicLink })
        await queryClient.invalidateQueries({ queryKey: shareKeys.of(kind, id) })
      },
      'The link wasn’t made.',
    )
  const copy = (url: string) => {
    if (!navigator.clipboard) return
    void navigator.clipboard.writeText(url).then(
      () => showToast({ tone: 'success', title: 'Link copied' }),
      () => showToast({ tone: 'danger', title: 'The link wasn’t copied', description: 'Select it and copy it yourself.' }),
    )
  }

  const address = thing.projectId ? `${window.location.origin}${projectLocationHref(thing.projectId, { kind: 'page', pageId: id })}` : null
  const shared = new Set(shares.data?.accounts.map((account) => account.account))
  const matches = (people.data?.people ?? []).filter((person) => !shared.has(person.id)).slice(0, 6)
  return (
    <Dialog
      description={note}
      footer={<Button onClick={onClose}>Done</Button>}
      onClose={onClose}
      open
      title={`Share “${thing.title}”`}
    >
      {error ? <Banner tone="danger">{error}</Banner> : null}
      {shares.isError ? <Banner tone="danger">{`The shares didn’t load. ${describeError(shares.error).message}`}</Banner> : null}
      {withPeople ? (
        <section aria-labelledby="share-people" className="aw-share">
          <h3 className="aw-share__heading" id="share-people">
            People
          </h3>
          <div className="aw-share__add">
            <TextField label="Add someone from this workspace" onChange={(event) => setQuery(event.target.value)} placeholder="Name or @handle" value={query} />
            <LevelPicker compact={false} label="What they can do" onChange={setLevel} value={level} />
          </div>
          {search && matches.length ? (
            <ul className="aw-share__list">
              {matches.map((person) => (
                <li className="aw-share__row" key={person.id}>
                  <span>
                    {person.name} <span className="aw-share__muted">@{person.handle}</span>
                  </span>
                  <Button busy={busy === `share-${person.id}`} onClick={() => share(person.id, person.name, level)} size="sm">
                    Share
                  </Button>
                </li>
              ))}
            </ul>
          ) : search && people.isSuccess ? (
            <p className="aw-share__muted">Nobody by that name.</p>
          ) : null}
          {shares.data?.accounts.length ? (
            <ul className="aw-share__list">
              {shares.data.accounts.map((account) => (
                <li className="aw-share__row" key={account.account}>
                  <span>
                    {account.displayName || 'Someone'}
                    {account.expiresAt ? <span className="aw-share__muted"> · until {formatDateTime(account.expiresAt)}</span> : null}
                  </span>
                  <span className="aw-share__actions">
                    <LevelPicker
                      label={`What ${account.displayName || 'they'} can do`}
                      onChange={(next) => share(account.account, account.displayName, next, true, account.expiresAt)}
                      value={account.level}
                    />
                    <Button busy={busy === `remove-${account.account}`} onClick={() => unshare({ account: account.account })} size="sm" variant="ghost">
                      Stop sharing
                    </Button>
                  </span>
                </li>
              ))}
            </ul>
          ) : shares.isSuccess ? (
            <p className="aw-share__muted">Not shared with anyone on its own.</p>
          ) : null}
          {shares.data?.accounts.length && address ? (
            <div>
              <Button icon="copy" onClick={() => copy(address)} size="sm" variant="ghost">
                Copy the page’s address to send them
              </Button>
            </div>
          ) : null}
        </section>
      ) : null}
      <section aria-labelledby="share-links" className="aw-share">
        <h3 className="aw-share__heading" id="share-links">
          Links
        </h3>
        {made ? (
          <div className="aw-share__made">
            <Banner
              action={
                <Button icon="copy" onClick={() => copy(made.url)} size="sm">
                  Copy
                </Button>
              }
              title={made.public ? `Anyone with this link can open the ${noun}.` : `Anyone signed in with this link can open the ${noun}.`}
              tone="info"
            >
              You won’t see it again. It works for 7 days, or until the {noun} moves to another space.
            </Banner>
            <code className="aw-share__url">{made.url}</code>
          </div>
        ) : null}
        <Checkbox
          checked={publicLink}
          description="Leave it off and only people signed in here can open it."
          label="Anyone with the link, without signing in"
          onChange={setPublicLink}
        />
        <div>
          <Button busy={busy === 'link'} icon="link" onClick={makeLink}>
            Make a link
          </Button>
        </div>
        {shares.data?.links.length ? (
          <ul className="aw-share__list">
            {shares.data.links.map((link) => (
              <li className="aw-share__row" key={link.id}>
                <span>
                  {link.public ? 'Anyone with the link' : 'Signed-in people with the link'}
                  {link.expiresAt ? <span className="aw-share__muted"> · until {formatDateTime(link.expiresAt)}</span> : null}
                </span>
                <Button busy={busy === `remove-${link.id}`} onClick={() => unshare({ link: link.id })} size="sm" variant="ghost">
                  Turn off
                </Button>
              </li>
            ))}
          </ul>
        ) : shares.isSuccess && !made ? (
          <p className="aw-share__muted">No links yet.</p>
        ) : null}
      </section>
    </Dialog>
  )
}
