// The template library of a space (AWD-340): the built-in templates, the
// space's own, the workspace's and the person's, for pages, sheets,
// whiteboards and artifacts alike. A template is a thing of its kind kept in
// a library's space, so opening one opens the thing itself, with its own
// history; starting from one makes a copy that stays as made.
import { useQuery } from '@tanstack/react-query'
import { useMemo, useState } from 'react'
import { useNavigate, useParams, useSearchParams } from 'react-router-dom'

import type { TemplateEntry, TemplateLibrary } from '../api/generated/operations'
import { opQuery } from '../api/ops'
import { spaceHref } from '../app/href'
import { TEMPLATE_KEYS, type TemplateKey } from '../artifacts/templateForms'
import { NewArtifactDialog } from '../artifacts/NewArtifactDialog'
import { useProjectExperience } from '../experience/layout'
import { ProjectPageError, ProjectPageLoading } from '../projects/ProjectPageStates'
import { useProject } from '../projects/hooks'
import { useShellPage } from '../shell/shellStore'
import { Button, ButtonLink, EmptyState, ErrorState, Icon, ListSkeleton, PageHeader, SegmentedControl, TextField, formatRelative } from '../ui'
import { KIND_WORDS, LIBRARY_ORDER, TEMPLATE_KINDS, libraryHeading, matchesWords, templateAbout, templateTitle, type TemplateKind } from './model'
import { TemplatePreviewDialog } from './TemplatePreviewDialog'
import { UseTemplateDialog } from './UseTemplateDialog'
import './templates.css'

type Shown = 'all' | TemplateKind

const isShown = (value: string | null): value is TemplateKind => TEMPLATE_KINDS.includes(value as TemplateKind)

/** A built-in artifact template the web has a form for; the others are filled by `artifact_create`. */
const formKey = (entry: TemplateEntry): TemplateKey | null =>
  entry.startWith === 'artifact_create' && (TEMPLATE_KEYS as readonly string[]).includes(entry.id) ? (entry.id as TemplateKey) : null

export default function TemplatesPage() {
  const { projectId = '' } = useParams()
  const project = useProject(projectId)
  const experience = useProjectExperience(projectId)
  const listed = useQuery({ ...opQuery('thing_template_list', { spaceId: projectId }), enabled: Boolean(projectId) })
  const navigate = useNavigate()
  const [params, setParams] = useSearchParams()
  const kind = params.get('kind')
  const shown: Shown = isShown(kind) ? kind : 'all'
  const find = params.get('find') ?? ''
  const [using, setUsing] = useState<TemplateEntry | null>(null)
  const [previewing, setPreviewing] = useState<TemplateEntry | null>(null)
  useShellPage({ project: project.data })

  const browse = (change: { kind?: Shown; find?: string }) => {
    const next = new URLSearchParams(params)
    const nextKind = change.kind ?? shown
    const nextFind = change.find ?? find
    if (nextKind === 'all') next.delete('kind')
    else next.set('kind', nextKind)
    if (nextFind) next.set('find', nextFind)
    else next.delete('find')
    setParams(next, { replace: true })
  }

  const all = useMemo(() => listed.data?.templates ?? [], [listed.data])
  const kinds = TEMPLATE_KINDS.filter((candidate) => all.some((entry) => entry.kind === candidate))
  const groups = useMemo(() => {
    const matching = all.filter((entry) => (shown === 'all' || entry.kind === shown) && matchesWords(entry, find))
    return LIBRARY_ORDER.map((library) => ({ library, entries: matching.filter((entry) => entry.library === library) })).filter((group) => group.entries.length > 0)
  }, [all, find, shown])

  if (project.isPending) return <ProjectPageLoading label="Loading templates" />
  if (project.isError) return <ProjectPageError error={project.error} onRetry={() => void project.refetch()} />
  if (!experience.shows('workspace.templates')) {
    return (
      <div className="aw-page">
        <EmptyState action={<ButtonLink to={spaceHref(projectId, '/docs')}>Go to Docs</ButtonLink>} icon="copy" title="Templates aren’t part of this layout">
          This space’s layout leaves the template library out. Its settings can bring it back.
        </EmptyState>
      </div>
    )
  }

  const start = (entry: TemplateEntry) => {
    setPreviewing(null)
    setUsing(entry)
  }
  const heading = (library: TemplateLibrary, entries: TemplateEntry[]) =>
    library === 'space' ? (project.data.kind === 'personal' ? 'Yours' : project.data.name) : libraryHeading(library, entries[0]?.spaceName)
  const usingForm = using ? formKey(using) : null

  return (
    <>
      <div className="aw-page aw-templates">
        <PageHeader icon="copy" title="Templates">
          Start a page, sheet, whiteboard or artifact from one that is already laid out. Save your own from any of them with “Save as template” in its menu.
        </PageHeader>
        <div className="aw-templates__tools">
          <TextField compact aria-label="Find a template" onChange={(event) => browse({ find: event.target.value })} placeholder="Find by name or what it is for" prefix={<Icon name="search" />} type="search" value={find} />
          {kinds.length > 1 ? (
            <SegmentedControl<Shown>
              label="Kind of template"
              onChange={(value) => browse({ kind: value })}
              options={[{ value: 'all', label: 'All' }, ...kinds.map((candidate) => ({ value: candidate, label: candidate === 'page' ? experience.label('page', 'many') : KIND_WORDS[candidate].many }))]}
              value={shown}
            />
          ) : null}
        </div>
        {listed.isPending ? <ListSkeleton label="Loading templates" rows={4} /> : null}
        {listed.isError ? <ErrorState error={listed.error} onRetry={() => void listed.refetch()} title="Templates didn’t load" /> : null}
        {listed.isSuccess && groups.length === 0 ? (
          <EmptyState icon="copy" title={find || shown !== 'all' ? 'No template matches' : 'No templates here yet'}>
            {find || shown !== 'all'
              ? 'Try other words, or show every kind.'
              : 'Open a page, sheet, whiteboard or artifact that is laid out the way you want and choose “Save as template” in its menu.'}
          </EmptyState>
        ) : null}
        {groups.map((group) => (
          <section aria-label={`${heading(group.library, group.entries)} templates`} className="aw-templates__library" key={group.library}>
            <h2 className="aw-templates__heading">{heading(group.library, group.entries)}</h2>
            <ul className="aw-templates__grid">
              {group.entries.map((entry) => {
                const words = KIND_WORDS[entry.kind]
                const title = templateTitle(entry.title)
                const fillable = entry.startWith !== 'artifact_create' || formKey(entry) !== null
                return (
                  <li className="aw-template" key={`${entry.kind}:${entry.id}`}>
                    <div className="aw-template__top">
                      <Icon name={words.icon} size={18} />
                      <span className="aw-template__kind">{entry.kind === 'page' ? experience.label('page') : words.label}</span>
                    </div>
                    <h3 className="aw-template__title">{title}</h3>
                    {entry.summary ? <p className="aw-template__summary">{templateAbout(entry)}</p> : null}
                    {/* The heading over them already says which are built in. */}
                    {entry.library === 'built_in' ? null : (
                      <p className="aw-template__meta">
                        Version {entry.version}
                        {entry.updatedAt ? ` · changed ${formatRelative(entry.updatedAt)}` : ''}
                      </p>
                    )}
                    {!entry.usable && entry.whyNot ? <p className="aw-template__why">{entry.whyNot}</p> : null}
                    {entry.usable && !fillable ? <p className="aw-template__why">Filled with inputs by an agent or a connected app.</p> : null}
                    <div className="aw-template__actions">
                      {entry.usable && fillable ? (
                        <Button aria-label={`Use ${title}`} onClick={() => start(entry)} size="sm">
                          Use
                        </Button>
                      ) : null}
                      <Button aria-label={`Preview ${title}`} onClick={() => setPreviewing(entry)} size="sm" variant="ghost">
                        Preview
                      </Button>
                    </div>
                  </li>
                )
              })}
            </ul>
          </section>
        ))}
      </div>
      {previewing ? (
        <TemplatePreviewDialog
          entry={previewing}
          onClose={() => setPreviewing(null)}
          onUse={previewing.usable && (previewing.startWith !== 'artifact_create' || formKey(previewing) !== null) ? () => start(previewing) : undefined}
          pageNoun={experience.label('page')}
        />
      ) : null}
      {using && usingForm ? (
        <NewArtifactDialog
          initialKey={usingForm}
          onClose={() => setUsing(null)}
          onCreated={(artifact) => void navigate(spaceHref(projectId, `/artifacts/${encodeURIComponent(artifact.id)}`))}
          spaceId={projectId}
        />
      ) : null}
      {using && !usingForm ? <UseTemplateDialog entry={using} onClose={() => setUsing(null)} spaceId={projectId} /> : null}
    </>
  )
}
