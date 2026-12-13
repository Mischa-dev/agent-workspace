import { useQuery } from '@tanstack/react-query'
import { Navigate, useNavigate } from 'react-router-dom'

import { isUnavailable } from '../api/errors'
import { useWorkspaceId } from '../app/workspace'
import { useProjectExperience } from '../experience/layout'
import { moduleOfPath } from '../modules/pageOwners'
import { thingQuery } from '../modules/references/thingQuery'
import { ThingDetail } from '../pieces/ThingDetail'
import { useProject } from '../projects/hooks'
import { DocumentSkeleton, ErrorState } from '../ui'
import { TaskDetail } from '../work-items/TaskDetail'
import { workItemHref } from '../work-items/links'
import { useTaskByKey } from '../work-items/useTaskByKey'
import type { TaskTarget } from './inspectTask'
import '../work-items/work.css'

type Props = { target: TaskTarget; onClose: () => void }

/** Resolve keys and permanent addresses the way their pages do. The page handles ambiguity and workspace switches. */
export default function LinkedTask({ target, onClose }: Props) {
  if (target.kind === 'key') return <ByKey onClose={onClose} target={target} />
  if (!target.projectId) return <Permanent onClose={onClose} target={target} />
  return <InSpace id={target.id} onClose={onClose} path={target.path} projectId={target.projectId} />
}

function Waiting({ onClose }: Pick<Props, 'onClose'>) {
  return (
    <ThingDetail busy label="Opening task" onClose={onClose}>
      <DocumentSkeleton label="Opening task" paragraphs={2} />
    </ThingDetail>
  )
}

function ByKey({ onClose, target }: { onClose: () => void; target: Extract<TaskTarget, { kind: 'key' }> }) {
  const { loading, lookup, project } = useTaskByKey(target.key)
  if (loading) return <Waiting onClose={onClose} />
  if (!project || !lookup.data || isUnavailable(lookup.error)) return <Navigate replace to={target.path} />
  return <InSpace id={lookup.data.id} onClose={onClose} path={target.path} projectId={project.id} />
}

function Permanent({ onClose, target }: { onClose: () => void; target: Extract<TaskTarget, { kind: 'task' }> }) {
  const query = useQuery(thingQuery('task', target.id))
  if (query.isPending) return <Waiting onClose={onClose} />
  const thing = query.data?.thing
  const projectId = thing?.spaceId ?? thing?.projectId
  if (!projectId || isUnavailable(query.error)) return <Navigate replace to={target.path} />
  return <InSpace id={target.id} onClose={onClose} path={target.path} projectId={projectId} />
}

function InSpace({ id, onClose, path, projectId }: { id: string; onClose: () => void; path: string; projectId: string }) {
  const navigate = useNavigate()
  const workspace = useWorkspaceId()
  const project = useProject(projectId)
  const experience = useProjectExperience(projectId)
  const owner = moduleOfPath(workItemHref(projectId, id))
  if (experience.modules === 'loading' || project.isPending) return <Waiting onClose={onClose} />
  if (!experience.shows('talk.task_preview') || !owner || !experience.moduleOn(owner)) return <Navigate replace to={path} />
  if (project.isError) {
    return (
      <ThingDetail label={experience.label('task')} onClose={onClose}>
        <ErrorState error={project.error} onRetry={() => void project.refetch()} title={`This ${experience.word('task')} didn’t open`} />
      </ThingDetail>
    )
  }
  if (project.data.organizationId !== workspace) return <Navigate replace to={path} />

  return (
    <TaskDetail
      layout="panel"
      onClose={onClose}
      onOpenTask={(next) => navigate(next.href, { replace: true })}
      projectArchived={Boolean(project.data.archivedAt)}
      projectId={projectId}
      replaceOnExpand
      taskId={id}
    />
  )
}
