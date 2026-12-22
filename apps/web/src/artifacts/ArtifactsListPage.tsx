import { useQuery, useQueryClient } from '@tanstack/react-query'
import { useState } from 'react'
import { Link, useNavigate, useParams } from 'react-router-dom'

import type { ArtifactView } from '../api/generated/operations'
import { callOp, invalidateOps, opQuery } from '../api/ops'
import { spaceHref } from '../app/href'
import { toastError } from '../app/toastError'
import { ProjectPageError, ProjectPageLoading } from '../projects/ProjectPageStates'
import { useProject } from '../projects/hooks'
import { useShellPage } from '../shell/shellStore'
import { Banner, Button, EmptyState, ErrorState, Icon, ListSkeleton, PageHeader, Row, RowList, SegmentedControl, countLabel, formatRelative, showToast } from '../ui'
import { lifeLine } from './model'
import { NewArtifactDialog } from './NewArtifactDialog'

type Shown = 'open' | 'archived'

/** A space's artifacts: what was made there, how long each lasts and who made it. */
export function ArtifactsListPage() {
  const { projectId = '' } = useParams()
  const project = useProject(projectId)
  const [shown, setShown] = useState<Shown>('open')
  const [creating, setCreating] = useState(false)
  const listed = useQuery({ ...opQuery('artifact_list', { spaceId: projectId, archived: shown === 'archived' }), enabled: Boolean(projectId) })
  const client = useQueryClient()
  const navigate = useNavigate()
  useShellPage({ project: project.data })

  if (project.isPending) return <ProjectPageLoading label="Loading artifacts" />
  if (project.isError) return <ProjectPageError error={project.error} onRetry={() => void project.refetch()} />

  const canEdit = Boolean(listed.data?.canEdit) && !project.data.archivedAt
  const artifacts = listed.data?.artifacts ?? []
  const href = (id: string) => spaceHref(projectId, `/artifacts/${encodeURIComponent(id)}`)
  const restore = async (artifact: ArtifactView) => {
    try {
      await callOp('artifact_restore', { artifactId: artifact.id })
      await invalidateOps(client, ['artifact_list'])
      showToast({ tone: 'success', title: `${artifact.title} restored` })
    } catch (error) {
      toastError(`${artifact.title} wasn’t restored`, error)
    }
  }
  const newButton = (variant?: 'primary') =>
    canEdit ? (
      <Button icon="plus" onClick={() => setCreating(true)} variant={variant}>
        New artifact
      </Button>
    ) : null

  return (
    <>
      <div className="aw-page aw-artifacts">
        <PageHeader actions={newButton('primary')} icon="artifact" title="Artifacts" />
        <SegmentedControl<Shown>
          label="Artifacts to show"
          onChange={setShown}
          options={[
            { value: 'open', label: 'Open' },
            { value: 'archived', label: 'Archived' },
          ]}
          value={shown}
        />
        {listed.data && !listed.data.viewerAvailable ? (
          <Banner tone="warning">
            This server can’t show artifacts yet: they are shown from a separate content address, and none is set. They can still be made, read and revised.
          </Banner>
        ) : null}
        {listed.isPending ? <ListSkeleton label="Loading artifacts" rows={3} /> : null}
        {listed.isError ? <ErrorState error={listed.error} onRetry={() => void listed.refetch()} title="Artifacts didn’t load" /> : null}
        {listed.isSuccess && artifacts.length === 0 ? (
          <EmptyState action={shown === 'archived' ? undefined : newButton()} icon="artifact" title={shown === 'archived' ? 'No archived artifacts' : 'No artifacts yet'}>
            {shown === 'archived'
              ? 'An archived artifact can be restored for a while before it is removed.'
              : 'An artifact is a small interactive page: design options to compare, a calculator over a sheet’s numbers, a poll or a form. People and agents make them here, and each saved design is kept.'}
          </EmptyState>
        ) : null}
        {artifacts.length ? (
          <RowList label="Artifacts">
            {artifacts.map((artifact) => (
              <Row
                actions={
                  artifact.archivedAt && canEdit ? (
                    <Button onClick={() => void restore(artifact)} size="sm" variant="ghost">
                      Restore
                    </Button>
                  ) : null
                }
                key={artifact.id}
                leading={<Icon name={artifact.retention === 'pinned' && !artifact.archivedAt ? 'star' : 'artifact'} size={18} />}
                meta={[
                  lifeLine(artifact),
                  artifact.revisionCount > 1 ? countLabel(artifact.revisionCount, 'design') : null,
                  `by ${artifact.createdByName}`,
                  `changed ${formatRelative(artifact.updatedAt)}`,
                ]
                  .filter(Boolean)
                  .join(' · ')}
                title={<Link to={href(artifact.id)}>{artifact.title}</Link>}
              />
            ))}
          </RowList>
        ) : null}
      </div>
      {creating ? <NewArtifactDialog onClose={() => setCreating(false)} onCreated={(artifact) => void navigate(href(artifact.id))} spaceId={projectId} /> : null}
    </>
  )
}
