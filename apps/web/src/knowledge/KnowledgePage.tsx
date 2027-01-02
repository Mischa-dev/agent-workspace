import { useEffect, useState, type FormEvent } from 'react'
import { useQuery, useQueryClient } from '@tanstack/react-query'
import { useSearchParams } from 'react-router-dom'

import { callOp, newRequestId } from '../api/ops'
import { toastError } from '../app/mutations'
import { useWorkspaceId } from '../app/workspace'
import { useShellPage } from '../shell/shellStore'
import {
  Banner,
  Button,
  ConfirmDialog,
  EmptyState,
  ErrorState,
  ListSkeleton,
  PageHeader,
  SelectField,
  TextArea,
  TextField,
  countLabel,
  formatDateTime,
  showToast,
} from '../ui'
import { knowledgeKeys } from './keys'
import './knowledge.css'

type ListView = Awaited<ReturnType<typeof callOp<'knowledge_list'>>>
type Note = ListView['notes'][number]
type Access = 'read' | 'write'

/** Waits a moment after typing stops. */
function useSettled(value: string, delay = 250) {
  const [settled, setSettled] = useState(value)
  useEffect(() => {
    const timer = window.setTimeout(() => setSettled(value.trim()), delay)
    return () => window.clearTimeout(timer)
  }, [value, delay])
  return settled
}

/**
 * Private notes: what you and the agents you let in know about you, and
 * the notes of agents you own. No role opens them by itself. Here you see
 * every one, correct it, forget it, and choose who reads.
 */
export function KnowledgePage() {
  useShellPage({ mainClassName: 'aw-main--page' })
  const queryClient = useQueryClient()
  const workspaceId = useWorkspaceId()
  const [params, setParams] = useSearchParams()
  const about = params.get('about')
  const [typed, setTyped] = useState('')
  const query = useSettled(typed)
  const list = useQuery({
    queryKey: knowledgeKeys.list(workspaceId, about, query),
    queryFn: ({ signal }) =>
      callOp('knowledge_list', { about: about ?? undefined, query: query || undefined }, { signal, workspaceId: workspaceId ?? undefined }),
  })
  const [adding, setAdding] = useState(false)
  const [editing, setEditing] = useState<string | null>(null)
  const [forgetting, setForgetting] = useState<Note | 'everything' | null>(null)
  const [busy, setBusy] = useState<string | null>(null)

  const refresh = () => void queryClient.invalidateQueries({ queryKey: knowledgeKeys.root })
  const options = { workspaceId: workspaceId ?? undefined }
  const run = async (key: string, work: () => Promise<unknown>, done: string, failed: string) => {
    setBusy(key)
    try {
      await work()
      refresh()
      showToast({ tone: 'success', title: done })
      return true
    } catch (reason) {
      toastError(failed, reason)
      return false
    } finally {
      setBusy(null)
    }
  }

  // Shut out while the page is open: what was on it goes, it isn't kept beside the error.
  const view = list.isError ? undefined : list.data
  const yours = !about
  const whose = (id: string) => {
    const search = new URLSearchParams(params)
    if (id === 'mine') search.delete('about')
    else search.set('about', id)
    setParams(search, { replace: true })
    setEditing(null)
    setAdding(false)
  }
  const title = !about ? 'Private notes' : view ? `${view.about.name}’s notes` : 'Notes'

  return (
    <div className="aw-page aw-knowledge">
      <PageHeader
        actions={
          view?.canWrite ? (
            <Button icon="plus" onClick={() => setAdding(true)}>
              Add a note
            </Button>
          ) : null
        }
        title={title}
      />
      <p className="aw-knowledge__intro">
        {!about
          ? 'What you, and whoever you let in, keep about you. No role in the workspace opens these notes by itself.'
          : view?.about.kind === 'person'
            ? `${view.about.name} let you read these. Keep what they say here out of shared places.`
            : view
              ? 'An agent’s own notes. You and whoever it lets in read them.'
              : 'Only the people and agents who were let in can open these notes.'}
      </p>

      <div className="aw-knowledge__bar">
        {view && view.alsoOpen.length ? (
          <SelectField compact label="Whose notes" onChange={(event) => whose(event.target.value)} value={about ?? 'mine'}>
            <option value="mine">Yours</option>
            {view.alsoOpen.map((account) => (
              <option key={account.id} value={account.id}>
                {account.name}
                {account.kind === 'person' ? '' : ` (${account.kind})`}
              </option>
            ))}
          </SelectField>
        ) : null}
        <TextField compact label="Find" onChange={(event) => setTyped(event.target.value)} placeholder="A word in a note" type="search" value={typed} />
      </div>

      {list.isPending ? <ListSkeleton label="Loading notes" rows={4} /> : null}
      {list.isError ? <ErrorState error={list.error} onRetry={() => void list.refetch()} title="These notes didn’t load" /> : null}

      {view ? (
        <>
          <section aria-labelledby="knowledge-notes" className="aw-knowledge__section">
            <h2 className="aw-knowledge__heading" id="knowledge-notes">
              {view.notes.length ? countLabel(view.notes.length, 'note') : 'Notes'}
            </h2>
            {adding ? (
              <NoteForm
                busy={busy === 'add'}
                onCancel={() => setAdding(false)}
                onSave={async (note) => {
                  const saved = await run(
                    'add',
                    () => callOp('knowledge_save', { about: about ?? undefined, ...note }, { ...options, requestId: newRequestId() }),
                    'Note added',
                    'The note wasn’t added',
                  )
                  if (saved) setAdding(false)
                }}
              />
            ) : null}
            {view.notes.length ? (
              <ul className="aw-knowledge__notes">
                {view.notes.map((note) =>
                  editing === note.id ? (
                    <li key={note.id}>
                      <NoteForm
                        busy={busy === note.id}
                        initial={note}
                        onCancel={() => setEditing(null)}
                        onSave={async (changed) => {
                          const saved = await run(
                            note.id,
                            () =>
                              callOp(
                                'knowledge_save',
                                { about: about ?? undefined, noteId: note.id, ...changed },
                                { ...options, requestId: newRequestId(), expectedVersion: note.version },
                              ),
                            'Note corrected',
                            'The note wasn’t corrected',
                          )
                          if (saved) setEditing(null)
                        }}
                      />
                    </li>
                  ) : (
                    <li className="aw-knowledge__note" key={note.id}>
                      <div className="aw-knowledge__note-head">
                        <h3 className="aw-knowledge__topic">{note.topic}</h3>
                        {view.canWrite ? (
                          <span className="aw-knowledge__actions">
                            <Button icon="pencil" onClick={() => setEditing(note.id)} size="sm" variant="ghost">
                              Correct
                            </Button>
                            <Button icon="trash" onClick={() => setForgetting(note)} size="sm" variant="ghost">
                              Forget
                            </Button>
                          </span>
                        ) : null}
                      </div>
                      <p className="aw-knowledge__body">{note.body}</p>
                      <p className="aw-knowledge__meta">
                        {note.updatedBy ? `${note.updatedBy.name} · ` : ''}
                        {formatDateTime(note.updatedAt)}
                        {note.source ? ` · from ${note.source}` : ''}
                      </p>
                    </li>
                  ),
                )}
              </ul>
            ) : adding ? null : (
              <EmptyState icon="lock" title={query ? 'No note has that' : 'No notes yet'}>
                {query
                  ? 'Try another word.'
                  : yours
                    ? 'Add what you’d like your agents to know, or let one in below so it can keep notes as it learns.'
                    : 'Nothing is kept here yet.'}
              </EmptyState>
            )}
            {view.canWrite && view.notes.length && !query ? (
              <div className="aw-knowledge__form-actions">
                <Button onClick={() => setForgetting('everything')} size="sm" variant="ghost">
                  Forget everything
                </Button>
              </div>
            ) : null}
          </section>

          {view.readers ? (
            <Readers
              about={about}
              busy={busy}
              name={about ? view.about.name : null}
              onSet={(reader, name, access) =>
                void run(
                  `reader-${reader}`,
                  () => callOp('knowledge_reader_set', { about: about ?? undefined, readerId: reader, access }, { ...options, requestId: newRequestId() }),
                  access === 'none' ? `${name} no longer reads these notes` : `${name} can ${access === 'write' ? 'read and write' : 'read'} these notes`,
                  'That wasn’t changed',
                )
              }
              owner={view.about.id}
              readers={view.readers}
            />
          ) : null}
        </>
      ) : null}

      <ConfirmDialog
        busy={busy === 'forget'}
        confirmLabel={forgetting === 'everything' ? 'Forget everything' : 'Forget'}
        onClose={() => setForgetting(null)}
        onConfirm={() =>
          void run(
            'forget',
            () =>
              callOp(
                'knowledge_forget',
                forgetting === 'everything'
                  ? { about: about ?? undefined, everything: true }
                  : { about: about ?? undefined, noteId: forgetting?.id },
                { ...options, requestId: newRequestId() },
              ),
            forgetting === 'everything' ? 'Everything forgotten' : 'Note forgotten',
            'It wasn’t forgotten',
          ).then((done) => {
            if (done) setForgetting(null)
          })
        }
        open={forgetting !== null}
        title={forgetting === 'everything' ? 'Forget every note?' : `Forget “${forgetting?.topic ?? ''}”?`}
      >
        It is deleted for good. Nothing of it is kept, and it can’t be undone.
      </ConfirmDialog>
    </div>
  )
}

function NoteForm({
  busy,
  initial,
  onCancel,
  onSave,
}: {
  busy: boolean
  initial?: Note
  onCancel: () => void
  onSave: (note: { topic: string; body: string; source?: string }) => Promise<void>
}) {
  const [topic, setTopic] = useState(initial?.topic ?? '')
  const [body, setBody] = useState(initial?.body ?? '')
  const [source, setSource] = useState(initial?.source ?? '')
  const submit = (event: FormEvent) => {
    event.preventDefault()
    if (!topic.trim() || !body.trim()) return
    void onSave({ topic: topic.trim(), body, source: source.trim() || undefined })
  }
  return (
    <form className="aw-knowledge__form" onSubmit={submit}>
      <TextField autoFocus label="Topic" maxLength={200} onChange={(event) => setTopic(event.target.value)} placeholder="Coffee, Work hours, Family" required value={topic} />
      <TextArea label="What’s known" maxLength={20000} onChange={(event) => setBody(event.target.value)} required rows={4} value={body} />
      <TextField hint="Optional: a link, or where it came up." label="Source" maxLength={500} onChange={(event) => setSource(event.target.value)} value={source} />
      <div className="aw-knowledge__form-actions">
        <Button onClick={onCancel} type="button" variant="ghost">
          Cancel
        </Button>
        <Button busy={busy} disabled={!topic.trim() || !body.trim()} type="submit" variant="primary">
          {initial ? 'Save' : 'Add note'}
        </Button>
      </div>
    </form>
  )
}

function Readers({
  about,
  busy,
  name,
  onSet,
  owner,
  readers,
}: {
  about: string | null
  busy: string | null
  name: string | null
  onSet: (reader: string, name: string, access: Access | 'none') => void
  owner: string
  readers: NonNullable<ListView['readers']>
}) {
  const workspaceId = useWorkspaceId()
  const [typed, setTyped] = useState('')
  const search = useSettled(typed, 200)
  const [access, setAccess] = useState<Access>('read')
  const people = useQuery({
    queryKey: knowledgeKeys.people(workspaceId, search),
    queryFn: ({ signal }) => callOp('people_search', { query: search, limit: 6 }, { signal, workspaceId: workspaceId ?? undefined }),
    enabled: search.length > 0,
  })
  const already = new Set(readers.map((reader) => reader.account.id))
  const matches = (people.data?.people ?? []).filter((person) => person.id !== owner && !already.has(person.id)).slice(0, 6)
  return (
    <section aria-labelledby="knowledge-readers" className="aw-knowledge__section">
      <h2 className="aw-knowledge__heading" id="knowledge-readers">
        Who else reads {about ? `${name ?? 'its'} notes` : 'your notes'}
      </h2>
      {readers.length ? (
        <ul className="aw-knowledge__readers">
          {readers.map((reader) => (
            <li className="aw-knowledge__reader" key={reader.account.id}>
              <span>
                {reader.account.name}
                {reader.account.kind === 'person' ? null : <span className="aw-knowledge__muted"> · {reader.account.kind}</span>}
              </span>
              <span className="aw-knowledge__reader-actions">
                <SelectField
                  compact
                  label={`What ${reader.account.name} can do`}
                  onChange={(event) => onSet(reader.account.id, reader.account.name, event.target.value as Access)}
                  value={reader.access}
                >
                  <option value="read">Read</option>
                  <option value="write">Read and write</option>
                </SelectField>
                <Button busy={busy === `reader-${reader.account.id}`} onClick={() => onSet(reader.account.id, reader.account.name, 'none')} size="sm" variant="ghost">
                  Shut out
                </Button>
              </span>
            </li>
          ))}
        </ul>
      ) : (
        <p className="aw-knowledge__muted">Nobody yet. An agent you let in can read{access === 'write' ? ', add, correct and forget' : ''} notes here.</p>
      )}
      <p className="aw-knowledge__muted">Letting an agent in also lets in whoever can manage it, which can include the workspace’s owners and admins: they can see what it sees.</p>
      <div className="aw-knowledge__bar">
        <TextField compact label="Let someone in" onChange={(event) => setTyped(event.target.value)} placeholder="Name or @handle" value={typed} />
        <SelectField compact label="What they can do" onChange={(event) => setAccess(event.target.value as Access)} value={access}>
          <option value="read">Read</option>
          <option value="write">Read and write</option>
        </SelectField>
      </div>
      {search && matches.length ? (
        <ul className="aw-knowledge__readers">
          {matches.map((person) => (
            <li className="aw-knowledge__reader" key={person.id}>
              <span>
                {person.name} <span className="aw-knowledge__muted">@{person.handle}</span>
              </span>
              <Button
                busy={busy === `reader-${person.id}`}
                onClick={() => {
                  onSet(person.id, person.name, access)
                  setTyped('')
                }}
                size="sm"
              >
                Let in
              </Button>
            </li>
          ))}
        </ul>
      ) : search && people.isSuccess ? (
        <p className="aw-knowledge__muted">Nobody by that name.</p>
      ) : null}
      {readers.length ? null : <Banner tone="info">Being an owner or admin of the workspace doesn’t open these notes by itself. Only the people and agents you let in here read them, and whoever can manage an agent you let in.</Banner>}
    </section>
  )
}
