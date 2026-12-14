import { useCallback, useRef, type MouseEvent } from 'react'
import { useQuery } from '@tanstack/react-query'
import { Link, useSearchParams } from 'react-router-dom'

import { useAuthenticatedSession } from '../auth/session'
import { useHomeExperience, useProjectExperience } from '../experience/layout'
import { useShellPage } from '../shell/shellStore'
import { useWorkspaceProjects } from '../projects/hooks'
import { ButtonLink, EmptyState, ErrorState, ListSkeleton, PageHeader, Section, StatusChip, actorKind, countLabel } from '../ui'
import { useListKeys } from '../ui/listKeys'
import { LIST_PIECE_TITLE, ListPiece, ListPieceTitle } from '../pieces/ListPiece'
import { workItemHref, workItemsHref } from '../work-items/links'
import { useOpenAsYouGo } from '../work-items/shortcutKeys'
import { TaskPanel } from '../work-items/TaskPanel'
import { UpdateLine } from '../work-items/UpdateLine'
import { PriorityIcon, StatusIcon } from '../work-items/WorkItemIcons'
import type { WorkItemPriority } from '../work-items/types'
import { getMyWork, viewKeys, type MyWorkSection, type MyWorkTask, type MyWorkUpdate } from './api'
import { dayLabel } from './dates'
import './views.css'

/** Where "And N more" goes: each project's task list, filtered to that section. */
type MoreFilter = (actorId: string) => Record<string, string>

type TaskPlace = { id: string; projectId: string }
type OpenTask = (task: TaskPlace, event: MouseEvent<HTMLAnchorElement>) => void

/**
 * Everything that's yours across every project: assigned to you, claimed by
 * you or your agents, and waiting for your review.
 */
export function MyWorkPage() {
  const session = useAuthenticatedSession()
  const work = useQuery({ queryKey: viewKeys.myWork, queryFn: getMyWork, refetchInterval: 60_000 })
  const { query: projects, projects: here } = useWorkspaceProjects()
  const firstProject = here[0]
  const empty = work.data && !work.data.assigned.total && !work.data.claimed.total && !work.data.review.total
  const actorId = session.user.actorId

  // A task opens in the side panel, and the panel is in the address.
  const [params, setParams] = useSearchParams()
  const openTaskId = params.get('task')
  const openProjectId = params.get('project')
  const shown = openTaskId && openProjectId ? { id: openTaskId, projectId: openProjectId } : null
  const showTask = useCallback(
    (task: TaskPlace) => {
      const next = new URLSearchParams(params)
      next.set('task', task.id)
      next.set('project', task.projectId)
      setParams(next, { replace: Boolean(openTaskId) })
    },
    [openTaskId, params, setParams],
  )
  const closeTask = useCallback(() => {
    const next = new URLSearchParams(params)
    next.delete('task')
    next.delete('project')
    setParams(next)
  }, [params, setParams])

  // Down and Up (or J and K) walk the tasks and the panel follows; Escape closes it.
  const pageRef = useRef<HTMLDivElement>(null)
  const following = useOpenAsYouGo((task: TaskPlace) => {
    if (task.id !== openTaskId) showTask(task)
  })
  useListKeys(pageRef, LIST_PIECE_TITLE, {
    onMove: (element) => {
      const { projectId, taskId } = element.dataset
      if (taskId && projectId) following.follow({ id: taskId, projectId })
    },
    onEscape: () => {
      following.cancel()
      if (!shown) return false
      closeTask()
      return true
    },
  })
  const openTask: OpenTask = (task, event) => {
    if (event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return
    event.preventDefault()
    following.cancel()
    showTask(task)
  }
  const panel = shown ? (
    <TaskPanel
      onClose={closeTask}
      onOpenTask={(task) => showTask(task)}
      projectArchived={Boolean(projects.data?.projects.find((project) => project.id === shown.projectId)?.archivedAt)}
      projectId={shown.projectId}
      taskId={shown.id}
    />
  ) : undefined

  useShellPage({ context: panel, contextKey: shown?.id, home: true, mainClassName: 'aw-main--page', onContextDismiss: closeTask })

  return (
    <>
      <div className="aw-page aw-mywork" ref={pageRef}>
        <PageHeader icon="checklist" title="My work" />
        {work.isPending ? <ListSkeleton label="Loading your work" rows={6} /> : null}
        {work.isError ? <ErrorState error={work.error} onRetry={() => void work.refetch()} title="Your work didn’t load" /> : null}
        {empty ? (
          <EmptyState
            action={firstProject ? <ButtonLink to={workItemsHref(firstProject.id)}>Open {firstProject.name} tasks</ButtonLink> : undefined}
            icon="circle-check"
            title="Nothing on your plate"
          >
            Tasks assigned to you, claimed by your agents or waiting for your review show up here.
          </EmptyState>
        ) : null}
        {work.data?.updates?.length ? <UpdatesSection updates={work.data.updates} /> : null}
        {work.data && !empty ? (
          <>
            <TaskSection
              actorId={actorId}
              empty="Nothing is assigned to you."
              id="my-work-assigned"
              onOpen={openTask}
              openTaskId={shown?.id ?? null}
              more={(actor) => ({ assigneeActorId: actor })}
              section={work.data.assigned}
              title="Assigned to you"
            />
            <TaskSection
              description="Tasks you or agents you connected are working on now."
              actorId={actorId}
              empty="Nobody is working on anything for you right now."
              id="my-work-claimed"
              onOpen={openTask}
              openTaskId={shown?.id ?? null}
              more={() => ({ claimed: 'true' })}
              section={work.data.claimed}
              showClaim
              title="Being worked on"
            />
            <TaskSection
              description="In review, and you asked for them or watch them."
              actorId={actorId}
              empty="Nothing is waiting for your review."
              id="my-work-review"
              onOpen={openTask}
              openTaskId={shown?.id ?? null}
              more={() => ({ semanticCategory: 'review' })}
              section={work.data.review}
              title="Waiting for your review"
            />
          </>
        ) : null}
      </div>
    </>
  )
}

/** The latest update of each of your projects from the last two weeks. */
function UpdatesSection({ updates }: { updates: MyWorkUpdate[] }) {
  const experience = useHomeExperience()
  if (!experience.shows('workspace.project_updates')) return null
  return (
    <Section description="How your projects are going, from their latest updates." id="my-work-updates" title="Project updates">
      <ul aria-label="Project updates" className="aw-mywork__updates">
        {updates.map((update) =>
          update.latestUpdate ? (
            <li key={update.spaceId}>
              <span className="aw-mywork__update-space">{update.spaceName}</span>
              <UpdateLine spaceId={update.spaceId} update={update.latestUpdate} />
            </li>
          ) : null,
        )}
      </ul>
    </Section>
  )
}

function TaskSection({
  actorId,
  description,
  empty,
  id,
  more: moreFilter,
  onOpen,
  openTaskId,
  section,
  showClaim = false,
  title,
}: {
  actorId: string
  description?: string
  empty: string
  id: string
  more: MoreFilter
  onOpen: OpenTask
  openTaskId: string | null
  section: MyWorkSection
  showClaim?: boolean
  title: string
}) {
  const more = section.total - section.items.length
  // The projects the shown rows come from; the rest are most likely there too.
  const projects = [...new Map(section.items.map((task) => [task.projectId, task.projectName])).entries()]
  // Rows keep their order (including keyboard navigation). When the entire
  // section comes from one project, name it once above the list.
  const commonProject = projects.length === 1 && !more ? projects[0][1] : null
  const moreHref = (projectId: string) => `${workItemsHref(projectId)}?${new URLSearchParams(moreFilter(actorId)).toString()}`
  return (
    <Section description={commonProject ?? description} id={id} title={section.total ? `${title} · ${section.total}` : title}>
      <ListPiece
        aside={(task) => <TaskAside showClaim={showClaim} showProject={!commonProject} task={task} />}
        density="compact"
        empty={<p className="aw-mywork__none">{empty}</p>}
        isOpen={(task) => task.id === openTaskId}
        itemKey={(task) => task.id}
        items={section.items}
        labelledBy={id}
        leading={(task) => <TaskMarks task={task} />}
        title={(task) => <TaskTitle onOpen={onOpen} open={task.id === openTaskId} task={task} />}
        wholeRow
      />
      {more > 0 ? (
        <p className="aw-mywork__none">
          And {countLabel(more, 'more task', 'more tasks')}. See them all in{' '}
          {projects.map(([projectId, name], index) => (
            <span key={projectId}>
              {index ? ', ' : ''}
              <Link to={moreHref(projectId)}>{name}</Link>
            </span>
          ))}
          .
        </p>
      ) : null}
    </Section>
  )
}

function TaskMarks({ task }: { task: MyWorkTask }) {
  // Each task follows its own project's layout.
  const experience = useProjectExperience(task.projectId)
  return (
    <>
      {experience.shows('task.priority') ? (
        <PriorityIcon decorative priority={task.priority as WorkItemPriority} />
      ) : (
        <span aria-hidden="true" className="aw-mywork__icon" />
      )}
      <StatusIcon category={task.statusCategory} label={task.statusName} />
    </>
  )
}

function TaskTitle({ onOpen, open, task }: { onOpen: OpenTask; open: boolean; task: MyWorkTask }) {
  const experience = useProjectExperience(task.projectId)
  return (
    <ListPieceTitle
      current={open}
      data-project-id={task.projectId}
      data-task-id={task.id}
      onClick={(event) => onOpen(task, event)}
      to={workItemHref(task.projectId, task.id)}
    >
      {experience.shows('tech.task_keys') ? <span className="aw-mywork__key">{task.key}</span> : null} {task.title}
    </ListPieceTitle>
  )
}

function TaskAside({ showClaim, showProject, task }: { showClaim: boolean; showProject: boolean; task: MyWorkTask }) {
  const experience = useProjectExperience(task.projectId)
  const claimer = actorKind(task.claimedByKind ?? 'human') === 'person'
  return (
    <>
      {task.blocked ? <StatusChip tone="warning">Blocked</StatusChip> : null}
      {showClaim && task.claimedByName ? (
        <StatusChip icon={claimer ? undefined : 'bot'} tone={claimer ? 'muted' : 'agent'}>
          {task.claimedByName}
        </StatusChip>
      ) : null}
      {showProject ? <span className="aw-mywork__project">{task.projectName}</span> : null}
      {task.dueDate && experience.shows('task.dates') ? (
        <span className={task.overdue ? 'aw-mywork__due is-overdue' : 'aw-mywork__due'}>
          {task.overdue ? 'Overdue · ' : ''}
          {dayLabel(task.dueDate)}
        </span>
      ) : null}
    </>
  )
}
