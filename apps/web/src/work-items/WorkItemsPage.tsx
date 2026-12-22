import { useQuery } from '@tanstack/react-query'
import { lazy, Suspense, useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { useParams } from 'react-router-dom'

import { lazyPart } from '../app/lazyPart'
import { can } from '../auth/can'
import { useAuthenticatedSession } from '../auth/session'
import { useProjectExperience } from '../experience/layout'
import { NavigationSyncAlert } from '../projects/NavigationSyncAlert'
import { ProjectPageError, ProjectPageLoading } from '../projects/ProjectPageStates'
import { useProject } from '../projects/hooks'
import { useRememberProjectLocation } from '../projects/useRememberProjectLocation'
import { useShellPage } from '../shell/shellStore'
import { listProjectTaskViews, viewKeys } from '../views/api'
import { focusViewField, pressViewButton, ViewCommands } from '../views/useViewCommands'
import type { PageCommand } from '../shell/commandStore'
import { WorkTabs } from '../shell/ProjectTabs'
import { Banner, Button, ErrorState, ListSkeleton, PageHeader, SegmentedControl } from '../ui'
import { BoardSkeleton } from './BoardSkeleton'
import { CreateWorkItemDialog } from './CreateWorkItemDialog'
import { FilterBar } from './FilterBar'
import { useWorkItemWorkflow } from './hooks'
import { activeFilterKeys, clearFilters, parametersFromRemembered, rememberedState } from './listModel'
import { notify } from './notice'
import { TaskPanel } from './TaskPanel'
import { useListState } from './useListState'
import { WorkItemList } from './WorkItemList'
import './work.css'

const ViewsMenu = lazy(() => import('./ViewsMenu'))
// The triage queue's decisions show on its own view (T1.23).
const TriageBar = lazy(() => import('./TriageBar').then((module) => ({ default: module.TriageBar })))
// Managing labels loads when someone opens it.
const LabelManager = lazy(() => import('./LabelManager').then((module) => ({ default: module.LabelManager })))
// The board is its own chunk, asked for with the page: whether it opens as a
// board isn't known until the way it was left is read.
const WorkItemBoard = lazyPart(() => import('./WorkItemBoard').then((module) => ({ default: module.WorkItemBoard })))
void WorkItemBoard.load()

/**
 * Every task in a project as a list or a board, with filters, sorting,
 * grouping and a side panel for the one you're looking at. The whole view,
 * panel included, is in the URL.
 */
export function WorkItemsPage() {
  const session = useAuthenticatedSession()
  const { projectId = '' } = useParams()
  const { state, update, parameters, setParameters } = useListState()
  const [createOpen, setCreateOpen] = useState(false)
  const [managingLabels, setManagingLabels] = useState(false)
  // C and the command menu's "Create task" add ?create=task to whatever view is open.
  const createRequested = parameters.get('create') === 'task'
  const [handledCreate, setHandledCreate] = useState(false)
  if (createRequested !== handledCreate) {
    setHandledCreate(createRequested)
    if (createRequested) setCreateOpen(true)
  }
  useEffect(() => {
    if (!createRequested) return
    const next = new URLSearchParams(parameters)
    next.delete('create')
    setParameters(next, { replace: true })
  }, [createRequested, parameters, setParameters])
  const createButtonRef = useRef<HTMLButtonElement>(null)
  const project = useProject(projectId)
  const experience = useProjectExperience(projectId)
  // A layout without the board shows the list, whatever the link says, and
  // the filters, Views menu and list all go by what's shown.
  const board = experience.shows('area.board')
  const shown = useMemo(() => (board || state.view === 'list' ? state : { ...state, view: 'list' as const }), [board, state])
  const view = shown.view
  const workflow = useWorkItemWorkflow(projectId)
  const savedFilters = project.data?.navigation.filters
  // The remembered view comes back only when the page is entered with an
  // empty URL, once per project. Later, a URL emptied by the person (back to
  // the default view, last filter cleared) stays empty. Arriving with only
  // ?create=task (C from another page) counts as empty.
  const viewParameters = [...parameters.keys()].filter((key) => key !== 'create').length
  const [entry, setEntry] = useState<{ projectId: string; restore: boolean } | null>(null)
  if (project.isSuccess && entry?.projectId !== projectId) {
    setEntry({
      projectId,
      // The view is remembered however the person left Tasks: for another
      // tab, a page or a channel.
      restore: viewParameters === 0 && String(parametersFromRemembered(savedFilters ?? {})) !== '',
    })
  } else if (entry?.restore && viewParameters > 0) {
    setEntry({ ...entry, restore: false })
  }
  const shouldRestore = entry?.projectId === projectId && entry.restore && viewParameters === 0

  useEffect(() => {
    if (shouldRestore && savedFilters) setParameters(parametersFromRemembered(savedFilters), { replace: true })
  }, [savedFilters, setParameters, shouldRestore])

  const navigationSync = useRememberProjectLocation(
    projectId,
    { kind: 'work_items' },
    !shouldRestore && project.isSuccess && !project.data.archivedAt && project.data.capabilities.navigationWrite,
    project.data?.navigation,
    rememberedState(state),
  )

  const openTask = useCallback(
    (id: string) => update((current) => ({ ...current, task: id }), { replace: state.task !== null }),
    [state.task, update],
  )
  const closeTask = useCallback(() => update((current) => ({ ...current, task: null })), [update])
  const savedView = parameters.get('savedView')
  const views = useQuery({ queryKey: viewKeys.views(projectId), queryFn: () => listProjectTaskViews(projectId), staleTime: 60_000, enabled: Boolean(savedView) })
  const triage = Boolean(savedView) && views.data?.views.some((entry) => entry.id === savedView && entry.builtin === 'triage') === true

  // Until the page can draw, the shell keeps the space the address names.
  useShellPage(
    project.data
      ? {
          context: state.task ? (
            <TaskPanel
              onClose={closeTask}
              onOpenTask={(task) => openTask(task.id)}
              projectArchived={Boolean(project.data.archivedAt)}
              projectId={projectId}
              taskId={state.task}
            />
          ) : undefined,
          contextKey: state.task ?? undefined,
          onContextDismiss: closeTask,
          project: project.data,
        }
      : {},
  )

  // Coming back as it was left takes one more render: draw nothing the wrong way first.
  if (project.isPending || shouldRestore) {
    return (
      <ProjectPageLoading label="Loading tasks" />
    )
  }
  if (project.isError) {
    return (
      <ProjectPageError error={project.error} onRetry={() => void project.refetch()} />
    )
  }

  const archived = Boolean(project.data.archivedAt)
  const canCreate = !archived && can(project.data, 'tasks.create')
  const canEdit = !archived && can(project.data, 'tasks.edit')
  const readOnly = archived || !(canEdit || can(project.data, 'tasks.edit_own') || can(project.data, 'tasks.delete'))
  const manageLabels = canEdit && experience.shows('task.labels') ? () => setManagingLabels(true) : undefined
  const hasFilters = activeFilterKeys(state).length > 0 || Boolean(state.filters.q)
  const newButton = canCreate ? (
    <Button disabled={!workflow.data} icon="plus" onClick={() => setCreateOpen(true)} ref={createButtonRef} variant="primary">
      New {experience.word('task')}
    </Button>
  ) : null
  const toggleDone = () => update((current) => ({ ...current, showDone: !current.showDone }), { replace: true })
  const viewSwitch = board ? (
    <SegmentedControl
      label="View"
      onChange={(next) => update((current) => ({ ...current, view: next }))}
      options={[
        { value: 'list', label: 'List', icon: 'list' },
        { value: 'board', label: 'Board', icon: 'board' },
      ]}
      value={state.view}
    />
  ) : null
  const headerActions = (
    <>
      {viewSwitch ? <span className="aw-workpage__viewswitch">{viewSwitch}</span> : null}
      <Suspense fallback={null}>
        <ViewsMenu actorId={session.user.actorId} projectId={projectId} readOnly={archived} state={shown} update={update} />
      </Suspense>
      {newButton}
    </>
  )
  // The view's actions in the command menu (T1.27), beside Create task.
  const tasksWord = experience.word('task', 'many')
  const viewCommands: PageCommand[] = (
    [
    { id: 'search', label: `Search ${tasksWord}`, icon: 'search', onSelect: () => focusViewField('.aw-filterbar input[type="search"]') },
    { id: 'filter', label: `Filter ${tasksWord}…`, icon: 'list', onSelect: () => pressViewButton('Filter', '.aw-filterbar') },
    { id: 'options', label: 'View options…', icon: 'settings', keywords: ['sort', 'group', 'columns'], onSelect: () => pressViewButton('View options', '.aw-filterbar') },
    ...(hasFilters ? [{ id: 'clear', label: 'Clear filters', icon: 'x' as const, onSelect: () => update((current) => clearFilters(current)) }] : []),
    ...(board
      ? [
          view === 'board'
            ? { id: 'as-list', label: 'Show as a list', icon: 'list' as const, onSelect: () => update((current) => ({ ...current, view: 'list' as const })) }
            : { id: 'as-board', label: 'Show as a board', icon: 'board' as const, onSelect: () => update((current) => ({ ...current, view: 'board' as const })) },
        ]
      : []),
    { id: 'done', label: shown.showDone ? `Hide done ${tasksWord}` : `Show done ${tasksWord}`, icon: 'circle-check', onSelect: toggleDone },
    ...(manageLabels ? [{ id: 'labels', label: 'Manage labels…', icon: 'bookmark' as const, onSelect: manageLabels }] : []),
    ] satisfies PageCommand[]
  ).map((command) => ({ ...command, id: `tasks-view:${command.id}` }))
  return (
    <>
      <div className={view === 'board' ? 'aw-page aw-page--full aw-workpage aw-workpage--board' : 'aw-page aw-page--full aw-workpage'}>
        <ViewCommands commands={viewCommands} source="tasks-view" />
        <NavigationSyncAlert {...navigationSync} />
        <PageHeader actions={headerActions} icon="work" title={experience.label('task', 'many')} />
        <WorkTabs current="items" projectId={projectId} />
        <FilterBar projectId={projectId} state={shown} update={update} viewSwitch={viewSwitch} workflow={workflow.data} />
        {archived ? (
          <Banner className="aw-page__banner" icon="archive">
            This project is archived, so its tasks can’t change.
          </Banner>
        ) : null}
        {triage ? (
          <Suspense fallback={null}>
            <TriageBar disabled={!canEdit} onDone={closeTask} projectId={projectId} taskId={state.task} />
          </Suspense>
        ) : null}
        {workflow.isPending ? (view === 'board' ? <BoardSkeleton /> : <ListSkeleton label={`Loading ${experience.word('task', 'many')}`} rows={6} />) : null}
        {workflow.isError ? <ErrorState error={workflow.error} onRetry={() => void workflow.refetch()} title={`${experience.label('task', 'many')} didn’t load`} /> : null}
        {workflow.data && view === 'list' ? (
          <WorkItemList
            disabled={readOnly}
            emptyAction={newButton}
            hasFilters={hasFilters}
            notify={notify}
            onClearFilters={() => update((current) => ({ ...current, filters: {} }))}
            onClosePanel={closeTask}
            onManageLabels={manageLabels}
            onOpenTask={openTask}
            onToggleDone={toggleDone}
            openTaskId={state.task}
            projectId={projectId}
            state={shown}
            workflow={workflow.data}
          />
        ) : null}
        {workflow.data && view === 'board' ? (
          <WorkItemBoard
            canCreate={canCreate}
            disabled={readOnly}
            notify={notify}
            onClosePanel={closeTask}
            onManageLabels={manageLabels}
            onOpenTask={openTask}
            onToggleDone={toggleDone}
            openTaskId={state.task}
            projectId={projectId}
            showColumnPicker={experience.shows('task.board_columns')}
            state={state}
            waiting={<BoardSkeleton />}
            workflow={workflow.data}
          />
        ) : null}
      </div>
      {createOpen && canCreate && workflow.data ? (
        <CreateWorkItemDialog
          onClose={() => setCreateOpen(false)}
          onCreated={(id) => {
            setCreateOpen(false)
            openTask(id)
          }}
          projectId={projectId}
          returnFocusRef={createButtonRef}
          workflow={workflow.data}
        />
      ) : null}
      {managingLabels && manageLabels ? (
        <Suspense fallback={null}>
          <LabelManager onClose={() => setManagingLabels(false)} projectId={projectId} />
        </Suspense>
      ) : null}
    </>
  )
}
