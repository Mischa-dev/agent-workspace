import { useRef, useState, type ClipboardEvent, type FormEvent, type RefObject } from 'react'
import { useMutation } from '@tanstack/react-query'

import { useProjectAi } from '../ai/hooks'
import { MAX_WRITE_UP_CHARS, wordsForWriteUp, writeUpTask, type WrittenTask } from '../ai/writeUp'
import { isConnectionError } from '../app/localDrafts'
import { useRetryWhenOnline } from '../app/useRetryWhenOnline'
import { useProjectExperience } from '../experience/layout'
import { formatBytes, uploadFile } from '../files/api'
import { FileGlyph, Paperclip } from '../files/icons'
import { MAX_ATTACHMENTS } from '../files/useUploads'
import '../files/files.css'
import { Banner, Button, Dialog, Icon, IconButton, SelectField, TextArea, TextField, countLabel, describeError, showToast } from '../ui'
import { workItemPriorities } from './constants'
import { useCreateWorkItem } from './hooks'
import { useTaskDraft } from './taskDraft'
import type { WorkItemLabel, WorkItemPriority, WorkItemWorkflow } from './types'
import { PriorityIcon } from './WorkItemIcons'
import './createWorkItem.css'

/** What the form held before Write it up, for Undo. */
/** What Undo goes back to: the words, and the fields this visit's write-up replaced (none after a reopen). */
type BeforeWriteUp = {
  title: string
  description: string
  fields?: { typeId: string; priority: WorkItemPriority; criteria: string[]; labels: WorkItemLabel[] }
}

export function CreateWorkItemDialog({
  onClose,
  onCreated,
  projectId,
  returnFocusRef,
  workflow,
}: {
  onClose: () => void
  onCreated: (id: string) => void
  projectId: string
  /** Where focus goes when it closes; otherwise back to what had it before. */
  returnFocusRef?: RefObject<HTMLButtonElement | null>
  workflow: WorkItemWorkflow
}) {
  const mutation = useCreateWorkItem()
  const experience = useProjectExperience(projectId)
  const showType = experience.shows('task.type')
  const showPriority = experience.shows('task.priority')
  const showCriteria = experience.shows('task.criteria')
  const fileArea = experience.shows('area.files')
  const showLabels = experience.shows('task.labels')
  // Write it up shows once the workspace's model is set up for this project.
  const drafting = experience.shows('task.drafting') && experience.moduleOn('suggestions')
  const model = useProjectAi(drafting ? projectId : '')
  const canWriteUp = drafting && model.data?.configured === true
  // The title and description are kept in this browser until the task is made.
  const { draft, update, clear } = useTaskDraft(projectId)
  const { title, description } = draft
  const [offline, setOffline] = useState(false)
  const [typeId, setTypeId] = useState(workflow.types.find((item) => item.isDefault)?.id ?? workflow.types[0]?.id ?? '')
  const [priority, setPriority] = useState<WorkItemPriority>('no_priority')
  const [criteria, setCriteria] = useState<string[]>([])
  const [labels, setLabels] = useState<WorkItemLabel[]>([])
  // A write-up left open in an earlier visit still offers Undo, back to the saved words.
  const [before, setBefore] = useState<BeforeWriteUp | null>(() => (draft.writtenFrom ? { ...draft.writtenFrom } : null))
  const words = wordsForWriteUp(title, description)
  // Counted as the server counts: by character, so an emoji is one.
  const tooLongToWriteUp = Array.from(words).length > MAX_WRITE_UP_CHARS
  const writeUp = useMutation({
    mutationFn: () => writeUpTask(projectId, words),
    onSuccess: (written: WrittenTask) => {
      // Undo goes back to the person's own words, however many times it's written up.
      setBefore((kept) => ({
        title: kept?.title ?? title,
        description: kept?.description ?? description,
        fields: kept?.fields ?? { typeId, priority, criteria, labels },
      }))
      update({ title: written.title, description: written.description, writtenFrom: draft.writtenFrom ?? { title, description } })
      if (showType && written.type && workflow.types.some((type) => type.id === written.type?.id)) setTypeId(written.type.id)
      if (showPriority) setPriority(written.priority as WorkItemPriority)
      setCriteria(showCriteria ? written.criteria : [])
      setLabels(showLabels ? written.labels : [])
    },
  })
  const undoWriteUp = () => {
    if (!before) return
    update({ title: before.title, description: before.description, writtenFrom: undefined })
    // Fields go back only where this visit's write-up set them; choices made since a reopen stay.
    if (before.fields) {
      setTypeId(before.fields.typeId)
      setPriority(before.fields.priority)
      setCriteria(before.fields.criteria)
      setLabels(before.fields.labels)
    }
    setBefore(null)
    writeUp.reset()
  }
  const keptCriteria = criteria.map((criterion) => criterion.trim()).filter(Boolean)
  // Files picked, pasted or dropped here upload to the task once it's made.
  const [files, setFiles] = useState<File[]>([])
  const [attaching, setAttaching] = useState(false)
  const fileInput = useRef<HTMLInputElement>(null)
  const addFiles = (picked: Iterable<File>) => {
    // Copied now: a FileList empties when its input is cleared.
    const added = [...picked]
    setFiles((current) => [...current, ...added].slice(0, MAX_ATTACHMENTS))
  }
  const onPaste = (event: ClipboardEvent<HTMLTextAreaElement>) => {
    const pasted = [...event.clipboardData.files]
    // A screenshot comes as a file alone; copied text that brings a picture along stays text.
    if (pasted.length === 0 || event.clipboardData.types.includes('text/plain')) return
    event.preventDefault()
    addFiles(pasted)
  }

  const attachTo = async (workItemId: string) => {
    const upload = uploadFile({ kind: 'task', projectId, workItemId })
    const results = await Promise.allSettled(files.map((file) => upload(file, () => undefined, new AbortController().signal)))
    const failed = results.filter((result) => result.status === 'rejected').length
    if (failed) {
      showToast({
        tone: 'danger',
        title: `${countLabel(failed, 'file')} didn’t upload`,
        description: 'Add them again from the task’s Files section.',
      })
    }
  }

  const create = () => {
    if (!title.trim() || mutation.isPending) return
    mutation.mutate(
      {
        projectId,
        title: title.trim(),
        description,
        typeId: typeId || undefined,
        priority,
        labelIds: labels.length ? labels.map((label) => label.id) : undefined,
        acceptanceCriteria: keptCriteria.length ? keptCriteria : undefined,
        idempotencyKey: draft.idempotencyKey,
      },
      {
        onSuccess: (item) => {
          setOffline(false)
          clear()
          if (files.length === 0) {
            onCreated(item.id)
            return
          }
          setAttaching(true)
          void attachTo(item.id).finally(() => onCreated(item.id))
        },
        onError: (reason) => setOffline(isConnectionError(reason)),
      },
    )
  }
  // Made with the same key once the connection is back, so it can't be made twice.
  useRetryWhenOnline(offline, create)

  const submit = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault()
    create()
  }

  return (
    <Dialog
      footer={
        <>
          <Button onClick={onClose} variant="secondary">
            Cancel
          </Button>
          <Button busy={mutation.isPending || attaching} disabled={!title.trim() || writeUp.isPending} type="submit" variant="primary">
            Create {experience.word('task')}
          </Button>
        </>
      }
      // The words stay in this browser either way; a stray click outside shouldn't close on them.
      dirty={Boolean(title.trim() || description.trim() || files.length || criteria.length)}
      onClose={onClose}
      onSubmit={submit}
      open
      returnFocus={returnFocusRef}
      title={`New ${experience.word('task')}`}
      width={560}
    >
      <TextField
        data-autofocus
        id="new-work-item-title"
        label="Title"
        maxLength={240}
        onChange={(event) => update({ title: event.target.value })}
        placeholder={canWriteUp ? 'What needs doing? Rough words are fine.' : 'What needs doing?'}
        readOnly={writeUp.isPending}
        required
        value={title}
      />
      <TextArea
        id="new-work-item-description"
        label="Description"
        maxLength={100000}
        onChange={(event) => update({ description: event.target.value })}
        onPaste={fileArea ? onPaste : undefined}
        placeholder="Add the outcome you want, any limits, and useful links."
        readOnly={writeUp.isPending}
        rows={5}
        value={description}
      />
      {fileArea || canWriteUp ? (
        <div
          className="aw-newtask-files"
          onDragOver={(event) => {
            if (!fileArea || ![...event.dataTransfer.types].includes('Files')) return
            event.preventDefault()
            event.dataTransfer.dropEffect = 'copy'
          }}
          onDrop={(event) => {
            if (!fileArea || event.dataTransfer.files.length === 0) return
            event.preventDefault()
            addFiles(event.dataTransfer.files)
          }}
        >
          {fileArea && files.length ? (
            <ul aria-label="Files to attach" className="aw-uploads">
              {files.map((file, index) => (
                <li className="aw-upload is-done" key={`${file.name}-${index}`}>
                  <span aria-hidden="true" className="aw-upload__icon">
                    <Icon name={FileGlyph} size={18} />
                  </span>
                  <span className="aw-upload__text">
                    <span className="aw-upload__name">{file.name}</span>
                    <span className="aw-upload__meta">{formatBytes(file.size)}</span>
                  </span>
                  <IconButton
                    className="aw-upload__remove"
                    icon="x"
                    label={`Remove ${file.name}`}
                    onClick={() => setFiles((current) => current.filter((_, at) => at !== index))}
                    size="sm"
                    tooltip={false}
                  />
                </li>
              ))}
            </ul>
          ) : null}
          <div className="aw-newtask-tools">
            {canWriteUp ? (
              <Button
                aria-describedby="new-work-item-writeup-hint"
                busy={writeUp.isPending}
                disabled={!words || tooLongToWriteUp || mutation.isPending}
                icon="pencil"
                onClick={() => writeUp.mutate()}
                size="sm"
                variant="ghost"
              >
                {writeUp.isPending ? 'Writing it up…' : before ? 'Write it up again' : 'Write it up'}
              </Button>
            ) : null}
            {fileArea ? (
              <>
                <Button
                  disabled={files.length >= MAX_ATTACHMENTS}
                  icon={Paperclip}
                  onClick={() => fileInput.current?.click()}
                  size="sm"
                  variant="ghost"
                >
                  Attach files
                </Button>
                <input
                  aria-label="Choose files to attach"
                  className="visually-hidden"
                  multiple
                  onChange={(event) => {
                    if (event.target.files) addFiles(event.target.files)
                    event.target.value = ''
                  }}
                  ref={fileInput}
                  tabIndex={-1}
                  type="file"
                />
              </>
            ) : null}
          </div>
          {canWriteUp && (tooLongToWriteUp || !before) && !writeUp.isPending && !writeUp.isError ? (
            <p className="aw-newtask-hint" id="new-work-item-writeup-hint">
              {tooLongToWriteUp
                ? `That’s too long to write up. Shorten the title and description to ${MAX_WRITE_UP_CHARS.toLocaleString()} characters or fewer.`
                : words
                  ? `Turns your words into a full ${experience.word('task')}: title, description${showCriteria ? ', criteria' : ''} and the fields that fit.`
                  : `Type a few rough words above, then let them be written up as a ${experience.word('task')}.`}
            </p>
          ) : null}
        </div>
      ) : null}
      {before ? (
        <Banner
          action={
            <Button disabled={writeUp.isPending} icon="undo" onClick={undoWriteUp} size="sm">
              Undo
            </Button>
          }
          icon="pencil"
        >
          Written from your words. Change anything before you create it.
        </Banner>
      ) : null}
      {writeUp.isError ? (
        <Banner onRetry={() => writeUp.mutate()} tone="danger">
          {describeError(writeUp.error).message}
        </Banner>
      ) : null}
      {criteria.length ? (
        <fieldset className="aw-newtask-criteria">
          <legend className="aw-field__label">Acceptance criteria</legend>
          <ol>
            {criteria.map((criterion, index) => (
              <li key={index}>
                <TextField
                  aria-label={`Criterion ${index + 1}`}
                  compact
                  maxLength={1000}
                  onChange={(event) => setCriteria((current) => current.map((text, at) => (at === index ? event.target.value : text)))}
                  value={criterion}
                />
                <IconButton
                  icon="x"
                  label={`Remove criterion ${index + 1}`}
                  onClick={() => setCriteria((current) => current.filter((_, at) => at !== index))}
                  size="sm"
                  tooltip={false}
                />
              </li>
            ))}
          </ol>
          {criteria.length < 10 ? (
            <Button icon="plus" onClick={() => setCriteria((current) => [...current, ''])} size="sm" variant="ghost">
              Add criterion
            </Button>
          ) : null}
        </fieldset>
      ) : null}
      {labels.length ? (
        <div className="aw-newtask-labels">
          <span className="aw-field__label" id="new-work-item-labels">
            Labels
          </span>
          <ul aria-labelledby="new-work-item-labels" className="aw-labels">
            {labels.map((label) => (
              <li className="aw-label aw-newtask-label" key={label.id}>
                <span aria-hidden className="aw-label__dot" style={{ backgroundColor: label.color }} />
                <span className="aw-label__name">{label.name}</span>
                <IconButton
                  icon="x"
                  label={`Remove label ${label.name}`}
                  onClick={() => setLabels((current) => current.filter((other) => other.id !== label.id))}
                  size="sm"
                  tooltip={false}
                />
              </li>
            ))}
          </ul>
        </div>
      ) : null}
      {showType || showPriority ? (
        <div className="aw-form__grid">
          {showType ? (
            <SelectField id="new-work-item-type" label="Type" onChange={(event) => setTypeId(event.target.value)} value={typeId}>
              {workflow.types.map((type) => (
                <option key={type.id} value={type.id}>
                  {type.name}
                </option>
              ))}
            </SelectField>
          ) : null}
          {showPriority ? (
            <SelectField
              id="new-work-item-priority"
              label="Priority"
              onChange={(event) => setPriority(event.target.value as WorkItemPriority)}
              prefix={<PriorityIcon decorative priority={priority} />}
              value={priority}
            >
              {workItemPriorities.map((item) => (
                <option key={item.value} value={item.value}>
                  {item.label}
                </option>
              ))}
            </SelectField>
          ) : null}
        </div>
      ) : null}
      {offline ? (
        <Banner tone="offline">No connection. This task is saved here and will be created when you’re back online.</Banner>
      ) : mutation.isError ? (
        <Banner tone="danger">{describeError(mutation.error).message}</Banner>
      ) : null}
    </Dialog>
  )
}
