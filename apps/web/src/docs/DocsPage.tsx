import { Suspense, lazy, useMemo, useState, type CSSProperties } from 'react'
import { useQuery } from '@tanstack/react-query'
import { Link, useNavigate, useParams, useSearchParams } from 'react-router-dom'

import type { DocEntry } from '../api/generated/operations'
import { opQuery, useOp } from '../api/ops'
import { toastError } from '../app/mutations'
import { spaceHref } from '../app/href'
import { useProjectExperience } from '../experience/layout'
import { readyStores, resourceItem, resourceMenu, thingUrl, useFileStores } from '../pieces/resourceActions'
import { ProjectPageError, ProjectPageLoading } from '../projects/ProjectPageStates'
import { useProject } from '../projects/hooks'
import { projectAreaHref } from '../projects/locations'
import { useShellPage } from '../shell/shellStore'
import { Button, ButtonLink, ConfirmDialog, EmptyState, ErrorState, Icon, IconButton, ListSkeleton, Menu, PageHeader, SegmentedControl, StatusChip, TextField, countLabel, describeError, formatRelative, showToast, type MenuEntry } from '../ui'
import { CopyDocDialog } from './CopyDocDialog'
import { DocAccessDialog, MoveDocDialog, NewDocDialog, RenameFolderDialog } from './DocDialogs'
import { MoveToSpaceDialog } from './MoveToSpaceDialog'
import { OUT_OF_DATE, outOfDateChip, sortText, updateText } from './freshnessModel'
import { MADE_KINDS, MOVES_BETWEEN_SPACES, docHref, docRows, indexedDocs, kindIcon, kindLabel, readOpened, writeOpened, type DocRow, type MadeKind } from './docsModel'
import './docs.css'

const AskAgentDialog = lazy(() => import('../pieces/AskAgentDialog').then((module) => ({ default: module.AskAgentDialog })))
const ReportsDialog = lazy(() => import('./DocFreshness').then((module) => ({ default: module.ReportsDialog })))
const BringInDialog = lazy(() => import('../file-sources/FileSourceDialogs').then((module) => ({ default: module.BringInDialog })))

type Open =
  | { dialog: 'new'; kind: MadeKind | 'folder'; folderId: string | null }
  | { dialog: 'bring' | 'reports' }
  | { dialog: 'ask'; title: string; text: string }
  | { dialog: 'rename' | 'move' | 'space' | 'copy' | 'access' | 'remove'; entry: DocEntry }

/** So many documents outside any folder that sorting them is worth offering. */
const LOOSE_MANY = 12

/** The lists each kind keeps of its own: templates, archived ones and the rest live there. */
const BY_KIND: { module: string; label: string; path: (projectId: string) => string }[] = [
  { module: 'pages', label: 'Pages', path: (projectId) => spaceHref(projectId, '/pages') },
  { module: 'sheets', label: 'Sheets', path: (projectId) => projectAreaHref(projectId, 'sheets') },
  { module: 'collections', label: 'Collections', path: (projectId) => projectAreaHref(projectId, 'collections') },
  { module: 'dashboards', label: 'Dashboards', path: (projectId) => projectAreaHref(projectId, 'dashboards') },
  // Not in the tree yet: an artifact is listed in its own area.
  { module: 'artifacts', label: 'Artifacts', path: (projectId) => spaceHref(projectId, '/artifacts') },
]

/**
 * A project's Docs: its pages, sheets, whiteboards, collections and
 * dashboards in one tree, with folders. Anything in it can be moved into a
 * folder, and a folder or a single document can be kept to chosen people.
 * In someone's own space it is the first page, titled My space: nobody else
 * is there, so nothing about who can see a document is offered.
 */
export default function DocsPage() {
  const { projectId = '' } = useParams()
  // Keyed by project, so the folders left open are read again for each one.
  return <Docs key={projectId} projectId={projectId} />
}

function Docs({ projectId }: { projectId: string }) {
  const project = useProject(projectId)
  const experience = useProjectExperience(projectId)
  const fileStores = useFileStores(experience.shows('workspace.file_sources'))
  const list = useQuery({ ...opQuery('doc_list', { spaceId: projectId, deep: true }), enabled: Boolean(projectId) })
  const navigate = useNavigate()
  const [opened, setOpened] = useState(() => readOpened(projectId))
  const [open, setOpen] = useState<Open | null>(null)
  const [removeError, setRemoveError] = useState<string | null>(null)
  const remove = useOp('doc_folder_update', { invalidates: ['doc_list'] })

  const mark = useOp('doc_upkeep_set', { invalidates: ['doc_list', 'doc_upkeep_get'], onSuccess: () => showToast({ tone: 'success', title: 'Noted' }) })

  useShellPage({ project: project.data })

  const entries = useMemo(() => list.data?.entries ?? [], [list.data])
  const [params, setParams] = useSearchParams()
  const find = params.get('find') ?? ''
  const recent = params.get('order') === 'recent'
  const indexed = recent || Boolean(find.trim())
  const pageName = experience.label('page')
  const rows = useMemo(() => indexed
    ? indexedDocs(entries, find, recent, (kind) => kind === 'page' ? pageName : kindLabel(kind))
    : docRows(entries, opened), [entries, find, indexed, opened, pageName, recent])
  const browse = (search = '', byDate = false) => {
    const next = new URLSearchParams(params)
    if (search) next.set('find', search)
    else next.delete('find')
    if (byDate) next.set('order', 'recent')
    else next.delete('order')
    setParams(next, { replace: true })
  }
  const byId = useMemo(() => new Map(entries.map((entry) => [entry.id, entry])), [entries])

  if (project.isPending) return <ProjectPageLoading label="Loading docs" />
  if (project.isError) return <ProjectPageError error={project.error} onRetry={() => void project.refetch()} />

  // A layout may call pages something else (notes, drafts); every other kind keeps its name.
  const label = (kind: DocEntry['kind']) => (kind === 'page' ? experience.label('page') : kindLabel(kind))
  const live = !project.data.archivedAt
  const personal = project.data.kind === 'personal'
  const canEdit = new Set(live ? (list.data?.canEdit ?? []) : [])
  const makes = MADE_KINDS.filter((kind) => canEdit.has(kind))
  const canFolder = canEdit.size > 0

  const toggle = (id: string, on?: boolean) => {
    const next = new Set(opened)
    if (on ?? !next.has(id)) next.add(id)
    else next.delete(id)
    setOpened(next)
    writeOpened(projectId, next)
  }
  const newItems = (folderId: string | null): MenuEntry[] => [
    ...makes.map((kind) => ({ label: label(kind), icon: kindIcon(kind), onSelect: () => setOpen({ dialog: 'new', kind, folderId }) })),
    ...(makes.length && canFolder ? [{ separator: true as const }] : []),
    ...(canFolder ? [{ label: 'Folder', icon: 'folder' as const, onSelect: () => setOpen({ dialog: 'new', kind: 'folder' as const, folderId }) }] : []),
  ]
  const showsTemplates = experience.shows('workspace.templates')
  // A file from an outside store, where one is connected and this space makes what a file becomes.
  const bringsIn = new Set(makes.filter((kind): kind is 'page' | 'sheet' => kind === 'page' || kind === 'sheet'))
  const showsBringIn = bringsIn.size > 0 && readyStores(fileStores.data?.sources).length > 0
  const topNew: MenuEntry[] = [
    ...newItems(null),
    ...((makes.length && showsTemplates) || showsBringIn ? [{ separator: true as const }] : []),
    ...(makes.length && showsTemplates ? [{ label: 'From a template…', icon: 'layers' as const, onSelect: () => void navigate(spaceHref(projectId, '/templates')) }] : []),
    ...(showsBringIn ? [{ label: 'From a file source…', icon: 'folder' as const, onSelect: () => setOpen({ dialog: 'bring' }) }] : []),
  ]
  const newButton = topNew.length ? (
    <Menu
      items={topNew}
      label="New"
      placement="bottom-end"
      trigger={
        <Button icon="plus" variant="primary">
          New
        </Button>
      }
    />
  ) : null
  const kinds = BY_KIND.filter((kind) => experience.moduleOn(kind.module))
  const actions = (
    <>
      {kinds.length ? (
        <Menu
          items={kinds.map((kind) => ({ label: kind.module === 'pages' ? experience.label('page', 'many') : kind.label, onSelect: () => void navigate(kind.path(projectId)) }))}
          label="Browse one kind"
          placement="bottom-end"
          trigger={
            <Button iconEnd="chevron-down" variant="ghost">
              By kind
            </Button>
          }
        />
      ) : null}
      {showsTemplates ? (
        <ButtonLink icon="layers" to={spaceHref(projectId, '/templates')} variant="ghost">
          Templates
        </ButtonLink>
      ) : null}
      {newButton}
    </>
  )

  const say = (entry: DocEntry, what: 'still_right' | 'out_of_date' | 'report' | 'not_report') => mark.mutate({ id: entry.id, mark: what }, { onError: (error) => toastError('It wasn’t marked', error) })
  // Whether a document is still right, and whether it goes away by itself (AWD-353).
  const upkeepMenu = (entry: DocEntry): MenuEntry[] =>
    entry.kind === 'folder' || !experience.shows('page.freshness')
      ? []
      : [
          ...(entry.outOfDate
            ? [
                resourceItem.stillRight(() => say(entry, 'still_right')),
                { label: 'Ask for an update', icon: 'bot' as const, onSelect: () => setOpen({ dialog: 'ask', title: 'Ask for an update', text: updateText(entry.title, thingUrl(entry.kind, entry.id), entry.outOfDate) }) },
              ]
            : [resourceItem.outdated(() => say(entry, 'out_of_date'))]),
          ...(entry.kind === 'page'
            ? [entry.report ? { label: 'Not a report', icon: 'archive' as const, onSelect: () => say(entry, 'not_report') } : { label: 'Mark as a report', icon: 'archive' as const, onSelect: () => say(entry, 'report') }]
            : []),
        ]

  // The shared set (AWD-340), as far as each row has it.
  const rowMenu = ({ entry, holds }: DocRow): MenuEntry[] => {
    const between = MOVES_BETWEEN_SPACES.includes(entry.kind)
    // A folder has no address, and a dashboard has no permanent one yet.
    const link = entry.kind === 'folder' || entry.kind === 'dashboard' ? [] : [resourceItem.copyLink(entry.kind, entry.id)]
    const copy = between && resourceItem.copy(() => setOpen({ dialog: 'copy', entry }))
    if (!canEdit.has(entry.kind) && !(entry.kind === 'folder' && canFolder)) {
      // Someone who can only read it can still take a copy to their own space.
      return resourceMenu({ link, place: [copy, entry.restricted && !personal && resourceItem.access(() => setOpen({ dialog: 'access', entry }))] })
    }
    const insidePage = entry.kind === 'page' && byId.get(entry.parentId ?? '')?.kind === 'page'
    const inside = entry.kind === 'folder' ? newItems(entry.id) : []
    return resourceMenu({
      link,
      about: [...upkeepMenu(entry), ...(inside.length ? [{ heading: 'New in this folder' }, ...inside, { separator: true as const }] : []), entry.kind === 'folder' && resourceItem.rename(() => setOpen({ dialog: 'rename', entry }))],
      place: [
        copy,
        !insidePage && resourceItem.move(() => setOpen({ dialog: 'move', entry })),
        between && resourceItem.moveSpace(() => setOpen({ dialog: 'space', entry })),
        !personal && resourceItem.access(() => setOpen({ dialog: 'access', entry })),
      ],
      end: [
        entry.kind === 'folder' && {
          label: 'Remove folder',
          icon: 'trash' as const,
          danger: true,
          disabled: holds > 0,
          onSelect: () => {
            setRemoveError(null)
            setOpen({ dialog: 'remove', entry })
          },
        },
      ],
    })
  }

  const showsFreshness = experience.shows('page.freshness')
  const reports = entries.some((entry) => entry.report) || Boolean(list.data?.putAway.length)
  const loose = entries.filter((entry) => !entry.parentId && entry.kind !== 'folder').length

  const reveal = ({ entry, parents }: DocRow) => {
    if (!indexed) return toggle(entry.id)
    const next = new Set([...opened, ...(parents ?? []), entry.id])
    setOpened(next)
    writeOpened(projectId, next)
    browse()
    requestAnimationFrame(() => document.getElementById(`doc-${entry.id}`)?.focus())
  }

  const meta = ({ entry, holds, path }: DocRow) => {
    const parts = [label(entry.kind)]
    if (path) parts.push(path)
    if (entry.kind === 'folder') parts.push(holds ? countLabel(holds, 'thing') : 'Empty')
    else if (holds) parts.push(`${countLabel(holds, experience.word('page'))} inside`)
    if (entry.restrictedHere) parts.push('Only chosen people')
    else if (entry.restricted) parts.push('Limited by its folder')
    if (entry.report) parts.push('Report')
    if (entry.kind !== 'folder') parts.push(`changed ${formatRelative(entry.updatedAt)}`)
    if (showsFreshness && entry.outOfDate && !outOfDateChip(entry.outOfDate)) parts.push(OUT_OF_DATE[entry.outOfDate].row)
    return parts.join(' · ')
  }

  return (
    <div className="aw-page aw-docs">
      {personal ? (
        <PageHeader actions={actions} icon="user" title="My space">
          Only you can open what’s here. When something is ready for others, move it into a project.
        </PageHeader>
      ) : (
        <PageHeader actions={actions} icon="folder" title="Docs" />
      )}
      {entries.length || indexed ? (
        <div className="aw-docs__tools">
          <TextField aria-label="Find in Docs" type="search" placeholder="Find by title, folder or kind" prefix={<Icon name="search" />}
            value={find} onChange={(event) => browse(event.target.value, recent)} />
          <SegmentedControl label="Browse documents" options={[{ label: 'Folders', value: 'tree' }, { label: 'Recent', value: 'recent' }]}
            value={recent ? 'recent' : 'tree'} onChange={(value) => browse(find, value === 'recent')} />
        </div>
      ) : null}
      {list.isPending ? <ListSkeleton label="Loading docs" rows={4} /> : null}
      {list.isError ? <ErrorState error={list.error} onRetry={() => void list.refetch()} title="Docs didn’t load" /> : null}
      {list.isSuccess && indexed && !rows.length ? (
        <EmptyState icon="search" title={find ? 'No matching documents' : 'No recent documents'}
          action={<Button onClick={() => browse()}>Show all docs</Button>} />
      ) : list.isSuccess && rows.length === 0 ? (
        <EmptyState action={newButton} icon={personal ? 'user' : 'folder'} title="Nothing here yet">
          {personal ? `Start a ${experience.word('page')}, a sheet or a whiteboard here to work on it by yourself. Nobody else can open it until you move or copy it into a project.` : null}
          {personal ? null : <>Docs holds this project’s {experience.word('page', 'many')}, sheets, whiteboards, collections and dashboards together. Sort them into folders, and keep a folder or a single document to the people you choose.</>}
        </EmptyState>
      ) : null}
      {rows.length ? (
        <ul aria-label="Docs" className="aw-rows aw-rows--flat aw-docs__rows">
          {rows.map((row) => {
            const { entry, depth, holds } = row
            const href = docHref(projectId, entry)
            const menu = rowMenu(row)
            const chip = showsFreshness ? outOfDateChip(entry.outOfDate) : null
            return (
              <li className="aw-row aw-docs__row" key={entry.id} style={{ '--doc-depth': depth } as CSSProperties}>
                <span className="aw-docs__twist">
                  {holds && !indexed ? (
                    <IconButton
                      aria-expanded={row.open}
                      icon={row.open ? 'chevron-down' : 'chevron-right'}
                      label={row.open ? `Close ${entry.title}` : `Open ${entry.title}`}
                      onClick={() => toggle(entry.id)}
                      size="sm"
                      tooltip={false}
                    />
                  ) : null}
                </span>
                <span className="aw-row__lead aw-docs__kind">
                  <Icon name={kindIcon(entry.kind)} size={18} />
                </span>
                <div className="aw-row__main">
                  <div className="aw-row__title">
                    <span className="aw-row__titleline">
                      {href ? (
                        <Link to={href}>{entry.title}</Link>
                      ) : (
                        <Button id={`doc-${entry.id}`} aria-expanded={holds && !indexed ? row.open : undefined} className="aw-docs__folder" onClick={() => reveal(row)} size="sm" variant="ghost">
                          {entry.title}
                        </Button>
                      )}
                      {chip ? <StatusChip tone={chip.tone}>{chip.label}</StatusChip> : null}
                      {entry.restricted ? (
                        <span className="aw-docs__lock" title={entry.restrictedHere ? 'Only chosen people can see it' : 'Only the people its folder names can see it'}>
                          <Icon name="lock" size={14} />
                          <span className="aw-sr-only">Restricted</span>
                        </span>
                      ) : null}
                    </span>
                  </div>
                  <div className="aw-row__meta">{meta(row)}</div>
                </div>
                {menu.length ? (
                  <div className="aw-row__actions">
                    <Menu items={menu} label={`Actions for ${entry.title}`} placement="bottom-end" trigger={<IconButton icon="more" label={`Actions for ${entry.title}`} size="sm" tooltip={false} />} />
                  </div>
                ) : null}
              </li>
            )
          })}
        </ul>
      ) : null}
      {showsFreshness && !indexed && (reports || (loose >= LOOSE_MANY && canFolder)) ? (
        <div className="aw-docs__upkeep">
          {loose >= LOOSE_MANY && canFolder ? (
            <Button icon="folder" onClick={() => setOpen({ dialog: 'ask', title: 'Sort these docs', text: sortText(project.data.name, loose) })} size="sm" variant="ghost">
              {loose} documents aren’t in a folder. Ask an agent to sort them
            </Button>
          ) : null}
          {reports ? (
            <Button icon="archive" onClick={() => setOpen({ dialog: 'reports' })} size="sm" variant="ghost">
              {list.data?.putAway.length ? `${countLabel(list.data.putAway.length, 'report')} archived lately` : 'Archiving reports'}
            </Button>
          ) : null}
        </div>
      ) : null}
      {open?.dialog === 'ask' ? (
        <Suspense fallback={null}>
          <AskAgentDialog onClose={() => setOpen(null)} text={open.text} title={open.title} />
        </Suspense>
      ) : null}
      {open?.dialog === 'reports' && list.data ? (
        <Suspense fallback={null}>
          <ReportsDialog canManage={live && project.data.capabilities.manage} list={list.data} onClose={() => setOpen(null)} projectId={projectId} />
        </Suspense>
      ) : null}
      {open?.dialog === 'new' ? (
        <NewDocDialog
          entries={entries}
          folderId={open.folderId}
          kind={open.kind}
          noun={label(open.kind).toLowerCase()}
          onClose={() => setOpen(null)}
          onMade={(made) => {
            if (made.folderId) toggle(made.folderId, true)
            const href = made.kind === 'folder' ? null : docHref(projectId, { id: made.id, kind: made.kind })
            if (href) void navigate(href)
            else if (indexed) browse()
          }}
          projectId={projectId}
        />
      ) : null}
      {open?.dialog === 'bring' ? (
        <Suspense fallback={null}>
          <BringInDialog makes={bringsIn} onClose={() => setOpen(null)} spaceId={projectId} />
        </Suspense>
      ) : null}
      {open?.dialog === 'rename' ? <RenameFolderDialog folder={open.entry} onClose={() => setOpen(null)} /> : null}
      {open?.dialog === 'move' ? <MoveDocDialog entries={entries} entry={open.entry} onClose={() => setOpen(null)} /> : null}
      {open?.dialog === 'space' ? <MoveToSpaceDialog doc={open.entry} onClose={() => setOpen(null)} spaceId={projectId} /> : null}
      {open?.dialog === 'copy' ? <CopyDocDialog canCopyHere={canEdit.has(open.entry.kind)} doc={open.entry} onClose={() => setOpen(null)} spaceId={projectId} /> : null}
      {open?.dialog === 'access' ? <DocAccessDialog entry={open.entry} noun={label(open.entry.kind).toLowerCase()} onClose={() => setOpen(null)} projectId={projectId} /> : null}
      {open?.dialog === 'remove' ? (
        <ConfirmDialog
          busy={remove.isPending}
          confirmLabel="Remove folder"
          error={removeError}
          onClose={() => setOpen(null)}
          onConfirm={() => {
            setRemoveError(null)
            remove.mutate(
              { folderId: open.entry.id, remove: true },
              {
                onSuccess: () => setOpen(null),
                onError: (error) => setRemoveError(describeError(error).message),
              },
            )
          }}
          open
          title={`Remove “${open.entry.title}”?`}
        >
          The folder is empty, so nothing else is removed.
        </ConfirmDialog>
      ) : null}
    </div>
  )
}
