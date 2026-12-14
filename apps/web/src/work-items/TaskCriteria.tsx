import { useLayoutEffect, useRef, useState, type FormEvent } from 'react'

import { Banner, Button, Checkbox, IconButton, Menu, TextField, describeError } from '../ui'
import { useCreateAcceptanceCriterion, useRemoveAcceptanceCriterion, useUpdateAcceptanceCriterion } from './hooks'
import { AddForm } from './TaskConnections'
import { TaskSection } from './TaskSection'
import type { WorkItem } from './types'

/** What has to be true for the task to count as done. Hidden while there are none and nobody is adding one. */
export function AcceptanceCriteria({
  adding,
  disabled,
  item,
  onAdding,
}: {
  adding: boolean
  disabled: boolean
  item: WorkItem
  onAdding: (adding: boolean, restore?: boolean) => void
}) {
  const create = useCreateAcceptanceCriterion()
  const update = useUpdateAcceptanceCriterion()
  const remove = useRemoveAcceptanceCriterion()
  const failure = create.error ?? update.error ?? remove.error
  const [text, setText] = useState('')
  const [editingId, setEditingId] = useState<string | null>(null)
  const [editingText, setEditingText] = useState('')
  const operationKey = useRef(crypto.randomUUID())
  const busy = create.isPending || update.isPending || remove.isPending
  const total = item.acceptanceCriteria.length
  const done = item.acceptanceCriteria.filter((criterion) => criterion.completed).length
  const list = useRef<HTMLOListElement>(null)
  const returnTo = useRef<string | null>(null)
  useLayoutEffect(() => {
    if (busy || editingId || !returnTo.current) return
    const rows = Array.from(list.current?.querySelectorAll<HTMLButtonElement>('button[data-criterion]') ?? [])
    const trigger = rows.find((button) => button.dataset.criterion === returnTo.current)
    if (document.activeElement === document.body) trigger?.focus()
    returnTo.current = null
  }, [busy, editingId, item.acceptanceCriteria])
  if (!total && !(adding && !disabled)) return null

  const nextKey = () => {
    const key = operationKey.current
    operationKey.current = crypto.randomUUID()
    return key
  }
  const base = { projectId: item.projectId, workItemId: item.id, expectedVersion: item.version }
  const move = (criterionId: string, position: number) => {
    returnTo.current = criterionId
    update.mutate({ ...base, criterionId, position, idempotencyKey: nextKey() })
  }
  const finishEditing = () => {
    returnTo.current = editingId
    setEditingId(null)
    setEditingText('')
  }
  const submit = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault()
    if (!text.trim() || busy) return
    create.mutate({ ...base, text: text.trim(), idempotencyKey: nextKey() }, { onSuccess: () => setText('') })
  }

  return (
    <TaskSection
      actions={!disabled && !adding ? <IconButton data-task-add="criterion" icon="plus" label="Add a criterion" onClick={() => onAdding(true)} size="sm" /> : null}
      count={total ? `${done}/${total}` : undefined}
      id={`acceptance-${item.id}`}
      title="Acceptance criteria"
    >
      {total ? (
        <ol className="aw-criteria" ref={list}>
          {item.acceptanceCriteria.map((criterion, index) => (
            <li className="aw-criterion" key={criterion.id}>
              {editingId === criterion.id ? (
                <form
                  className="aw-inline-add"
                  onSubmit={(event) => {
                    event.preventDefault()
                    if (!editingText.trim() || busy) return
                    update.mutate(
                      { ...base, criterionId: criterion.id, text: editingText.trim(), idempotencyKey: nextKey() },
                      { onSuccess: finishEditing },
                    )
                  }}
                >
                  <TextField
                    aria-label="Criterion text"
                    autoFocus
                    maxLength={1000}
                    onChange={(event) => setEditingText(event.target.value)}
                    onKeyDown={(event) => {
                      if (event.nativeEvent.isComposing || event.key !== 'Escape') return
                      event.preventDefault()
                      event.stopPropagation()
                      finishEditing()
                    }}
                    value={editingText}
                  />
                  <div className="aw-form__actions">
                    <Button busy={update.isPending} disabled={!editingText.trim()} size="sm" type="submit" variant="primary">
                      Save
                    </Button>
                    <Button disabled={busy} onClick={finishEditing} size="sm" variant="ghost">
                      Cancel
                    </Button>
                  </div>
                </form>
              ) : (
                <>
                  <Checkbox
                    checked={criterion.completed}
                    description={criterion.completedBy ? `Done by ${criterion.completedBy.displayName}` : undefined}
                    disabled={disabled || busy}
                    label={criterion.text}
                    onChange={(completed) => update.mutate({ ...base, criterionId: criterion.id, completed, idempotencyKey: nextKey() })}
                  />
                  {!disabled ? (
                    <Menu
                      items={[
                        {
                          label: 'Edit',
                          icon: 'pencil',
                          onSelect: () => {
                            setEditingId(criterion.id)
                            setEditingText(criterion.text)
                          },
                        },
                        { label: 'Move up', icon: 'arrow-up', disabled: index === 0, onSelect: () => move(criterion.id, index) },
                        { label: 'Move down', icon: 'arrow-down', disabled: index === total - 1, onSelect: () => move(criterion.id, index + 2) },
                        { separator: true },
                        {
                          label: 'Remove',
                          icon: 'trash',
                          danger: true,
                          onSelect: () => {
                            const next = item.acceptanceCriteria[index + 1] ?? item.acceptanceCriteria[index - 1]
                            returnTo.current = next?.id ?? null
                            remove.mutate({ ...base, criterionId: criterion.id, idempotencyKey: nextKey() })
                          },
                        },
                      ]}
                      label="Criterion actions"
                      placement="bottom-end"
                      trigger={
                        <IconButton
                          data-criterion={criterion.id}
                          disabled={busy}
                          icon="more"
                          label={`Actions for ${criterion.text}`}
                          size="sm"
                          tooltip={false}
                        />
                      }
                    />
                  ) : null}
                </>
              )}
            </li>
          ))}
        </ol>
      ) : null}
      {adding && !disabled ? (
        <AddForm
          busy={create.isPending}
          label="New acceptance criterion"
          maxLength={1000}
          onCancel={(restore) => {
            setText('')
            onAdding(false, restore)
          }}
          onChange={setText}
          onSubmit={submit}
          placeholder="Something that must be true, like “Archived tasks are left out”"
          value={text}
        />
      ) : null}
      {failure ? (
        describeError(failure).stale ? (
          <Banner tone="warning">The checklist changed before that finished. It’s up to date now, so try again.</Banner>
        ) : (
          <Banner tone="danger">The checklist wasn’t saved. {describeError(failure).message}</Banner>
        )
      ) : null}
    </TaskSection>
  )
}
