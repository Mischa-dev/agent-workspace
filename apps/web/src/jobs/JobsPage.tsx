import { useState } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { Link, useNavigate } from 'react-router-dom'

import { invalidateOps, newRequestId, opQuery } from '../api/ops'
import { here } from '../app/href'
import { toastError } from '../app/mutations'
import { useWorkspaceId } from '../app/workspace'
import { automationKeys, deleteRule, runRule, updateRule } from '../automations/api'
import { describeSchedule, type Schedule } from '../automations/schedule'
import { sendConversationMessage } from '../conversations/api'
import type { ConversationKind } from '../conversations/types'
import { openDm } from '../direct/api'
import { AskAgent } from '../pieces/AskAgent'
import { projectLocationHref } from '../projects/locations'
import { projectSettingsHref } from '../settings/paths'
import { deviceTimeZone } from '../settings/timeZones'
import { useShellPage } from '../shell/shellStore'
import {
  Avatar,
  Button,
  ConfirmDialog,
  EmptyState,
  ErrorState,
  Icon,
  IconButton,
  ListSkeleton,
  Menu,
  PageHeader,
  Row,
  RowList,
  Section,
  StatusChip,
  formatFullDate,
  formatRelative,
  showToast,
  type MenuEntry,
} from '../ui'
import { JobDialog } from './JobDialog'
import { READY_MADE, fixText, jobMark, lastRunHref, asksOnly, type Job, type ReadyMade } from './jobModel'
import './jobs.css'

const lowerFirst = (text: string) => text.charAt(0).toLowerCase() + text.slice(1)

type Open = { dialog: 'new'; ready?: ReadyMade } | { dialog: 'edit' | 'delete' | 'fix'; job: Job }

/**
 * Standing jobs (AWD-353): what agents do on a schedule, in one place. A job
 * is a rule of the project (or your own space) it lives in; here they stand
 * together with how each one last went, and one that failed can be handed to
 * an agent to fix with one tap.
 */
export function JobsPage() {
  const workspaceId = useWorkspaceId() ?? undefined
  const queryClient = useQueryClient()
  const navigate = useNavigate()
  const list = useQuery({
    ...opQuery('automation_job_list', {}, { workspaceId }),
    // An agent at work finishes on its own; look again while one is.
    refetchInterval: (query) => (query.state.data?.jobs.some((job) => job.state === 'working') ? 15_000 : false),
  })
  const [open, setOpen] = useState<Open | null>(null)
  const [asked, setAsked] = useState<ReadonlySet<string>>(() => new Set())
  useShellPage({ home: true, mainClassName: 'aw-main--page' })

  const refresh = async (job?: Job) => {
    await Promise.all([
      invalidateOps(queryClient, ['automation_job_list'], workspaceId),
      job ? queryClient.invalidateQueries({ queryKey: automationKeys.rules(job.space.id) }) : null,
    ])
  }
  const toggle = useMutation({
    mutationFn: (job: Job) => updateRule(job.space.id, job, { enabled: !job.enabled }),
    onSuccess: (_rule, job) => showToast({ title: job.enabled ? `${job.name} is off` : `${job.name} is on` }),
    onError: (error) => toastError('The job didn’t change', error),
    onSettled: (_rule, _error, job) => refresh(job),
  })
  const run = useMutation({
    mutationFn: (job: Job) => runRule(job.space.id, job.id),
    onSuccess: (result, job) =>
      result.state === 'failed'
        ? showToast({ tone: 'danger', title: `${job.name} failed`, description: result.detail ?? undefined })
        : showToast({ tone: 'success', title: job.asks ? `Asked ${job.asks.name}` : `Started ${job.name}` }),
    onError: (error) => toastError('The job didn’t start', error),
    onSettled: (_result, _error, job) => refresh(job),
  })
  const remove = useMutation({
    mutationFn: (job: Job) => deleteRule(job.space.id, job.id),
    onSuccess: () => showToast({ title: 'Job deleted' }),
    onError: (error) => toastError('The job wasn’t deleted', error),
    onSettled: async (_result, _error, job) => {
      setOpen(null)
      await refresh(job)
    },
  })
  // Asked where the job asks, so the fix and the job stay in one conversation.
  const fix = useMutation({
    mutationFn: async (job: Job) => {
      const who = job.asks!
      const conversationId = job.conversation?.id ?? (await openDm(who.id, workspaceId))
      await sendConversationMessage({
        conversationId,
        kind: (job.conversation?.kind ?? 'dm') as ConversationKind,
        content: { version: 1, nodes: [{ type: 'mention', actorId: who.id }, { type: 'text', text: ` ${fixText(job)}` }] },
        idempotencyKey: newRequestId(),
      })
      return conversationId
    },
    onSuccess: (conversationId, job) => {
      setAsked((current) => new Set(current).add(job.id))
      const place = job.conversation
      const href = place?.spaceId
        ? projectLocationHref(place.spaceId, { kind: place.kind === 'thread' ? 'thread' : 'channel', conversationId })
        : here(`/messages/${encodeURIComponent(conversationId)}`)
      showToast({ title: `Asked ${job.asks?.name} to fix it`, tone: 'success', action: { label: 'Open', onSelect: () => void navigate(href) } })
    },
    onError: (error) => toastError('It wasn’t asked', error),
  })

  const jobs = list.data?.jobs ?? []
  const zone = deviceTimeZone()
  const make: MenuEntry[] = [
    ...READY_MADE.map((ready) => ({ label: ready.name, onSelect: () => setOpen({ dialog: 'new', ready }) })),
    { separator: true },
    { label: 'Something else…', icon: 'pencil', onSelect: () => setOpen({ dialog: 'new' }) },
  ]
  const menu = (job: Job): MenuEntry[] => [
    ...(job.canEdit
      ? [
          asksOnly(job)
            ? { label: 'Edit', icon: 'pencil' as const, onSelect: () => setOpen({ dialog: 'edit', job }) }
            : { label: 'Edit in project settings', icon: 'settings' as const, onSelect: () => void navigate(projectSettingsHref(job.space.id, 'automations')) },
          { label: 'Run now', icon: 'play' as const, disabled: !job.enabled, onSelect: () => run.mutate(job) },
        ]
      : []),
    ...(job.canManage
      ? [
          { label: job.enabled ? 'Turn off' : 'Turn on', icon: job.enabled ? ('stop' as const) : ('play' as const), disabled: !job.enabled && !job.canEdit, onSelect: () => toggle.mutate(job) },
          { separator: true as const },
          { label: 'Delete', icon: 'trash' as const, danger: true, onSelect: () => setOpen({ dialog: 'delete', job }) },
        ]
      : []),
  ]

  return (
    <div className="aw-page aw-jobs">
      <PageHeader
        actions={
          jobs.length ? (
            <Menu
              items={make}
              label="New job"
              placement="bottom-end"
              trigger={
                <Button icon="plus" variant="primary">
                  New job
                </Button>
              }
            />
          ) : null
        }
        icon="clock"
        title="Standing jobs"
      />
      {list.isPending ? <ListSkeleton label="Loading jobs" rows={3} /> : null}
      {list.isError ? <ErrorState error={list.error} onRetry={() => void list.refetch()} title="Your jobs didn’t load" /> : null}
      {jobs.length ? (
        <RowList flat label="Standing jobs">
          {jobs.map((job) => (
            <JobRow
              asked={asked.has(job.id)}
              fixing={fix.isPending && fix.variables?.id === job.id}
              job={job}
              key={job.id}
              menu={menu(job)}
              onFix={() => (job.asks ? fix.mutate(job) : setOpen({ dialog: 'fix', job }))}
              onRun={job.canEdit && job.enabled ? () => run.mutate(job) : undefined}
              running={run.isPending && run.variables?.id === job.id}
              zone={zone}
            />
          ))}
        </RowList>
      ) : null}
      {list.isSuccess && !jobs.length ? (
        <>
          <EmptyState icon="clock" title="No standing jobs yet">
            A standing job is something an agent does for you on a schedule, such as telling you every morning what changed. Pick one to start with, or write your own.
          </EmptyState>
          <Section
            actions={
              <Button icon="pencil" onClick={() => setOpen({ dialog: 'new' })} size="sm">
                Write your own
              </Button>
            }
            id="ready-made-jobs"
            title="Ready to set up"
          >
            <RowList label="Ready to set up">
              {READY_MADE.map((ready) => (
                <Row
                  actions={
                    <Button aria-label={`Set up ${ready.name}`} onClick={() => setOpen({ dialog: 'new', ready })} size="sm">
                      Set up
                    </Button>
                  }
                  key={ready.id}
                  leading={
                    <span className="aw-row__tile">
                      <Icon name="clock" size={16} />
                    </span>
                  }
                  meta={
                    <span className="aw-wrap">
                      {ready.gives}, {lowerFirst(describeSchedule({ ...ready.schedule, timezone: zone }, zone))}
                    </span>
                  }
                  title={ready.name}
                />
              ))}
            </RowList>
          </Section>
        </>
      ) : null}
      {open?.dialog === 'new' || open?.dialog === 'edit' ? (
        <JobDialog
          job={open.dialog === 'edit' ? open.job : undefined}
          onClose={() => setOpen(null)}
          onSaved={() => {
            const job = open.dialog === 'edit' ? open.job : undefined
            setOpen(null)
            void refresh(job)
          }}
          ready={open.dialog === 'new' ? open.ready : undefined}
        />
      ) : null}
      {open?.dialog === 'fix' ? <AskAgent onClose={() => setOpen(null)} text={fixText(open.job)} title={`Fix “${open.job.name}”`} /> : null}
      {open?.dialog === 'delete' ? (
        <ConfirmDialog busy={remove.isPending} confirmLabel="Delete job" onClose={() => setOpen(null)} onConfirm={() => remove.mutate(open.job)} open title={`Delete ${open.job.name}?`}>
          It stops for good. What agents already answered stays in the conversation.
        </ConfirmDialog>
      ) : null}
    </div>
  )
}

function JobRow({
  asked,
  fixing,
  job,
  menu,
  onFix,
  onRun,
  running,
  zone,
}: {
  asked: boolean
  fixing: boolean
  job: Job
  menu: MenuEntry[]
  onFix: () => void
  onRun?: () => void
  running: boolean
  zone: string
}) {
  const mark = jobMark(job)
  const href = lastRunHref(job)
  const place = job.space.yours ? 'Your messages' : job.conversation?.name && job.conversation.kind === 'channel' ? `#${job.conversation.name} in ${job.space.name}` : job.space.name
  const last = job.lastRun ? (job.state === 'working' ? `Started ${formatRelative(job.lastRun.at)}` : `Last ran ${formatRelative(job.lastRun.at)}`) : null
  return (
    <Row
      actions={menu.length ? <Menu items={menu} label={`Actions for ${job.name}`} placement="bottom-end" trigger={<IconButton icon="more" label={`Actions for ${job.name}`} size="sm" tooltip={false} />} /> : null}
      className={`aw-job is-${job.state}`}
      leading={
        job.asks ? (
          <Avatar kind="agent" name={job.asks.name} seed={job.asks.id} size={32} working={job.state === 'working'} />
        ) : (
          <span className="aw-row__tile">
            <Icon name="clock" size={16} />
          </span>
        )
      }
      meta={
        <span className="aw-row__metaline aw-wrap">
          <span title={job.enabled && job.nextRunAt ? `Next ${formatFullDate(job.nextRunAt)}` : undefined}>{describeSchedule(job.schedule as Omit<Schedule, 'kind'>, zone)}</span>
          {job.asks ? <span>{job.asks.name}</span> : null}
          {place ? <span>{place}</span> : null}
          {last ? <span title={formatFullDate(job.lastRun?.at)}>{href ? <Link to={href}>{last}</Link> : last}</span> : null}
        </span>
      }
      title={
        <span className="aw-row__titleline">
          {job.name}
          {mark ? <StatusChip tone={mark.tone}>{mark.label}</StatusChip> : null}
        </span>
      }
    >
      {job.state === 'failed' ? (
        <div className="aw-job__problem">
          <p>{job.problem ?? 'It didn’t finish.'}</p>
          <div className="aw-job__fixes">
            <Button busy={fixing} disabled={asked} icon={asked ? 'check' : undefined} onClick={onFix} size="sm">
              {asked ? `Asked ${job.asks?.name}` : job.asks ? `Ask ${job.asks.name} to fix this` : 'Ask an agent to fix this'}
            </Button>
            {onRun ? (
              <Button busy={running} onClick={onRun} size="sm" variant="ghost">
                Run again
              </Button>
            ) : null}
          </div>
        </div>
      ) : null}
    </Row>
  )
}
