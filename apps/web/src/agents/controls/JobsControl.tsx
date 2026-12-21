import { useState, type FormEvent } from 'react'

import { useDirectOverview } from '../../direct/api'
import {
  Banner,
  Button,
  ConfirmDialog,
  Dialog,
  EmptyState,
  IconButton,
  ListSkeleton,
  Menu,
  Row,
  RowList,
  SelectField,
  StatusChip,
  TextArea,
  TextField,
  describeError,
  formatFullDate,
  formatRelative,
  plainPreview,
  showToast,
} from '../../ui'
import { useQuery } from '@tanstack/react-query'
import { useWorkspaceId } from '../../app/workspace'
import { askComputer, controlKey, saidBy, useChangeControl, useControl } from './ask'
import { Answered, NotSaved } from './ControlPart'
import type { Job, Jobs } from './model'
import { USUAL_TIMES, scheduleWords } from './schedule'

/** The change a job's answer makes to the list on screen. */
function fold(now: Jobs | undefined, answer: unknown): Jobs | undefined {
  if (!now) return undefined
  const { job, removed } = answer as { job?: Job; removed?: string }
  if (removed) return { ...now, jobs: now.jobs.filter((known) => known.id !== removed) }
  if (!job) return undefined
  return { ...now, jobs: now.jobs.some((known) => known.id === job.id) ? now.jobs.map((known) => (known.id === job.id ? job : known)) : [...now.jobs, job] }
}

/** What it does by itself, and when: the jobs its own program keeps. */
export function JobsControl({ account, name, readOnly }: { account: string; name: string; readOnly: boolean }) {
  const asked = useControl(account, 'jobs')
  const [editing, setEditing] = useState<Job | 'new' | null>(null)
  const [removing, setRemoving] = useState<Job | null>(null)
  const change = useChangeControl(account, 'jobs', fold)
  const act = (job: Job, what: 'pause' | 'resume' | 'run', said: string) =>
    change.mutate({ do: what, id: job.id }, { onSuccess: () => showToast({ tone: 'success', title: said }) })
  return (
    <Answered asked={asked} label="Asking its computer for its jobs">
      {(part) => (
        <div className="aw-control__form">
          {part.jobs.length ? (
            <RowList label={`${name}’s scheduled jobs`}>
              {part.jobs.map((job) => {
                const title = job.name || plainPreview(job.prompt).slice(0, 80) || 'A job'
                return (
                  <Row
                    actions={
                      readOnly ? null : (
                        <Menu
                          items={[
                            { label: 'Change…', icon: 'pencil', onSelect: () => setEditing(job) },
                            { label: 'Run now', icon: 'retry', disabled: change.isPending, onSelect: () => act(job, 'run', `${title} is starting`) },
                            job.paused
                              ? { label: 'Resume', icon: 'circle-check', disabled: change.isPending, onSelect: () => act(job, 'resume', `${title} resumed`) }
                              : { label: 'Pause', icon: 'stop', disabled: change.isPending, onSelect: () => act(job, 'pause', `${title} paused`) },
                            { separator: true },
                            { label: 'Remove…', icon: 'trash', danger: true, onSelect: () => setRemoving(job) },
                          ]}
                          label={`${title} actions`}
                          placement="bottom-end"
                          trigger={<IconButton icon="more" label={`${title} actions`} size="sm" />}
                        />
                      )
                    }
                    aside={
                      job.paused ? <StatusChip>Paused</StatusChip> : job.lastFailed ? <StatusChip tone="danger">Failed last time</StatusChip> : null
                    }
                    key={job.id}
                    meta={
                      <span className="aw-row__metaline aw-wrap">
                        <span>{scheduleWords(job.schedule)}</span>
                        {job.nextRunAt ? <span title={formatFullDate(job.nextRunAt)}>next {formatRelative(job.nextRunAt)}</span> : null}
                        {job.lastFailed && job.lastProblem ? <span>{job.lastProblem}</span> : null}
                      </span>
                    }
                    title={title}
                  />
                )
              })}
            </RowList>
          ) : (
            <EmptyState icon="clock" title={`${name} does nothing by itself yet`}>
              {readOnly ? 'Jobs made on its computer show up here.' : 'Give it something to do every morning, every hour or once.'}
            </EmptyState>
          )}
          {part.more ? <p className="aw-quiet">There are more on its computer than fit here.</p> : null}
          <NotSaved error={removing || editing ? null : change.error} />
          {readOnly ? null : (
            <div>
              <Button icon="plus" onClick={() => setEditing('new')}>
                New job
              </Button>
            </div>
          )}
          {editing ? (
            <JobDialog
              account={account}
              job={editing === 'new' ? null : editing}
              key={editing === 'new' ? 'new' : editing.id}
              name={name}
              onClose={() => {
                setEditing(null)
                change.reset()
              }}
              save={change}
            />
          ) : null}
          <ConfirmDialog
            busy={change.isPending}
            confirmLabel="Remove"
            error={change.isError ? saidBy(change.error, describeError) : null}
            onClose={() => {
              setRemoving(null)
              change.reset()
            }}
            onConfirm={() => removing && change.mutate({ do: 'remove', id: removing.id }, { onSuccess: () => setRemoving(null) })}
            open={removing !== null}
            title={`Remove ${removing?.name || 'this job'}?`}
          >
            {name} stops doing it. What it already wrote stays.
          </ConfirmDialog>
        </div>
      )}
    </Answered>
  )
}

const TYPED = 'typed'

function JobDialog({
  account,
  job,
  name,
  onClose,
  save,
}: {
  account: string
  job: Job | null
  name: string
  onClose: () => void
  save: ReturnType<typeof useChangeControl<'jobs'>>
}) {
  const workspaceId = useWorkspaceId() ?? undefined
  // The list has the start of each prompt; its whole text is asked for once.
  const whole = useQuery({
    queryKey: controlKey(workspaceId, account, `job:${job?.id ?? ''}`),
    queryFn: ({ signal }) => askComputer<{ job: Job }>(account, 'controls_get', { part: 'jobs', id: job?.id }, { signal, workspaceId }),
    enabled: job !== null,
    gcTime: 0,
    retry: false,
  })
  const overview = useDirectOverview()
  const dm = overview.data?.conversations.find((chat) => chat.kind === 'dm' && chat.members.some((member) => member.id === account))
  const [title, setTitle] = useState(job?.name ?? '')
  const [typedPrompt, setPrompt] = useState<string | null>(null)
  const prompt = typedPrompt ?? whole.data?.job.prompt ?? ''
  const known = USUAL_TIMES.some((time) => time.value === job?.schedule)
  const [when, setWhen] = useState(job ? (known ? job.schedule : TYPED) : USUAL_TIMES[1].value)
  const [typed, setTyped] = useState(job && !known ? job.schedule : '')
  const [post, setPost] = useState(true)
  const schedule = when === TYPED ? typed : when
  const waiting = job !== null && !whole.data
  const submit = (event: FormEvent) => {
    event.preventDefault()
    if (!prompt.trim() || !schedule.trim() || save.isPending || waiting) return
    save.mutate(
      job
        ? { do: 'change', id: job.id, name: title, prompt, schedule }
        : { do: 'create', name: title, prompt, schedule, ...(post && dm ? { conversationId: dm.id } : {}) },
      {
        onSuccess: () => {
          showToast({ tone: 'success', title: job ? 'Job saved' : 'Job added' })
          onClose()
        },
      },
    )
  }
  return (
    <Dialog
      dirty={typedPrompt !== null}
      footer={
        <>
          <Button disabled={save.isPending} onClick={onClose}>
            Cancel
          </Button>
          <Button busy={save.isPending} disabled={waiting || !prompt.trim() || !schedule.trim()} type="submit" variant="primary">
            {job ? 'Save' : 'Add job'}
          </Button>
        </>
      }
      onClose={onClose}
      onSubmit={submit}
      open
      title={job ? 'Change job' : `New job for ${name}`}
    >
      {waiting ? (
        whole.isError ? (
          <Banner onRetry={() => void whole.refetch()} tone="danger">
            {saidBy(whole.error, describeError)}
          </Banner>
        ) : (
          <ListSkeleton label="Asking its computer for the job" rows={2} />
        )
      ) : (
        <div className="aw-control__form">
          <TextArea
            id="job-prompt"
            label="What it should do"
            onChange={(event) => setPrompt(event.target.value)}
            placeholder="For example: read what came in overnight and tell me what needs me."
            required
            rows={4}
            value={prompt}
          />
          <SelectField hint="In its computer’s own time." id="job-when" label="When" onChange={(event) => setWhen(event.target.value)} value={when}>
            {USUAL_TIMES.map((time) => (
              <option key={time.value} value={time.value}>
                {time.label}
              </option>
            ))}
            <option value={TYPED}>Another time…</option>
          </SelectField>
          {when === TYPED ? (
            <TextField
              hint="Such as “every 2h”, “30m” for once in half an hour, or “0 18 * * 5” for Fridays at 6 PM."
              id="job-schedule"
              label="The time"
              onChange={(event) => setTyped(event.target.value)}
              required
              spellCheck={false}
              value={typed}
            />
          ) : null}
          <TextField id="job-name" label="Name (optional)" maxLength={200} onChange={(event) => setTitle(event.target.value)} value={title} />
          {!job ? (
            <SelectField
              id="job-post"
              label="What it finds"
              onChange={(event) => setPost(event.target.value === 'dm')}
              value={post && dm ? 'dm' : 'keep'}
              hint={dm ? undefined : `Write to ${name} once and it can also post it in your messages.`}
            >
              {dm ? <option value="dm">Post it in my messages with {name}</option> : null}
              <option value="keep">Keep it on its computer</option>
            </SelectField>
          ) : null}
          <NotSaved error={save.error} />
        </div>
      )}
    </Dialog>
  )
}
