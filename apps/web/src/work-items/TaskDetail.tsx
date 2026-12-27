import { Children, lazy, Suspense, useEffect, useRef, useState, useSyncExternalStore, type DragEvent, type ReactNode } from 'react'
import { Maximize2 } from 'lucide-react'
import { Link } from 'react-router-dom'
import { useQueryClient } from '@tanstack/react-query'

import {
  Button,
  DocumentSkeleton,
  ErrorState,
  Icon,
  IconButton,
  Menu,
  MessageSkeleton,
  StatusChip,
  Tooltip,
  formatFullDate,
  formatRelative,
  showToast,
  type MenuEntry,
} from '../ui'
import { keepReplyInView } from '../ui/keepReplyInView'
import { queryKeys } from '../api/queryKeys'
import { useAuthenticatedSession } from '../auth/session'
import { useProjectExperience } from '../experience/layout'
import { ProposedChanges } from '../pieces/ProposedChanges'
import { ThingDetail } from '../pieces/ThingDetail'
import { useTaskFiles, useWorkItem, useWorkItemWorkflow } from './hooks'
import { workItemHref, workItemsHref } from './links'
import { DependencyMenu, TaskDependencies, TaskSubtasks, type DependencyRequest, type OpenTask } from './TaskConnections'
import { AcceptanceCriteria } from './TaskCriteria'
import { TaskDescription } from './TaskDescription'
import { isFinished } from './taskDisplay'
import { TitleField } from './TaskFields'
import { TaskFiles, type TaskFilesHandle } from './TaskFiles'
import { Paperclip } from '../files/icons'
import { useAttachedLinks } from '../files/useLinks'
import { TaskGlyph } from './TaskGlyph'
import { listeners as moveListeners, pending as pendingMoves } from './moveStore'
import { FieldEditor } from '../fields/FieldEditor'
import { TaskNotice } from './TaskNotice'
import { BlockForm, BlockedNotice, ClaimNotice, HandoffNotice } from './TaskNotes'
import { useClaimTask } from './planningHooks'
import { claimErrorMessage } from './taskEdits'
import { useArchive, useBoardCount, useEditShortcut, useWide } from './taskPageHooks'
import { TaskProperties } from './TaskProperties'
import { TaskSearchPicker } from './TaskSearchPicker'
import { TaskStart, type StartFix } from './TaskStart'
import type { WorkItem, WorkItemPriority, WorkItemWorkflow } from './types'
import { BlockerPriorityNotice } from './BlockerPriorityNotice'
import { useTaskSave } from './useTaskSave'
import { isWaitingCategory } from './waitingModel'
import '../styles/work.css'

export type TaskLayout = 'panel' | 'page'

// Suggestions and summaries load in their own chunk.
const TaskAiPanel = lazy(() => import('../ai/TaskAiPanel'))
// The boards on a task load in the whiteboards' own small chunk.
const LinkedWhiteboards = lazy(() =>
  import('../whiteboards/LinkedWhiteboards').then((module) => ({ default: module.LinkedWhiteboards })),
)
// Managing labels loads when someone opens it.
const LabelManager = lazy(() => import('./LabelManager').then((module) => ({ default: module.LabelManager })))
// Links load the first time a task has one.
const ReferencedIn = lazy(() => import('../modules/references/ReferencedIn'))
const TaskWaitingLine = lazy(() => import('./WaitingOn').then((module) => ({ default: module.TaskWaitingLine })))
const TaskOfferLine = lazy(() => import('./WaitingOn').then((module) => ({ default: module.TaskOfferLine })))
const TaskWork = lazy(() => import('./TaskWork').then((module) => ({ default: module.TaskWork })))
const TaskWakes = lazy(() => import('./TaskWakes').then((module) => ({ default: module.TaskWakes })))
const TaskLinks = lazy(() => import('./TaskLinks').then((module) => ({ default: module.TaskLinks })))
// What to do about a save that stopped loads only when one does.
const TaskSaveNotices = lazy(() => import('./TaskSaveNotices').then((module) => ({ default: module.TaskSaveNotices })))
// Moving to another project (AWD-102) loads only when someone starts one.
const MoveTaskDialog = lazy(() => import('./MoveTaskDialog'))
// Comments and changes are their own chunk, fetched while the task loads.
const loadTaskActivity = () => import('./TaskActivity')
const TaskActivity = lazy(() => loadTaskActivity().then((module) => ({ default: module.TaskActivity })))

/**
 * A task, loaded by id: the side panel on the list and board, and the full
 * page. Every field saves on its own as it changes.
 */
export function TaskDetail({
  layout,
  onClose,
  onOpenTask,
  projectArchived,
  projectId,
  replaceOnExpand,
  taskId,
}: {
  layout: TaskLayout
  onClose?: () => void
  onOpenTask: OpenTask
  projectArchived: boolean
  projectId: string
  /** The preview has its own Back entry. A full page takes its place. */
  replaceOnExpand?: boolean
  taskId: string
}) {
  const item = useWorkItem(projectId, taskId)
  const workflow = useWorkItemWorkflow(projectId)
  const experience = useProjectExperience(projectId)
  useEffect(() => {
    void loadTaskActivity()
  }, [])
  if (item.isPending || workflow.isPending) {
    return (
      <TaskFrame busy layout={layout} onClose={onClose} projectId={projectId}>
        <DocumentSkeleton label={`Loading ${experience.word('task')}`} paragraphs={2} />
      </TaskFrame>
    )
  }
  if (item.isError || workflow.isError) {
    return (
      <TaskFrame layout={layout} onClose={onClose} projectId={projectId}>
        <ErrorState
          error={item.error ?? workflow.error}
          onRetry={() => void Promise.all([item.refetch(), workflow.refetch()])}
          title={`This ${experience.word('task')} didn’t load`}
        />
      </TaskFrame>
    )
  }
  return (
    <TaskDetailBody
      item={item.data}
      key={item.data.id}
      layout={layout}
      onClose={onClose}
      onOpenTask={onOpenTask}
      projectArchived={projectArchived}
      replaceOnExpand={replaceOnExpand}
      workflow={workflow.data}
    />
  )
}

function TaskFrame({ busy, children, layout, onClose, projectId }: { busy?: boolean; children: ReactNode; layout: TaskLayout; onClose?: () => void; projectId: string }) {
  const experience = useProjectExperience(projectId)
  return (
    <ThingDetail
      as={layout}
      busy={busy}
      className={`aw-task aw-task--${layout}`}
      eyebrow={<TaskWhere layout={layout} projectId={projectId} />}
      label={experience.label('task')}
      onClose={onClose}
    >
      <div className="aw-task__body">
        <div className="aw-task__column">{children}</div>
      </div>
    </ThingDetail>
  )
}

/** Where the task is, in the detail's bar: the way back to the list and its key, and whether it's archived. */
function TaskWhere({ item, layout, projectId }: { item?: WorkItem; layout: TaskLayout; projectId: string }) {
  const experience = useProjectExperience(projectId)
  // Without keys the crumb is just the way back to the list; the title says which task this is.
  const keys = experience.shows('tech.task_keys')
  return (
    <>
      {layout === 'page' ? (
        <nav aria-label="Breadcrumb" className="aw-crumbs">
          <Link className="aw-crumbs__link" to={workItemsHref(projectId)}>
            <Icon name="work" size={14} />
            {experience.label('task', 'many')}
          </Link>
          {keys ? (
            <>
              <Icon className="aw-crumbs__sep" name="chevron-right" size={14} />
              <span aria-current="page" className="aw-crumbs__here">
                {item?.key ?? experience.label('task')}
              </span>
            </>
          ) : null}
        </nav>
      ) : item && keys ? (
        <span className="aw-task__key">{item.key}</span>
      ) : null}
      {item?.archivedAt ? <StatusChip icon="archive">Archived</StatusChip> : null}
    </>
  )
}

type Adding = 'subtask' | 'criterion' | 'link' | null

// Opening something from a menu waits a frame, until the menu has handed focus back to its button.
const afterMenu = (open: () => void) => {
  window.requestAnimationFrame(open)
}

function TaskDetailBody({
  item,
  layout,
  onClose,
  onOpenTask,
  projectArchived,
  replaceOnExpand,
  workflow,
}: {
  item: WorkItem
  layout: TaskLayout
  onClose?: () => void
  onOpenTask: OpenTask
  projectArchived: boolean
  replaceOnExpand?: boolean
  workflow: WorkItemWorkflow
}) {
  const changeable = !projectArchived && !item.archivedAt
  // A role that only suggests changes the task's own fields as proposals (T1.41); everything else stays read-only.
  const suggesting = changeable && !item.capabilities.edit && Boolean(item.capabilities.suggest)
  const save = useTaskSave(item, { suggest: suggesting })
  const disabled = !changeable || !item.capabilities.edit
  const fieldsLocked = disabled && !suggesting
  const root = useRef<HTMLDivElement>(null)
  const commentAction = useRef<HTMLButtonElement>(null)
  const [commentBox, setCommentBox] = useState<HTMLTextAreaElement | null>(null)
  useEffect(() => keepReplyInView(commentBox), [commentBox])
  const wide = useWide(root, layout === 'page')
  const editDescription = useRef<(() => void) | null>(null)
  const files = useRef<TaskFilesHandle | null>(null)
  const [menuAnchor, setMenuAnchor] = useState<HTMLSpanElement | null>(null)
  const taskFiles = useTaskFiles(item.projectId, item.id)
  const boards = useBoardCount(item.id)
  const archive = useArchive(item, projectArchived)
  const claim = useClaimTask()
  const [adding, setAdding] = useState<Adding>(null)
  // A first addition starts in the compact row. Once saved, its trigger
  // lives in the section header. Leave focus alone on a click or Tab away.
  const toggleAdding = (kind: NonNullable<Adding>, on: boolean, restore = true) => {
    setAdding(on ? kind : null)
    if (on || !restore) return
    window.requestAnimationFrame(() => {
      if (document.activeElement === document.body) root.current?.querySelector<HTMLButtonElement>(`[data-task-add="${kind}"]`)?.focus()
    })
  }
  const [dependency, setDependency] = useState<DependencyRequest | null>(null)
  const [parentAnchor, setParentAnchor] = useState<HTMLElement | null>(null)
  const [moving, setMoving] = useState(false)
  const actorId = useAuthenticatedSession().user.actorId
  const queryClient = useQueryClient()
  const moveKey = `${actorId}:${item.projectId}:${item.id}`
  const moveSent = useSyncExternalStore(
    (listener) => {
      moveListeners.add(listener)
      return () => {
        moveListeners.delete(listener)
      }
    },
    () => pendingMoves.get(moveKey)?.actorId === actorId,
  )
  const [blocking, setBlocking] = useState(false)
  // A priority the person just raised this task to, while the offer to raise its blockers stands.
  const [raised, setRaised] = useState<{ taskId: string; priority: WorkItemPriority } | null>(null)
  const raisedTo = raised?.taskId === item.id ? raised.priority : null
  const [boardDialog, setBoardDialog] = useState<'new' | 'link' | null>(null)
  const [managingLabels, setManagingLabels] = useState(false)
  const [dropping, setDropping] = useState(false)
  useEditShortcut(!fieldsLocked, editDescription, layout, root)

  // The layout decides which sections a task shows; hidden ones stay as they are, just out of sight.
  const experience = useProjectExperience(item.projectId)
  const keys = experience.shows('tech.task_keys')
  const shown = {
    dependencies: experience.shows('task.dependencies'),
    criteria: experience.shows('task.criteria'),
    threadLinks: experience.shows('area.chat'),
    codeLinks: experience.shows('task.pull_requests'),
    files: experience.shows('area.files'),
    whiteboards: experience.shows('area.whiteboards'),
    runs: experience.shows('task.runs'),
    wakes: experience.shows('task.wakes'),
    waiting: experience.shows('task.waiting') && (isWaitingCategory(item.status.semanticCategory) || item.status.semanticCategory === 'completed'),
    offers: experience.shows('task.waiting') && !item.archivedAt && (['unstarted', 'started'].includes(item.status.semanticCategory) || isWaitingCategory(item.status.semanticCategory)),
    liveWork: experience.shows('task.live_work'),
    suggestions: experience.shows('task.suggestions'),
    references: experience.shows('page.references'),
  }
  const free = item.status.semanticCategory === 'unstarted' && !item.assignee && !item.delegate && !item.claim && !item.blocked
  const canLink = shown.threadLinks || shown.codeLinks
  const hasLinks =
    (shown.threadLinks && item.linkedThreads.length > 0) ||
    (shown.codeLinks && (item.linkedRepositories.length > 0 || item.linkedPullRequests.length > 0))
  const ownFiles = (taskFiles.data ?? []).filter((file) => !file.commentId)
  const taskLinks = useAttachedLinks({ kind: 'task', taskId: item.id }, shown.files)
  const ownLinks = (taskLinks.data ?? []).filter((link) => !link.messageId)
  const finished = isFinished(item)
  const titleSave = save.pending('title')
  const saveStopped = save.stopped.length > 0 || Boolean(save.problem) || (titleSave !== null && titleSave.state !== 'saving')

  const fix = (what: StartFix) => {
    if (what === 'description') editDescription.current?.()
    else setAdding(what)
  }

  const copy = (text: string, done: string) => {
    void navigator.clipboard
      ?.writeText(text)
      .then(() => showToast({ tone: 'success', title: done }))
      .catch(() => showToast({ tone: 'danger', title: 'That didn’t copy. Try again.' }))
  }

  // Opens a harness's own app on this computer with the task ready (W1.27c): the server offers these from the harness manifests.
  const openIn = projectArchived || !experience.shows('area.code') ? [] : item.openIn

  const menu: MenuEntry[] = [
    { label: 'Copy link', icon: 'link', onSelect: () => copy(`${window.location.origin}${workItemHref(item.projectId, item.id)}`, 'Link copied') },
    ...(keys ? [{ label: `Copy ${item.key}`, icon: 'copy' as const, onSelect: () => copy(item.key, `${item.key} copied`) }] : []),
  ]
  if (!disabled) {
    menu.push(
      { separator: true },
      {
        label: item.parent ? 'Change parent…' : 'Set parent…',
        icon: 'branch',
        onSelect: () => afterMenu(() => setParentAnchor(menuAnchor)),
      },
      item.blocked
        ? { label: 'Unblock', icon: 'circle-check', onSelect: () => save.save('blocked', { blockedReason: null }) }
        : { label: 'Mark as blocked…', icon: 'circle-minus', onSelect: () => afterMenu(() => setBlocking(true)) },
    )
    // Claiming says you're on it, the way agents do before they start; the notice above then offers Release.
    if (!item.claim) {
      menu.push({
        label: 'I’m working on this',
        icon: 'play',
        onSelect: () =>
          claim.mutate(
            { projectId: item.projectId, workItemId: item.id },
            { onError: (error) => showToast({ tone: 'danger', title: claimErrorMessage(error, 'Claiming it') }) },
          ),
      })
    }
  }
  if (openIn.length) {
    menu.push({ separator: true }, ...openIn.map((open) => ({ label: open.label, icon: 'terminal' as const, onSelect: () => window.location.assign(open.href) })))
  }
  if (archive.allowed) {
    menu.push({ separator: true })
    // A move archives the task here, so it takes the same permission; the
    // target project's own checks come with the preview.
    // A move this tab sent stays reachable after it archives the task, so an
    // answer that never came (or one that came while the dialog was closed)
    // can still be checked; a new move can't start from an archived task.
    if (!item.archivedAt || moveSent) {
      menu.push({
        label: item.archivedAt ? 'Check the move…' : 'Move to project…',
        icon: 'external',
        onSelect: () => afterMenu(() => setMoving(true)),
      })
    }
    menu.push(
      item.archivedAt
        ? { label: 'Restore task', icon: 'undo', onSelect: archive.restore }
        : { label: 'Archive task', icon: 'archive', onSelect: archive.archive },
    )
  }

  const actions = (
    <>
      <span aria-live="polite" className="aw-task__saving">
        {save.saving ? (
          'Saving…'
        ) : save.queued ? (
          <>
            Saved offline<span className="aw-task__saving-more">, sends when you’re back</span>
          </>
        ) : null}
      </span>
      {commentBox && experience.shows('task.quick_comment') ? (
        <IconButton
          icon="message"
          label="Jump to comment box"
          onClick={() => commentBox.focus()}
          ref={commentAction}
          side="bottom"
        />
      ) : null}
      {layout === 'panel' ? (
        <Tooltip label="Open full page" side="bottom">
          <Link aria-label="Open full page" className="aw-iconbtn aw-iconbtn--md" replace={replaceOnExpand} to={workItemHref(item.projectId, item.id)}>
            <Icon name={Maximize2} size={16} />
          </Link>
        </Tooltip>
      ) : null}
      <span className="aw-menuanchor" ref={setMenuAnchor}>
        <Menu items={menu} label="Task actions" placement="bottom-end" trigger={<IconButton icon="more" label="Task actions" side="bottom" />} />
      </span>
    </>
  )

  const notices = (
    <div className="aw-task__notices">
      {projectArchived && (layout === 'page' || replaceOnExpand) ? (
        <TaskNotice icon="archive" title="This project is archived, so its tasks can’t change." tone="muted" />
      ) : null}
      {item.archivedAt ? (
        <TaskNotice
          actions={
            archive.allowed ? (
              <Button busy={archive.busy} icon="undo" onClick={archive.restore} size="sm">
                Restore
              </Button>
            ) : undefined
          }
          icon="archive"
          title="This task is archived."
          tone="muted"
        >
          It’s hidden from lists and can’t change until it’s restored.
        </TaskNotice>
      ) : null}
      {suggesting ? (
        <TaskNotice icon="pencil" title="Your changes here are suggestions." tone="muted">
          Someone who edits this task accepts or rejects each one.
        </TaskNotice>
      ) : null}
      {experience.shows('thing.proposals') ? <ProposedChanges
        canDecide={changeable && item.capabilities.edit}
        enabled={changeable && (item.capabilities.edit || suggesting)}
        kind="task"
        onDecided={() => void queryClient.invalidateQueries({ queryKey: queryKeys.workItem(item.projectId, item.id) })}
        thingId={item.id}
        viewerId={actorId}
      /> : null}
      {saveStopped ? (
        <Suspense fallback={null}>
          <TaskSaveNotices item={item} save={save} />
        </Suspense>
      ) : null}
      {raisedTo && shown.dependencies && !disabled ? (
        <BlockerPriorityNotice item={item} onDone={() => setRaised(null)} priority={raisedTo} />
      ) : null}
      <ClaimNotice item={item} projectArchived={projectArchived} />
      {shown.liveWork ? (
        <Suspense fallback={null}>
          <TaskWork taskId={item.id} title={item.title} />
        </Suspense>
      ) : null}
      {item.blocked ? (
        <BlockedNotice blocked={item.blocked} onUnblock={disabled ? undefined : () => save.save('blocked', { blockedReason: null })} />
      ) : null}
      {blocking && !item.blocked && !disabled ? (
        <BlockForm
          onCancel={() => setBlocking(false)}
          onSubmit={(reason) => {
            setBlocking(false)
            save.save('blocked', { blockedReason: reason })
          }}
        />
      ) : null}
      {item.handoff && !finished ? <HandoffNotice handoff={item.handoff} /> : null}
      {moving ? (
        <Suspense fallback={null}>
          <MoveTaskDialog FieldEditor={FieldEditor} onClose={() => setMoving(false)} projectId={item.projectId} task={{ id: item.id, key: item.key, title: item.title, version: item.version }} />
        </Suspense>
      ) : null}
    </div>
  )

  const addRow = disabled ? null : (
    <AddRow>
      {!item.subtasks.length && adding !== 'subtask' ? (
        <Button aria-label="Add a subtask" data-task-add="subtask" onClick={() => setAdding('subtask')} size="sm" variant="ghost">
          subtask
        </Button>
      ) : null}
      {shown.dependencies && !item.blockedBy.length && !item.blocks.length && !item.relations.length ? (
        <DependencyMenu
          onChoose={setDependency}
          trigger={
            <Button aria-label="Add a dependency" size="sm" variant="ghost">
              dependency
            </Button>
          }
        />
      ) : null}
      {shown.criteria && !item.acceptanceCriteria.length && adding !== 'criterion' ? (
        <Button aria-label="Add an acceptance criterion" data-task-add="criterion" onClick={() => setAdding('criterion')} size="sm" variant="ghost">
          criterion
        </Button>
      ) : null}
      {canLink && !hasLinks && adding !== 'link' ? (
        <Button aria-label="Add a link" data-task-add="link" onClick={() => setAdding('link')} size="sm" variant="ghost">
          link
        </Button>
      ) : null}
      {shown.files && taskFiles.isSuccess && !ownFiles.length && taskLinks.isSuccess && !ownLinks.length ? (
        <Menu
          items={[
            { label: 'Upload files…', icon: Paperclip, onSelect: () => afterMenu(() => files.current?.choose()) },
            { label: 'Link…', icon: 'link', onSelect: () => afterMenu(() => files.current?.addLink()) },
          ]}
          label="Attach"
          trigger={
            <Button aria-label="Attach a file or link" size="sm" variant="ghost">
              attachment
            </Button>
          }
        />
      ) : null}
      {shown.whiteboards && boards === 0 ? (
        <Menu
          items={[
            { label: 'New whiteboard…', icon: 'plus', onSelect: () => afterMenu(() => setBoardDialog('new')) },
            { label: 'Link a whiteboard…', icon: 'link', onSelect: () => afterMenu(() => setBoardDialog('link')) },
          ]}
          label="Add a whiteboard"
          trigger={
            <Button aria-label="Add a whiteboard" size="sm" variant="ghost">
              whiteboard
            </Button>
          }
        />
      ) : null}
    </AddRow>
  )

  const properties = (
    <TaskProperties
      disabled={fieldsLocked}
      item={item}
      onManageLabels={() => setManagingLabels(true)}
      onRaisePriority={(priority) => setRaised({ taskId: item.id, priority })}
      save={save}
      suggesting={suggesting}
      variant={wide ? 'rail' : 'pills'}
      workflow={workflow}
    />
  )
  const start = shown.runs ? (
    <TaskStart
      canFix={(what) => (what === 'criterion' ? shown.criteria : what === 'link' ? shown.codeLinks : true)}
      disabled={disabled}
      item={item}
      onFix={fix}
      onOpenTask={onOpenTask}
    />
  ) : null

  const onDragOver = (event: DragEvent<HTMLDivElement>) => {
    if (disabled || !shown.files || event.defaultPrevented || !event.dataTransfer.types.includes('Files')) return
    event.preventDefault()
    if (!dropping) setDropping(true)
  }
  const onDrop = (event: DragEvent<HTMLDivElement>) => {
    setDropping(false)
    // The comment box takes files dropped on it for the comment.
    if (disabled || !shown.files || event.defaultPrevented || !event.dataTransfer.files.length) return
    event.preventDefault()
    files.current?.add(event.dataTransfer.files)
  }

  return (
    <ThingDetail
      actions={actions}
      as={layout}
      className={`aw-task aw-task--${layout}${wide ? ' is-wide' : ''}${dropping ? ' is-dropping' : ''}`}
      eyebrow={<TaskWhere item={item} layout={layout} projectId={item.projectId} />}
      label={keys ? `${item.key}: ${item.title}` : item.title}
      onClose={onClose}
    >
      <div
        className="aw-task__body"
        onDragLeave={(event) => {
          if (!event.currentTarget.contains(event.relatedTarget as Node | null)) setDropping(false)
        }}
        onDragOver={onDragOver}
        onDrop={onDrop}
        onKeyDown={(event) => {
          if (event.key !== 'Escape' || event.defaultPrevented || event.nativeEvent.isComposing) return
          if (event.target !== commentBox || !commentAction.current) return
          event.preventDefault()
          event.stopPropagation()
          commentAction.current.focus({ preventScroll: true })
        }}
        ref={root}
      >
        <div className="aw-task__column">
          <div className="aw-task__head">
            <h1 className="visually-hidden" id={layout === 'page' ? 'workspace-heading' : undefined}>
              {keys ? `${item.key}: ${item.title}` : item.title}
            </h1>
            {item.parent ? <ParentLine keys={keys} onOpenTask={onOpenTask} parent={item.parent} /> : null}
            <TitleField disabled={fieldsLocked} item={item} save={save} />
            {shown.waiting ? (
              <Suspense fallback={null}>
                <TaskWaitingLine taskId={item.id} />
              </Suspense>
            ) : null}
            {shown.offers ? (
              <Suspense fallback={null}>
                <TaskOfferLine canOffer={!disabled} free={free} taskId={item.id} />
              </Suspense>
            ) : null}
            {wide ? null : properties}
            {layout === 'panel' ? notices : null}
          </div>
          {layout === 'page' ? notices : null}
          <div className="aw-task__text">
            <TaskDescription disabled={fieldsLocked} editRef={editDescription} item={item} save={save} />
            {addRow}
          </div>
          <TaskSubtasks
            adding={adding === 'subtask'}
            disabled={disabled}
            item={item}
            onAdding={(on, restore) => toggleAdding('subtask', on, restore)}
            onOpen={onOpenTask}
          />
          {shown.dependencies ? (
            <TaskDependencies disabled={disabled} item={item} onOpen={onOpenTask} onRequest={setDependency} request={dependency} save={save} />
          ) : null}
          {shown.criteria ? (
            <AcceptanceCriteria
              adding={adding === 'criterion'}
              disabled={disabled}
              item={item}
              onAdding={(on, restore) => toggleAdding('criterion', on, restore)}
            />
          ) : null}
          {hasLinks || (canLink && adding === 'link') ? (
            <Suspense fallback={null}>
              <TaskLinks
                adding={adding === 'link'}
                code={shown.codeLinks}
                disabled={disabled}
                item={item}
                onAdding={(on) => toggleAdding('link', on)}
                threads={shown.threadLinks}
              />
            </Suspense>
          ) : null}
          {shown.files ? <TaskFiles disabled={disabled} handle={files} item={item} /> : null}
          {shown.wakes ? (
            <Suspense fallback={null}>
              <TaskWakes projectId={item.projectId} taskId={item.id} />
            </Suspense>
          ) : null}
          {shown.whiteboards ? (
            <Suspense fallback={null}>
              <LinkedWhiteboards
                canEdit={!disabled}
                dialog={boardDialog}
                hideWhenEmpty
                onDialog={setBoardDialog}
                projectId={item.projectId}
                targetId={item.id}
                targetKind="task"
              />
            </Suspense>
          ) : null}
          {shown.references ? (
            <Suspense fallback={null}>
              <ReferencedIn id={item.id} kind="task" />
            </Suspense>
          ) : null}
          {wide ? null : start}
          {shown.suggestions ? (
            <Suspense fallback={null}>
              <TaskAiPanel disabled={disabled} projectId={item.projectId} taskId={item.id} />
            </Suspense>
          ) : null}
          <Suspense fallback={<MessageSkeleton label="Loading activity" rows={2} />}>
            <TaskActivity item={item} onCommentBox={setCommentBox} projectArchived={projectArchived} />
          </Suspense>
        </div>
        {wide ? (
          <aside aria-label="Task details" className="aw-task__rail">
            {properties}
            {start}
            <p className="aw-task__dates">
              Created{' '}
              <time dateTime={item.createdAt} title={formatFullDate(item.createdAt)}>
                {formatRelative(item.createdAt)}
              </time>
              {' · '}Updated{' '}
              <time dateTime={item.updatedAt} title={formatFullDate(item.updatedAt)}>
                {formatRelative(item.updatedAt)}
              </time>
            </p>
          </aside>
        ) : null}
      </div>
      {dropping ? (
        <p aria-hidden="true" className="aw-task__drop">
          Drop to attach to {keys ? item.key : `this ${experience.word('task')}`}
        </p>
      ) : null}
      <TaskSearchPicker
        allowTypedKey={false}
        anchor={parentAnchor}
        exclude={[item.id, ...item.subtasks.map((task) => task.id)]}
        label="Set parent"
        noneLabel={item.parent ? 'No parent' : undefined}
        onClose={() => setParentAnchor(null)}
        onPick={(target) => {
          setParentAnchor(null)
          save.save('parent', { parentWorkItemId: target.id })
        }}
        projectId={item.projectId}
      />
      {managingLabels ? (
        <Suspense fallback={null}>
          <LabelManager onClose={() => setManagingLabels(false)} projectId={item.projectId} />
        </Suspense>
      ) : null}
    </ThingDetail>
  )
}

/** "Subtask of AW-3 Ship the export", above the title. */
function ParentLine({ keys, onOpenTask, parent }: { keys: boolean; onOpenTask: OpenTask; parent: NonNullable<WorkItem['parent']> }) {
  return (
    <p className="aw-task__parent">
      <TaskGlyph name="subtasks" />
      Subtask of{' '}
      <a
        className="aw-task__parentlink"
        href={parent.href}
        onClick={(event) => {
          if (event.metaKey || event.ctrlKey || event.shiftKey) return
          event.preventDefault()
          onOpenTask(parent)
        }}
      >
        {keys ? <span className="aw-task__parentkey">{parent.key}</span> : null} {parent.title}
      </a>
    </p>
  )
}

/** The things a task doesn't have yet, as one row of ways to add them. The sections appear once there's something in them. */
function AddRow({ children }: { children: ReactNode }) {
  const items = Children.toArray(children)
  if (!items.length) return null
  return (
    <div aria-label="Add to this task" className="aw-taskadd" role="group">
      <span aria-hidden="true">Add</span>
      <div className="aw-taskadd__items">{items}</div>
    </div>
  )
}
