import { useQuery, useQueryClient } from '@tanstack/react-query'
import { Columns2 } from 'lucide-react'
import { lazy, Suspense, useState } from 'react'
import { Navigate, useNavigate, useParams, useSearchParams } from 'react-router-dom'

import type { ArtifactGetOutput, ArtifactRetention } from '../api/generated/operations'
import { callOp, invalidateOps, opQuery } from '../api/ops'
import { can as projectCan } from '../auth/can'
import { spaceHref } from '../app/href'
import { toastError } from '../app/toastError'
import { useProjectExperience } from '../experience/layout'
import { resourceItem, resourceMenu } from '../pieces/resourceActions'
import { TemplateBanner } from '../templates/TemplateBanner'
import { ProjectPageError, ProjectPageLoading } from '../projects/ProjectPageStates'
import { useProject } from '../projects/hooks'
import { audienceLine } from '../projects/moveBetween'
import { useShellPage } from '../shell/shellStore'
import { Banner, Button, IconButton, Menu, PageHeader, SegmentedControl, SelectField, formatRelative, showToast, type MenuEntry } from '../ui'
import { MoveArtifactDialog, RenameArtifactDialog } from './ArtifactDialogs'
import { ArtifactFrame, type Device } from './ArtifactFrame'
import { ArtifactResponses } from './ArtifactResponses'
import { ArtifactSource } from './ArtifactSource'
import { compareHref } from './compare'
import { ComparePicker } from './ComparePicker'
import { dependencyProblem, frameState, lifeLine, madeLine, sourceLine } from './model'
import { SourceMoved } from './SourceMoved'

const ShareDialog = lazy(() => import('../sharing/ShareDialog').then((module) => ({ default: module.ShareDialog })))
const CodeLinksDialog = lazy(() => import('../repositories/CodeLinks').then((module) => ({ default: module.CodeLinksDialog })))
const PublishArtifactDialog = lazy(() => import('./PublishArtifactDialog').then((module) => ({ default: module.PublishArtifactDialog })))
const SaveAsTemplateDialog = lazy(() => import('../templates/SaveAsTemplateDialog').then((module) => ({ default: module.SaveAsTemplateDialog })))

type Tab = 'view' | 'source' | 'responses'
type Asking = 'rename' | 'move' | 'copy' | 'share' | 'template' | 'code' | 'publish' | 'compare' | null

const READS = ['artifact_get', 'artifact_list', 'artifact_history'] as const

/** One artifact: its design in a frame, its source and saved designs, and what it collected. */
export function ArtifactPage() {
  const { projectId = '', artifactId = '' } = useParams()
  const project = useProject(projectId)
  // The design on screen is in the address (?design=3), so a link to one
  // design keeps showing that one; without it, the current design.
  const [search, setSearch] = useSearchParams()
  const named = Number(search.get('design'))
  const chosen = Number.isInteger(named) && named > 0 ? named : null
  const setChosen = (design: number | null) =>
    setSearch(
      (before) => {
        const next = new URLSearchParams(before)
        if (design === null) next.delete('design')
        else next.set('design', String(design))
        return next
      },
      { replace: true },
    )
  const detail = useQuery({ ...opQuery('artifact_get', { artifactId, revision: chosen }), enabled: Boolean(artifactId) })
  const history = useQuery({ ...opQuery('artifact_history', { artifactId }), enabled: Boolean(artifactId) })
  // A design that no longer asks for responses still holds what earlier ones
  // were sent: whoever reads responses keeps the way to them.
  const asksNow = Boolean(detail.data?.artifact.manifest.responses?.length || detail.data?.artifact.manifest.polls?.length)
  const held = useQuery({
    ...opQuery('artifact_response_list', { artifactId, limit: 1 }),
    enabled: Boolean(artifactId) && detail.data?.can.responses === true && !asksNow,
  })
  const holdsEarlier = Object.values(held.data?.counts ?? {}).some((count) => count > 0)
  const [tab, setTab] = useState<Tab>('view')
  const [device, setDevice] = useState<Device>('fit')
  const [asking, setAsking] = useState<Asking>(null)
  const experience = useProjectExperience(projectId)
  const [busy, setBusy] = useState(false)
  const client = useQueryClient()
  const navigate = useNavigate()
  useShellPage({ project: project.data })

  // The artifact is read by its id, so an address kept from before it moved
  // (out of someone's own space, say) leads to where it is now, even for a
  // reader who can't open the space it left, and keeps the design it names.
  const now = detail.data?.artifact.spaceId
  if (now && now !== projectId) {
    return <Navigate replace to={{ pathname: spaceHref(now, `/artifacts/${encodeURIComponent(artifactId)}`), search: search.toString() }} />
  }
  if (project.isPending || detail.isPending) return <ProjectPageLoading label="Loading the artifact" />
  if (project.isError) return <ProjectPageError error={project.error} onRetry={() => void project.refetch()} />
  if (detail.isError) return <ProjectPageError error={detail.error} onRetry={() => void detail.refetch()} />

  const { artifact, audience, can, dependencies } = detail.data
  const placed = experience.shows('area.code') ? (detail.data.pullRequests ?? []) : []
  const current = history.data?.revisions.find((revision) => revision.current)?.revision ?? artifact.revision
  const shownRevision = chosen ?? artifact.revision
  const older = shownRevision !== current
  const archived = Boolean(artifact.archivedAt)
  const collects = Boolean(artifact.manifest.responses?.length || artifact.manifest.polls?.length)
  const problems = dependencies.map(dependencyProblem).filter((problem): problem is string => Boolean(problem))

  const run = async (failed: string, change: () => Promise<unknown>, done?: string) => {
    setBusy(true)
    try {
      await change()
      await invalidateOps(client, [...READS])
      if (done) showToast({ tone: 'success', title: done })
    } catch (error) {
      toastError(failed, error)
    } finally {
      setBusy(false)
    }
  }
  const retain = (retention: ArtifactRetention, done: string) =>
    run(`${artifact.title} wasn’t changed`, () => callOp('artifact_update', { artifactId, retention }), done)
  const copyDesignLink = async (design: number) => {
    try {
      const address = new URL(spaceHref(projectId, `/artifacts/${encodeURIComponent(artifactId)}`), window.location.origin)
      address.searchParams.set('design', String(design))
      await navigator.clipboard.writeText(address.toString())
      showToast({ tone: 'success', title: `Link to design ${design} copied`, description: 'It keeps showing this design, in a page too.' })
    } catch (error) {
      toastError('The link wasn’t copied', error)
    }
  }
  const bringBack = () =>
    run(
      'That design wasn’t brought back',
      async () => {
        await callOp('artifact_update', { artifactId, expectedRevision: current, restoreRevision: shownRevision })
        setChosen(null)
      },
      `Design ${shownRevision} is current again`,
    )

  const isTemplate = Boolean(artifact.isTemplate)
  // The shared set (AWD-340). An artifact's link follows the newest design; the second one stays on the design on screen.
  const menu: MenuEntry[] = resourceMenu({
    link: [
      resourceItem.copyLink('artifact', artifactId),
      artifact.revisionCount > 1 && { label: `Copy link to design ${shownRevision}`, icon: 'link' as const, onSelect: () => void copyDesignLink(shownRevision) },
    ],
    about: [
      !archived && { label: 'Compare with…', icon: Columns2, onSelect: () => setAsking('compare') },
      can.edit && !archived && resourceItem.rename(() => setAsking('rename')),
      can.edit &&
        !archived &&
        (artifact.retention === 'pinned'
          ? { label: 'Unpin', icon: 'star' as const, onSelect: () => void retain('kept', `${artifact.title} unpinned`) }
          : { label: 'Pin in this space', icon: 'star' as const, onSelect: () => void retain('pinned', `${artifact.title} pinned`) }),
      !isTemplate && experience.shows('area.code') && resourceItem.code(() => setAsking('code')),
    ],
    place: [
      // A temporary artifact expires, so it is kept before it is shared.
      can.publish && !archived && !isTemplate && artifact.retention !== 'scratch' && resourceItem.share(() => setAsking('share')),
      can.edit &&
        !archived &&
        !isTemplate &&
        projectCan(project.data, 'code.publish') &&
        experience.shows('area.code') && { label: 'Put on a pull request', icon: 'pull-request' as const, onSelect: () => setAsking('publish') },
      can.edit && resourceItem.copy(() => setAsking('copy')),
      !archived && !isTemplate && experience.shows('workspace.templates') && resourceItem.template(() => setAsking('template')),
      can.edit && !archived && resourceItem.moveSpace(() => setAsking('move')),
    ],
    end: [
      can.edit &&
        !archived &&
        resourceItem.archive(() => void run(`${artifact.title} wasn’t archived`, () => callOp('artifact_archive', { artifactId }), `${artifact.title} archived`)),
    ],
  })

  const shownDesign = history.data?.revisions.find((revision) => revision.revision === shownRevision)
  const facts = [
    lifeLine(artifact),
    history.data && history.data.revisions.length > 1 ? `Design ${shownRevision} of ${history.data.revisions.length}` : null,
    madeLine(artifact),
    sourceLine(shownDesign),
    audienceLine(audience),
  ].filter(Boolean)

  return (
    <>
      <div className="aw-page aw-page--full aw-artifact">
        <PageHeader
          actions={
            <>
              {archived && can.edit ? (
                <Button
                  disabled={busy}
                  onClick={() => void run(`${artifact.title} wasn’t restored`, () => callOp('artifact_restore', { artifactId }), `${artifact.title} restored`)}
                  variant="primary"
                >
                  Restore
                </Button>
              ) : null}
              {!archived && can.edit && artifact.retention === 'scratch' ? (
                <Button disabled={busy} onClick={() => void retain('kept', `${artifact.title} kept`)} variant="primary">
                  Keep
                </Button>
              ) : null}
              <Menu items={menu} label={`Actions for ${artifact.title}`} placement="bottom-end" trigger={<IconButton icon="more" label="More actions" />} />
            </>
          }
          icon="artifact"
          title={artifact.title}
        >
          {facts.join(' · ')}
        </PageHeader>
        {artifact.summary ? <p className="aw-artifact__summary">{artifact.summary}</p> : null}
        {placed.length ? (
          <p className="aw-artifact__note">
            On{' '}
            {placed.map((pull, index) => (
              <span key={pull.url}>
                {index ? ', ' : ''}
                <a href={pull.url} rel="noreferrer" target="_blank">
                  {pull.repository}#{pull.number}
                </a>
                {pull.revision === current ? '' : ` (design ${pull.revision})`}
              </span>
            ))}
          </p>
        ) : null}
        {isTemplate && !archived ? <TemplateBanner noun="artifact" spaceId={projectId} /> : null}
        {!archived && artifact.retention === 'scratch' && collects ? (
          <Banner tone="info">A temporary artifact doesn’t take votes or responses, because it expires. Keep it to start collecting.</Banner>
        ) : null}
        {problems.map((problem) => (
          <Banner key={problem} tone="warning">
            {problem}
          </Banner>
        ))}
        {shownDesign?.sourceCommit && !isTemplate && experience.shows('area.code') ? <SourceMoved artifactId={artifact.id} commit={shownDesign.sourceCommit} /> : null}
        {older ? (
          <Banner
            action={
              <>
                {can.edit && !archived ? (
                  <Button disabled={busy} onClick={() => void bringBack()} size="sm">
                    Make it current
                  </Button>
                ) : null}
                <Button onClick={() => setChosen(null)} size="sm" variant="ghost">
                  Show the current design
                </Button>
              </>
            }
            tone="info"
          >
            This is design {shownRevision}, saved {formatRelative(history.data?.revisions.find((revision) => revision.revision === shownRevision)?.createdAt)}. The
            current one is design {current}.
          </Banner>
        ) : null}
        <div className="aw-artifact__bar">
          <SegmentedControl<Tab>
            label="What to show"
            onChange={setTab}
            options={[
              { value: 'view', label: 'Preview' },
              { value: 'source', label: 'Source' },
              ...(can.responses && (collects || holdsEarlier) ? [{ value: 'responses' as const, label: 'Responses' }] : []),
            ]}
            value={tab}
          />
          {tab === 'view' && !archived ? (
            <div className="aw-artifact__sizes">
              <SegmentedControl<Device>
                label="Preview size"
                onChange={setDevice}
                options={[
                  { value: 'fit', label: 'Fit' },
                  { value: 'tablet', label: 'Tablet' },
                  { value: 'phone', label: 'Phone' },
                ]}
                value={device}
              />
            </div>
          ) : null}
          {history.data && history.data.revisions.length > 1 ? (
            <SelectField
              aria-label="Design"
              className="aw-artifact__designs"
              compact
              onChange={(event) => {
                const picked = Number(event.target.value)
                setChosen(picked === current ? null : picked)
              }}
              value={shownRevision}
            >
              {history.data.revisions.map((revision) => (
                <option key={revision.revision} value={revision.revision}>
                  {`Design ${revision.revision}${revision.current ? ' (current)' : ''} · ${revision.createdByName} · ${formatRelative(revision.createdAt)}${
                    revision.note ? ` · ${revision.note}` : ''
                  }`}
                </option>
              ))}
            </SelectField>
          ) : null}
        </div>
        {tab === 'view' ? (
          <ArtifactFrame
            artifactId={artifactId}
            dependencies={dependencies}
            device={device}
            key={`${shownRevision}:${frameState(artifact)}`}
            revision={shownRevision}
            state={frameState(artifact)}
            title={artifact.title}
          />
        ) : null}
        {tab === 'source' ? <ArtifactSource artifactId={artifactId} current={current} revision={shownRevision} revisions={history.data?.revisions ?? []} /> : null}
        {tab === 'responses' ? <ArtifactResponses artifact={artifact} /> : null}
      </div>
      {asking === 'rename' ? <RenameArtifactDialog artifact={artifact} onClose={() => setAsking(null)} /> : null}
      {asking === 'compare' ? (
        <ComparePicker
          beside={{ artifactId, design: chosen }}
          onClose={() => setAsking(null)}
          onPick={(picked) => void navigate(compareHref(projectId, { left: { artifactId, design: chosen }, right: picked }))}
          spaceId={projectId}
        />
      ) : null}
      {asking === 'code' ? (
        <Suspense fallback={null}>
          <CodeLinksDialog canEdit={can.edit && !archived} onClose={() => setAsking(null)} thing={{ kind: 'artifact', id: artifact.id, title: artifact.title }} />
        </Suspense>
      ) : null}
      {asking === 'template' ? (
        <Suspense fallback={null}>
          <SaveAsTemplateDialog onClose={() => setAsking(null)} spaceId={projectId} thing={{ kind: 'artifact', id: artifact.id, title: artifact.title }} />
        </Suspense>
      ) : null}
      {asking === 'publish' ? (
        <Suspense fallback={null}>
          <PublishArtifactDialog
            address={placed[0] ? placed[0].url.replace(/\/artifacts\/\d+$/, '') : undefined}
            artifact={artifact}
            onClose={() => setAsking(null)}
            revision={shownRevision}
          />
        </Suspense>
      ) : null}
      {asking === 'share' ? (
        <Suspense fallback={null}>
          <ShareDialog onClose={() => setAsking(null)} thing={{ kind: 'artifact', id: artifact.id, title: artifact.title }} />
        </Suspense>
      ) : null}
      {asking === 'move' || asking === 'copy' ? (
        <MoveArtifactDialog
          artifact={artifact}
          audience={audience}
          copy={asking === 'copy'}
          onClose={() => setAsking(null)}
          onDone={(moved: ArtifactGetOutput['artifact']) => void navigate(spaceHref(moved.spaceId, `/artifacts/${encodeURIComponent(moved.id)}`))}
        />
      ) : null}
    </>
  )
}
