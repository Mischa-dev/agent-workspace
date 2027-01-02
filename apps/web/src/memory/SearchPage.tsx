import { ListFilter } from 'lucide-react'
import { useCallback, useEffect, useRef, useState, type FormEvent } from 'react'
import { useQuery } from '@tanstack/react-query'
import { Link, useSearchParams } from 'react-router-dom'

import { requestJson } from '../api/client'
import { isApiError } from '../api/errors'
import { queryKeys } from '../api/queryKeys'
import { useWorkspaceId } from '../app/workspace'
import { useProjects } from '../projects/hooks'
import { useMobileWidth } from '../shell/mobileNavigation'
import { useShellPage } from '../shell/shellStore'
import {
  Banner,
  Button,
  EmptyState,
  Icon,
  IconButton,
  ListSkeleton,
  Menu,
  PageHeader,
  Row,
  RowList,
  StatusChip,
  TextField,
  countLabel,
  showToast,
  describeLoadError,
  formatFullDate,
  formatRelative,
} from '../ui'
import { useListKeys } from '../ui/listKeys'
import { useTimeToShow } from '../telemetry/useTimeToShow'
import { MarkedText } from '../ui/MarkedText'
import { SearchAnswer } from './SearchAnswer'
import { KIND_ICON, KIND_LABEL } from './searchKinds'
import { savedSearchName, useSavedSearches, useSetSavedSearch } from './savedSearches'
import { describeFilter, parseSearchQuery, queryFilters, withToken, withoutToken } from './searchQuery'
import '../styles/pages.css'
import { useHomeExperience, useProjectExperience } from '../experience/layout'

type SearchHit = {
  kind: 'message' | 'thread' | 'task' | 'page' | 'decision' | 'record' | 'file' | 'link' | 'whiteboard' | 'sheet' | 'artifact'
  id: string
  title: string
  /** A thread's or task's status, or "superseded" for a replaced decision. */
  status?: string | null
  snippet: string
  /** Null for a workspace's own board, which is in no project. */
  projectId: string | null
  workspaceId: string
  projectName: string
  conversationName: string | null
  author: string | null
  at: string
  path: string
}

/** The title and its status apart. Servers before `status` was its own field put it in the title's last brackets. */
function titleAndStatus(hit: SearchHit): { title: string; status: string | null } {
  if (hit.status !== undefined) return { title: hit.title, status: hit.status }
  if (hit.kind === 'thread' || hit.kind === 'task') {
    const match = /^(.*) \(([^()]+)\)$/s.exec(hit.title)
    if (match) return { title: match[1], status: match[2] }
  }
  if (hit.kind === 'decision' && hit.title.endsWith(' (superseded)')) {
    return { title: hit.title.slice(0, -' (superseded)'.length), status: 'superseded' }
  }
  return { title: hit.title, status: null }
}

/** A page is also a record in its space's Pages collection, with the same
 * ID. Prefer the page when both matched. Record-only searches keep the row. */
function visibleResults({ hits }: { hits: SearchHit[] }) {
  const identity = (hit: SearchHit) => `${hit.workspaceId}:${hit.projectId}:${hit.id}`
  const pages = new Set(hits.filter((hit) => hit.kind === 'page').map(identity))
  return hits.filter((hit) => hit.kind !== 'record' || !pages.has(identity(hit)))
}

/** Keep each shortcut next to the module that supplies it. */
const QUICK_FILTERS = [
  { token: 'from:me', label: 'From you' },
  { token: 'is:dm', label: 'In DMs', module: 'messages' },
  { token: 'is:unread', label: 'Unread' },
  { token: 'is:saved', label: 'Saved' },
  { token: 'has:file', label: 'Has a file' },
  { token: 'has:link', label: 'Has a link' },
]

const capitalized = (text: string) => text.charAt(0).toUpperCase() + text.slice(1)

/** Where the words are, with the ones that matched marked. */
function Snippet({ text }: { text: string }) {
  return (
    <p className="aw-row__text aw-search__snippet">
      <MarkedText text={text} />
    </p>
  )
}

function SearchTips({ active, channels, tasks }: { active: boolean; channels: boolean; tasks: boolean }) {
  return (
    <details className="aw-search__help" open={!active}>
      <summary>Search tips</summary>
      Narrow with <code>from:@name</code>
      {channels ? <>, <code>in:#channel</code></> : null}
      , <code>during:2026-10</code>, <code>has:link</code>
      {tasks ? <>, <code>is:unread</code> or <code>kind:task</code></> : <> or <code>is:unread</code></>}.
    </details>
  )
}

/** Search everything you can see: messages, threads, tasks, pages, decisions and files by name. */
export function SearchPage() {
  const experience = useHomeExperience()
  // An answer belongs to the workspace it was asked in: another workspace starts without one.
  const workspaceId = useWorkspaceId()
  // The hints name only what this workspace has (W1.39).
  const channelsOn = experience.moduleOn('channels')
  const tasksOn = experience.moduleOn('tasks')
  const [params, setParams] = useSearchParams()
  const query = params.get('q') ?? ''
  const projectId = params.get('projectId') ?? ''
  // Searching one project, answers follow that project's layout.
  const projectExperience = useProjectExperience(projectId)
  const answers = projectId ? projectExperience : experience
  const projects = useProjects()
  const scope = projectId ? (projects.data?.projects.find((project) => project.id === projectId) ?? null) : null
  // The box follows the address, so Back shows what was searched then.
  const [draft, setDraft] = useState(query)
  const [shownQuery, setShownQuery] = useState(query)
  // What the box itself sent there, which must not come back over what was typed since.
  const [sent, setSent] = useState<string | null>(null)
  if (shownQuery !== query) {
    setShownQuery(query)
    if (query !== sent) setDraft(query)
  }
  const send = useCallback(
    (words: string) => {
      setSent(words)
      setParams(
        (current) => {
          const next = new URLSearchParams(current)
          if (words) next.set('q', words)
          else next.delete('q')
          next.delete('ask')
          return next
        },
        { replace: true },
      )
    },
    [setParams],
  )
  // It searches as you type, once you pause. A filter still being typed (`from:`) waits for the rest of it, or for Enter.
  const typed = draft.trim()
  useEffect(() => {
    if (typed === query.trim() || parseSearchQuery(typed).errors.length) return undefined
    const timer = window.setTimeout(() => send(typed), 200)
    return () => window.clearTimeout(timer)
  }, [query, send, typed])
  const results = useQuery({
    // The list covers the workspace on screen, as the answer under it does (AWD-224).
    queryKey: queryKeys.search(query, projectId, workspaceId ?? undefined),
    queryFn: ({ signal }) => {
      const search = new URLSearchParams({ q: query })
      if (projectId) search.set('projectId', projectId)
      if (workspaceId) search.set('workspaceId', workspaceId)
      return requestJson<{ hits: SearchHit[] }>(`/api/v1/search?${search}`, { signal })
    },
    select: visibleResults,
    // The last words' results stay until the next ones are here, so the list never blanks as you type.
    // Another workspace's, or another project's, never do.
    placeholderData: (previous, asked) => (asked?.queryKey[2] === projectId && asked.queryKey[3] === (workspaceId ?? undefined) ? previous : undefined),
    // A filter typed wrong is shown on its chip, not sent.
    enabled: query.trim().length > 0 && parseSearchQuery(query).errors.length === 0,
    retry: (count, error) => !(isApiError(error) && error.status < 500) && count < 2,
  })
  useTimeToShow('search_results', query.trim(), results.isSuccess && !results.isFetching)
  const wrong = parseSearchQuery(query).errors
  const submit = (event: FormEvent) => {
    event.preventDefault()
    send(typed)
  }
  // Down from the field skips the filters. Escape from a result resumes editing the query.
  const input = useRef<HTMLInputElement>(null)
  const resultsRef = useRef<HTMLDivElement>(null)
  useListKeys(resultsRef, '.aw-row__link', {
    onEscape: () => {
      if (!resultsRef.current?.contains(document.activeElement)) return false
      input.current?.focus()
      return true
    },
  })
  // Nothing asked, nothing shown: not what was found before.
  const found = query.trim() && !wrong.length ? results.data : undefined
  const hits = found ?? []
  const oneProject = Boolean(projectId) || hits.every((hit) => hit.projectId === hits[0]?.projectId)
  useShellPage({ mainClassName: 'aw-main--page', project: scope })
  const mobile = useMobileWidth()
  const filters = queryFilters(query)
  const shortcuts = QUICK_FILTERS.filter((quick) => !quick.module || experience.moduleOn(quick.module))
  const active = (token: string) => filters.find((filter) => filter.token.toLowerCase() === token)
  const savedSearches = useSavedSearches()
  const setSaved = useSetSavedSearch()
  const saved = savedSearches.data?.searches ?? []
  const savedHere = saved.find((search) => search.query.trim() === query.trim()) ?? null
  const failed = (title: string) => (reason: unknown) =>
    showToast({ tone: 'danger', title, description: reason instanceof Error ? reason.message : 'Try again.' })
  const saveThis = () =>
    void setSaved({ name: savedSearchName(query), query: query.trim() }).then(
      () => showToast({ tone: 'success', title: 'Search saved', description: 'It’s under Saved searches here and in the command menu.' }),
      failed('The search wasn’t saved'),
    )
  const forget = (id: string) => void setSaved({ savedSearchId: id, delete: true }).catch(failed('The saved search wasn’t removed'))
  const searchFor = (next: string) => {
    // Removing the only term also removes the filter menu's trigger.
    if (!next.trim()) input.current?.focus()
    const search = new URLSearchParams(params)
    search.set('q', next)
    setParams(search)
  }
  const searchEverything = () => {
    const next = new URLSearchParams(params)
    next.delete('projectId')
    setParams(next)
  }
  return (
    <>
      <div className="aw-page aw-page--reading">
        <PageHeader
          actions={query.trim() ? (
            savedHere ? (
              <Button icon="star" onClick={() => forget(savedHere.id)} size="sm" variant="ghost">
                Saved · remove
              </Button>
            ) : (
              <Button icon="star" onClick={saveThis} size="sm">
                Save search
              </Button>
            )
          ) : null}
          icon="search"
          title="Search"
        />
        <form className="aw-inline-form aw-search__form" onSubmit={submit} role="search">
          <TextField
            aria-label={scope ? `Search ${scope.name}` : 'Search'}
            autoFocus
            id="search-query"
            maxLength={200}
            onChange={(event) => setDraft(event.target.value)}
            onKeyDown={(event) => {
              if (event.key !== 'ArrowDown' || event.nativeEvent.isComposing || draft.trim() !== query.trim()) return
              const first = resultsRef.current?.querySelector<HTMLElement>('.aw-row__link')
              if (!first) return
              event.preventDefault()
              first.focus()
            }}
            placeholder="theming decision, AWD-12, “exact phrase”, from:@name…"
            ref={input}
            value={draft}
          />
        </form>
        <div className="aw-search__filters">
          {filters.length ? (
            <ul aria-label="Filters in this search" className="aw-search__chips">
              {filters.map((filter, index) => (
                <li key={`${filter.token}:${index}`}>
                  <Button
                    aria-label={`Remove filter: ${describeFilter(filter)}`}
                    className={filter.ok ? 'aw-search__chip' : 'aw-search__chip aw-search__chip--wrong'}
                    iconEnd="x"
                    onClick={(event) => {
                      searchFor(withoutToken(query, filter.token))
                      if (!event.detail) input.current?.focus()
                    }}
                    size="sm"
                    title={filter.ok ? filter.token : 'This filter takes other values.'}
                  >
                    {describeFilter(filter)}
                  </Button>
                </li>
              ))}
            </ul>
          ) : null}
          {query.trim() && mobile ? (
            <Menu
              items={shortcuts.map(({ token, label }) => {
                const filter = active(token)
                return {
                  label,
                  checked: Boolean(filter),
                  onSelect: () => searchFor(filter ? withoutToken(query, filter.token) : withToken(query, token)),
                }
              })}
              label="Search filters"
              trigger={<Button icon={ListFilter} iconEnd="chevron-down" size="sm">Filter</Button>}
            />
          ) : query.trim() ? (
            shortcuts.filter((quick) => !active(quick.token)).map((quick) => (
              <Button icon="plus" key={quick.token} onClick={() => searchFor(withToken(query, quick.token))} size="sm" variant="ghost">
                {quick.label}
              </Button>
            ))
          ) : null}
          <SearchTips active={Boolean(query.trim())} channels={channelsOn} tasks={tasksOn} />
        </div>
        {!query.trim() && saved.length ? (
          <section aria-label="Saved searches" className="aw-search__saved">
            <h2>Saved searches</h2>
            <ul>
              {saved.map((search) => (
                <li key={search.id}>
                  <Link to={`?${new URLSearchParams({ q: search.query })}`}>{search.name}</Link>
                  {search.name !== search.query ? <code>{search.query}</code> : null}
                  <IconButton icon="x" label={`Remove saved search ${search.name}`} onClick={() => forget(search.id)} size="sm" />
                </li>
              ))}
            </ul>
          </section>
        ) : null}
        {projectId ? (
          <p className="aw-search__scope">
            <span>
              In <strong>{scope?.name ?? 'one project'}</strong>
            </span>
            <Button icon="x" onClick={searchEverything} size="sm" variant="ghost">
              Search everything
            </Button>
          </p>
        ) : null}
        <div aria-busy={results.isFetching} className="aw-search__results" ref={resultsRef}>
          <span className={hits.length ? 'aw-search__count' : 'visually-hidden'} role="status">
            {found ? countLabel(hits.length, 'result') : ''}
          </span>
          {wrong.length ? (
            <Banner role="note" title={`${wrong.join(', ')} isn’t a filter this search knows.`} tone="warning">
              Fix it or take it out to search. The filters are from:, in:, during:, on:, before:, after:, has:, is: and kind:.
            </Banner>
          ) : null}
          {results.isLoading ? <ListSkeleton label="Searching" rows={3} /> : null}
          {results.isError ? (
            <Banner onRetry={() => void results.refetch()} tone="danger" title="Search didn’t work.">
              {describeLoadError(results.error)}
            </Banner>
          ) : null}
          {found && hits.length === 0 ? (
            <EmptyState
              action={
                projectId ? (
                  <Button onClick={searchEverything} variant="secondary">
                    Search everything
                  </Button>
                ) : null
              }
              icon="search"
              title="Nothing found"
            >
              {filters.length ? 'Try fewer filters or different words.' : 'Try fewer or different words.'}
            </EmptyState>
          ) : null}
          {/* An answer needs words to answer, not only filters. It looks by meaning, so it can find something where the words found nothing. */}
          {answers.shows('search.answers') && parseSearchQuery(query).text.trim() && found ? (
            <SearchAnswer asking={params.get('ask') === '1'} key={`${workspaceId ?? ''}:${projectId}:${query}`} projectId={projectId} query={query} />
          ) : null}
          {hits.length > 0 ? (
            <RowList flat label="Results">
              {hits.map((hit) => {
                const { status, title } = titleAndStatus(hit)
                // A message's title already says who wrote it and where, so those aren't said again.
                const context = new Set([oneProject ? null : hit.projectName, hit.conversationName, hit.author].filter((name) => name && !title.includes(name)))
                return (
                  <Row
                    className="aw-row--link"
                    key={`${hit.kind}:${hit.id}`}
                    leading={<Icon className="aw-search__kind" name={KIND_ICON[hit.kind]} size={17} />}
                    meta={
                      <span className="aw-search__meta">
                        <span>{KIND_LABEL[hit.kind]}</span>
                        {status ? <StatusChip tone="muted">{capitalized(status)}</StatusChip> : null}
                        {Array.from(context, (name) => name ? <span key={name}>{name}</span> : null)}
                        <time dateTime={hit.at} title={formatFullDate(hit.at)}>
                          {formatRelative(hit.at)}
                        </time>
                      </span>
                    }
                    title={
                      <Link className="aw-row__link" to={hit.kind === 'message' ? `${hit.path}#message-${hit.id}` : hit.path}>
                        {title}
                      </Link>
                    }
                  >
                    {hit.snippet && hit.snippet.replaceAll('**', '').trim() !== title.trim() ? <Snippet text={hit.snippet} /> : null}
                  </Row>
                )
              })}
            </RowList>
          ) : null}
        </div>
      </div>
    </>
  )
}
