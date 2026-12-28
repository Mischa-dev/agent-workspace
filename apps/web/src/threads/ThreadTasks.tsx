import { useState } from 'react'
import { Link } from 'react-router-dom'

import type { ConversationWorkItemChip } from '../conversations/types'
import { Button, Icon, showToast, describeError } from '../ui'
import { useSetWorkItemThreadLink } from '../work-items/hooks'
import { TaskSearchPicker } from '../work-items/TaskSearchPicker'
import './threadTasks.css'

/**
 * The tasks a thread is about, at its top, and a way to attach one: a thread
 * can be about several tasks and a task can have several threads. The task's
 * own page lists its threads.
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
  const link = useSetWorkItemThreadLink()
  const shown = tasks.filter((task) => !task.archivedAt)
  if (!shown.length && !canAttach) return null
  return (
    <div className="aw-threadtasks" data-part="thread-tasks">
      {shown.map((task) => (
        <Link className="aw-threadtasks__task" key={task.id} title={task.title ?? undefined} to={task.href}>
          <Icon name="circle-check" size={14} />
          <span className="aw-threadtasks__key">{task.key}</span>
          {task.title ? <span className="aw-threadtasks__title">{task.title}</span> : null}
        </Link>
      ))}
      {canAttach ? (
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
