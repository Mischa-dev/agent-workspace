import { useState } from 'react'
import { Link } from 'react-router-dom'

import type { ConversationWorkItemChip } from '../conversations/types'
import { Button, Icon, countLabel, showToast, describeError } from '../ui'
import { usePhoneWidth } from '../ui/useCoarsePointer'
import { useSetWorkItemThreadLink } from '../work-items/hooks'
import { TaskSearchPicker } from '../work-items/TaskSearchPicker'
import './threadTasks.css'

/**
 * The tasks a thread is about, at its top, and a way to attach one: a thread
 * can be about several tasks and a task can have several threads. The task's
 * own page lists its threads. On a phone they are one line that opens, so
 * the messages have the screen.
 */
export function ThreadTasks({
  canAttach,
  onChanged,
  projectId,
  tasks,
  threadId,
}: {
  canAttach: boolean
  onChanged: () => void
  projectId: string
  tasks: ConversationWorkItemChip[]
  threadId: string
}) {
  const [anchor, setAnchor] = useState<HTMLElement | null>(null)
  const phone = usePhoneWidth()
  const [open, setOpen] = useState(false)
  const link = useSetWorkItemThreadLink()
  const shown = tasks.filter((task) => !task.archivedAt)
  if (!shown.length && !canAttach) return null
  const folds = phone && shown.length > 0
  const all = !folds || open
  return (
    <div className="aw-threadtasks" data-part="thread-tasks">
      {folds ? (
        <button aria-expanded={open} className="aw-threadtasks__task aw-threadtasks__fold" onClick={() => setOpen(!open)} type="button">
          <Icon name={open ? 'chevron-down' : 'chevron-right'} size={14} />
          <span className="aw-threadtasks__key">{shown.length === 1 ? shown[0].key : countLabel(shown.length, 'task')}</span>
          <span className="aw-threadtasks__title">{shown.length === 1 ? shown[0].title : shown.map((task) => task.key).join(', ')}</span>
        </button>
      ) : null}
      {(all ? shown : []).map((task) => (
        <Link className="aw-threadtasks__task" key={task.id} title={task.title ?? undefined} to={task.href}>
          <Icon name="circle-check" size={14} />
          <span className="aw-threadtasks__key">{task.key}</span>
          {task.title ? <span className="aw-threadtasks__title">{task.title}</span> : null}
        </Link>
      ))}
      {canAttach && all ? (
        <Button busy={link.isPending} icon="plus" onClick={(event) => setAnchor(event.currentTarget)} size="sm" variant="ghost">
          {shown.length ? 'Attach another' : 'Attach a task'}
        </Button>
      ) : null}
      <TaskSearchPicker
        allowTypedKey={false}
        anchor={anchor}
        exclude={shown.map((task) => task.id)}
        label="Attach a task to this thread"
        onClose={() => setAnchor(null)}
        onPick={({ id }) => {
          setAnchor(null)
          if (!id) return
          link.mutate(
            { projectId, workItemId: id, threadId, linked: true, idempotencyKey: crypto.randomUUID() },
            {
              onSuccess: onChanged,
              onError: (error) => showToast({ tone: 'danger', title: 'The task wasn’t attached.', description: describeError(error).message }),
            },
          )
        }}
        projectId={projectId}
      />
    </div>
  )
}
