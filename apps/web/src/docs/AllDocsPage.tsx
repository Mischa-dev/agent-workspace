import { memo, useDeferredValue, useState } from 'react'
import { keepPreviousData, useQuery } from '@tanstack/react-query'
import { Link, useNavigate } from 'react-router-dom'

import type { RecentDoc } from '../api/generated/operations'
import { opQuery } from '../api/ops'
import { here } from '../app/href'
import { useWorkspaceId } from '../app/workspace'
import { useHomeExperience } from '../experience/layout'
import { useWorkspaceProjects } from '../projects/hooks'
import { useShellPage } from '../shell/shellStore'
import {
  Button,
  ButtonLink,
  EmptyState,
  ErrorState,
  Icon,
  ListSkeleton,
  Menu,
  PageHeader,
  SegmentedControl,
  SelectField,
  TextField,
  formatFullDate,
  formatRelative,
} from '../ui'
import { NewDocDialog } from './DocDialogs'
import { DocThumb } from './DocThumb'
import { MADE_KINDS, docHref, kindIcon, kindLabel, type MadeKind } from './docsModel'
import './docs.css'
import './allDocs.css'

/** The most it lists at once; older ones are found by their title. */
const MOST = 120

const VIEW = 'aw.docs.view'
type View = 'cards' | 'list'

function readView(): View {
  try {
    return window.localStorage.getItem(VIEW) === 'list' ? 'list' : 'cards'
  } catch {
    return 'cards'
  }
}

/** Today, This week, Earlier: enough to find something by when it last changed. */
function groups(docs: readonly RecentDoc[], now = new Date()) {
  const today = new Date(now).setHours(0, 0, 0, 0)
  const parts = [
    { label: 'Today', from: today },
    { label: 'This week', from: today - 6 * 86_400_000 },
    { label: 'Earlier', from: -Infinity },
  ]
  let before = Infinity
  return parts.flatMap(({ from, label }) => {
    const inside = docs.filter((doc) => Date.parse(doc.updatedAt) >= from && Date.parse(doc.updatedAt) < before)
    before = from
    return inside.length ? [{ label, docs: inside }] : []
  })
}

// While a filter is pending, leave unchanged thumbnails alone.
const DocCard = memo(function DocCard({ doc, place, view, when }: { doc: RecentDoc; place: string; view: View; when: string }) {
  return (
    <li>
      <Link className="aw-doccard" data-part="doc-card" to={docHref(doc.spaceId, doc) ?? here('/docs')}>
        {view === 'cards' ? <DocThumb excerpt={doc.excerpt} kind={doc.kind} /> : null}
        <span className="aw-doccard__kind">
          <Icon label={kindLabel(doc.kind)} name={kindIcon(doc.kind)} size={16} />
        </span>
        <span className="aw-doccard__words">
          <strong>
            {doc.title}
            {doc.restricted ? <Icon label="Only chosen people" name="lock" size={14} /> : null}
          </strong>
          <span>{place}</span>
        </span>
        <span className="aw-doccard__when" title={formatFullDate(doc.updatedAt)}>
          {when}
          {doc.updatedByName ? ` · ${doc.updatedByName}` : ''}
        </span>
      </Link>
    </li>
  )
})

/** Docs across every space you are in, the latest change first. */
export default function AllDocsPage() {
  // Keep previous results while filtering, but only inside this workspace.
  const workspaceId = useWorkspaceId() ?? undefined
  return <WorkspaceDocs key={workspaceId} workspaceId={workspaceId} />
}

function WorkspaceDocs({ workspaceId }: { workspaceId: string | undefined }) {
  const experience = useHomeExperience()
  const { projects } = useWorkspaceProjects()
  const navigate = useNavigate()
  const [find, setFind] = useState('')
  const [kind, setKind] = useState<MadeKind | ''>('')
  const [space, setSpace] = useState('')
  const [view, setView] = useState(readView)
  const [making, setMaking] = useState<MadeKind | null>(null)
  const query = useDeferredValue(find.trim())
  const mine = useQuery(opQuery('space_personal_get', {}, { workspaceId }))
  const list = useQuery({
    ...opQuery('doc_recent_list', { limit: MOST, ...(query ? { query } : {}), ...(kind ? { kinds: [kind] } : {}), ...(space ? { spaceId: space } : {}) }, { workspaceId }),
    placeholderData: keepPreviousData,
  })
  useShellPage({ mainClassName: 'aw-main--page' })

  const label = (one: MadeKind) => (one === 'page' ? experience.label('page') : kindLabel(one))
  const kinds = MADE_KINDS.filter((one) => experience.moduleOn(`${one}s`))
  const docs = list.data?.docs ?? []
  const narrowed = Boolean(query || kind || space)
  const places = [...(mine.data ? [{ id: mine.data.id, name: 'My space' }] : []), ...projects.map((project) => ({ id: project.id, name: project.name }))]
  const newButton = places.length ? (
    <Menu
      items={kinds.map((one) => ({ label: label(one), icon: kindIcon(one), onSelect: () => setMaking(one) }))}
      label="New"
      placement="bottom-end"
      trigger={
        <Button icon="plus" variant="primary">
          New
        </Button>
      }
    />
  ) : null

  return (
    <div className="aw-page aw-alldocs" data-view={view}>
      <PageHeader
        actions={
          <>
            {mine.data ? (
              <ButtonLink icon="user" to={here('/my-space')} variant="ghost">
                My space
              </ButtonLink>
            ) : null}
            {newButton}
          </>
        }
        title="Docs"
      />
      <div className="aw-alldocs__tools">
        <TextField
          compact
          aria-label="Find a doc by title"
          onChange={(event) => setFind(event.target.value)}
          placeholder="Find by title"
          prefix={<Icon name="search" size={16} />}
          type="search"
          value={find}
        />
        <SelectField compact aria-label="Kind" onChange={(event) => setKind(event.target.value as MadeKind | '')} value={kind}>
          <option value="">Every kind</option>
          {kinds.map((one) => (
            <option key={one} value={one}>
              {one === 'page' ? experience.label('page', 'many') : `${kindLabel(one)}s`}
            </option>
          ))}
        </SelectField>
        {places.length > 1 ? (
          <SelectField compact aria-label="Where" onChange={(event) => setSpace(event.target.value)} value={space}>
            <option value="">Everywhere</option>
            {places.map(({ id, name }) => (
              <option key={id} value={id}>
                {name}
              </option>
            ))}
          </SelectField>
        ) : null}
        <SegmentedControl
          label="Show as"
          onChange={(next) => {
            setView(next)
            try {
              window.localStorage.setItem(VIEW, next)
            } catch {
              // Only forgotten on the next visit.
            }
          }}
          options={[
            { label: 'Cards', value: 'cards' },
            { label: 'List', value: 'list' },
          ]}
          value={view}
        />
      </div>
      {list.isPending ? <ListSkeleton label="Loading docs" rows={6} /> : null}
      {list.isError ? <ErrorState error={list.error} onRetry={() => void list.refetch()} title="Docs didn’t load" /> : null}
      {list.isSuccess && !docs.length ? (
        <EmptyState action={narrowed ? null : newButton} icon={narrowed ? 'search' : 'folder'} title={narrowed ? 'No docs match' : 'No docs yet'}>
          {narrowed ? 'Try another word, kind or place.' : 'Pages, sheets and whiteboards from every project show here, the latest change first.'}
        </EmptyState>
      ) : null}
      {groups(docs).map((group) => (
        <section aria-label={group.label} className="aw-alldocs__group" key={group.label}>
          <h2>{group.label}</h2>
          <ul>
            {group.docs.map((doc) => (
              <DocCard doc={doc} key={doc.id} place={doc.spaceId === mine.data?.id ? 'My space' : doc.spaceName} view={view} when={formatRelative(doc.updatedAt)} />
            ))}
          </ul>
        </section>
      ))}
      {docs.length >= MOST ? <p className="aw-alldocs__end">These are the {MOST} changed last. Find an older one by its title.</p> : null}
      {making ? (
        <NewDocDialog
          entries={[]}
          folderId={null}
          kind={making}
          noun={label(making).toLowerCase()}
          onClose={() => setMaking(null)}
          onMade={(made) => {
            const href = made.kind === 'folder' ? null : docHref(made.projectId, { id: made.id, kind: made.kind })
            if (href) void navigate(href)
          }}
          places={places}
          projectId={places[0].id}
        />
      ) : null}
    </div>
  )
}
