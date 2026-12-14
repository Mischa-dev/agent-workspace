import { useMutation, useQueryClient } from '@tanstack/react-query'
import { useState } from 'react'
import { Link } from 'react-router-dom'

import { queryKeys } from '../api/queryKeys'
import { toastError } from '../app/mutations'
import { threadHref } from '../launch/launchModel'
import { RequestReview } from '../pieces/RequestReview'
import { ActivityRow, Banner, Button, ButtonLink, Decision, Icon, PageHeader, Section, StatusChip, eventLabel, showToast } from '../ui'
import { RunContext } from './RunContext'
import { RunDiff } from './RunDiff'
import { cancelRun, listRunActivities, markRunNotStarted, runKeys, type RunActivity, type RunView } from './api'
import {
  activityView,
  causeLabel,
  costText,
  formatTokens,
  hostLabel,
  isLiveRun,
  livenessLabel,
  planMark,
  runDuration,
  runStatus,
  runTitle,
} from './runModel'

const CHECKS: Record<string, string> = { success: 'checks passed', failure: 'checks failing', pending: 'checks running' }
const REVIEW: Record<string, string> = { approved: 'approved', changes_requested: 'changes requested', pending: 'waiting for review' }

/** "Open · checks passing · approved"; states nobody knows yet are left out. */
function pullRequestLine(pullRequest: RunView['pullRequests'][number]) {
  const state = pullRequest.draft ? 'Draft' : pullRequest.state.charAt(0).toUpperCase() + pullRequest.state.slice(1)
  return [state, CHECKS[pullRequest.checksState], REVIEW[pullRequest.reviewState]].filter(Boolean).join(' · ')
}

const STOP_TITLE: Partial<Record<RunView['state'], string>> = {
  failed: 'The run failed.',
  refused: 'The host refused the run.',
  interrupted: 'The run was interrupted.',
  cancelled: 'The run was stopped.',
}

// The open request has just moved to Past requests. Replace its focused
// receipt in place unless the reader has already moved to another control.
function focusReceipt(element: HTMLDivElement | null) {
  if (element && document.activeElement === document.body) element.focus()
}

/**
 * A run that a host or the agent itself reports (A1.5): its state and
 * whether it is still reporting, what it waits on, its plan, what it did,
 * the requests it raised, what it produced and what it used.
 */
export function ReportedRun({
  files,
  now,
  onRefresh,
  run,
  usage,
}: {
  files: boolean
  now: number
  onRefresh: () => void
  run: RunView
  usage: boolean
}) {
  const queryClient = useQueryClient()
  const [answeredId, setAnsweredId] = useState<string | null>(null)
  const status = runStatus(run.state)
  const live = isLiveRun(run.state)
  const quiet = livenessLabel(run, now)
  const refresh = () => {
    void queryClient.invalidateQueries({ queryKey: runKeys.view(run.id) })
    void queryClient.invalidateQueries({ queryKey: runKeys.lists })
  }
  const stop = useMutation({
    mutationFn: () => cancelRun(run.id),
    onSuccess: () => {
      showToast({ title: 'Asked the run to stop' })
      refresh()
    },
    onError: (error) => toastError('The run wasn’t stopped', error),
  })
  const notStarted = useMutation({
    mutationFn: () => markRunNotStarted(run.id),
    onSuccess: refresh,
    onError: (error) => toastError('The run wasn’t marked', error),
  })

  const duration = runDuration(run, now)
  const cost = usage ? costText(run.cost, run.currency, run.costConfidence) : null
  const summary = [run.agentName, run.hostName ? hostLabel(run) : null, duration ? (live ? `${duration} so far` : duration) : null, cost?.text].filter(Boolean)
  const title = runTitle(run)
  const details = []
  if (run.taskTitle && !title.includes(run.taskTitle)) details.push({ label: 'Task', value: run.taskTitle })
  if (!run.hostName) details.push({ label: 'Host', value: hostLabel(run) })
  details.push({ label: 'Why', value: causeLabel(run) })

  const pending = run.requests.filter((request) => request.status === 'open')
  const settled = run.requests.filter((request) => request.status !== 'open')
  const primary = pending.find((request) => request.id === run.waitingOnRequestId) ?? pending.at(-1)
  const prompts = primary ? [primary, ...pending.filter((request) => request !== primary)] : []
  const answered = (id: string, threadId?: string | null) => {
    setAnsweredId(id)
    refresh()
    void queryClient.invalidateQueries({ queryKey: queryKeys.inbox })
    if (threadId && run.projectId) {
      void queryClient.invalidateQueries({ queryKey: queryKeys.timeline(run.projectId, threadId, false) })
    }
  }
  const waitingId = run.waitingOnRequestId
  const waiting = run.waitingOnTitle && !pending.some((request) =>
    waitingId ? request.id === waitingId : request.title === run.waitingOnTitle,
  )
  const showReceipt = answeredId && !pending.some((request) => request.id === answeredId) && !(waiting && waitingId === answeredId)
  const statusLine = live ? run.statusLine : run.outcomeSummary
  const repeated = statusLine === run.waitingOnTitle || statusLine === run.failureReason || pending.some((request) => request.title === statusLine)
  const stoppable = live && run.state !== 'cancel_requested'
  return (
    <>
      <PageHeader
        actions={
          <div className="aw-runs__actions">
            {quiet ? <StatusChip tone={quiet.tone}>{quiet.label}</StatusChip> : null}
            <StatusChip icon={status.icon} spin={status.spin} tone={status.tone}>
              {run.state === 'waiting' && (prompts.length || waiting) ? 'Waiting' : status.label}
            </StatusChip>
            {stoppable ? (
              <Button busy={stop.isPending} icon="stop" onClick={() => stop.mutate()} size="sm">
                Stop
              </Button>
            ) : null}
            {run.externalUrl ? (
              <a className="aw-btn aw-btn--secondary aw-btn--sm" href={run.externalUrl} rel="noreferrer" target="_blank">
                <Icon name="external" size={14} />
                <span className="aw-btn__label">Open session</span>
              </a>
            ) : null}
          </div>
        }
        icon="activity"
        title={title}
      >
        {summary.join(' · ')}
      </PageHeader>
      {run.state === 'start_uncertain' ? (
        <Banner
          action={
            <div className="aw-runs__actions">
              <Button icon="retry" onClick={onRefresh} size="sm">
                Check again
              </Button>
              <Button busy={notStarted.isPending} onClick={() => notStarted.mutate()} size="sm">
                Mark as not started
              </Button>
            </div>
          }
          title="The host didn’t say whether the run started."
          tone="warning"
        >
          If it never started, mark it so it can be started again.
        </Banner>
      ) : null}
      {showReceipt ? <Banner key={answeredId} ref={focusReceipt} tabIndex={-1} tone="success">Answer sent</Banner> : null}
      {waiting && run.waitingOnTitle ? (
        waitingId ? (
          <RequestReview
            heading="Waiting on an answer"
            key={waitingId}
            onAnswered={() => answered(waitingId, run.conversationId)}
            summary={{ id: waitingId, title: run.waitingOnTitle }}
          />
        ) : <Decision context="Waiting on an answer" title={run.waitingOnTitle} />
      ) : null}
      {/* A run can have a long history of requests. Read one set of options
          on arrival, then others only when the reader expands them. */}
      {prompts.map((request) => (
        <RequestReview
          defer={Boolean(waiting && waitingId) || request !== primary}
          heading={
            <div className="aw-runs__actions">
              {eventLabel(request.kind)}
              {request.conversationId && run.projectId ? (
                <ButtonLink icon="message" size="sm" to={threadHref(run.projectId, request.conversationId)} variant="ghost">
                  Open request in thread
                </ButtonLink>
              ) : null}
            </div>
          }
          key={request.id}
          onAnswered={() => answered(request.id, request.conversationId)}
          summary={request}
        />
      ))}
      {run.failureReason ? (
        <Banner tone={STOP_TITLE[run.state] ? 'danger' : 'warning'} title={STOP_TITLE[run.state] ?? 'The run hit a problem.'}>
          {run.failureReason}
        </Banner>
      ) : null}
      {run.gapCount > 0 ? (
        <Banner tone="info">
          {run.gapCount === 1 ? 'One stretch of this run wasn’t reported' : `${run.gapCount} stretches of this run weren’t reported`}, so its timeline has gaps.
        </Banner>
      ) : null}
      {statusLine && !repeated ? <p className="aw-runs__status">{statusLine}</p> : null}
      <RunContext
        details={details}
        run={run}
        showThread={!pending.some((request) => request.conversationId === run.conversationId)}
      />
      {run.pullRequests.length ? (
        <Section id="run-pull-requests" title="Pull requests">
          <ul className="aw-runs__results">
            {run.pullRequests.map((pullRequest) => (
              <li key={pullRequest.id}>
                <a href={pullRequest.url} rel="noreferrer" target="_blank">
                  {pullRequest.repository}#{pullRequest.number} {pullRequest.title}
                </a>{' '}
                <span className="aw-runs__quiet">{pullRequestLine(pullRequest)}</span>
              </li>
            ))}
          </ul>
        </Section>
      ) : null}
      {files && run.files !== null && (!live || run.files.length > 0 || run.changesTruncated) ? (
        <Section id="run-files" title="Files changed">
          <RunDiff
            live={live}
            run={{
              agentName: run.agentName ?? 'the agent',
              baseCommit: null,
              changesTruncated: run.changesTruncated,
              files: run.files,
              id: run.id,
              publishedCommit: null,
            }}
          />
        </Section>
      ) : null}
      {run.results.length ? (
        <Section id="run-results" title="What it produced">
          <ul className="aw-runs__results">
            {run.results.map((result, index) => {
              const label = result.title ?? (result.number ? `#${result.number}` : (result.branch ?? result.id ?? result.url ?? result.kind))
              return (
                <li key={`${result.kind}-${index}`}>
                  <span className="aw-runs__resultkind">{result.kind.replaceAll('_', ' ')}</span>{' '}
                  {result.url ? (
                    <a href={result.url} rel="noreferrer" target="_blank">
                      {label}
                    </a>
                  ) : (
                    <code>{label}</code>
                  )}
                </li>
              )
            })}
          </ul>
        </Section>
      ) : null}
      {run.plan?.length ? (
        <Section id="run-plan" title="Plan">
          <ol className="aw-runs__plan">
            {run.plan.map((item, index) => {
              const mark = planMark(item.status)
              return (
                <li className={`aw-runs__planitem aw-runs__planitem--${item.status ?? 'pending'}`} key={`${index}-${item.title}`}>
                  <Icon label={mark.label} name={mark.icon} size={14} />
                  <span>{item.title}</span>
                </li>
              )
            })}
          </ol>
        </Section>
      ) : null}
      {settled.length ? (
        <Section id="run-requests" title="Past requests">
          <ul className="aw-runs__requests">
            {settled.map((request) => (
              <li key={request.id}>
                <StatusChip tone="muted">{eventLabel(request.status)}</StatusChip>{' '}
                {request.conversationId && run.projectId ? (
                  <Link to={threadHref(run.projectId, request.conversationId)}>{request.title}</Link>
                ) : (
                  request.title
                )}
              </li>
            ))}
          </ul>
        </Section>
      ) : null}
      <Section id="run-activity" title="What it did">
        <Timeline run={run} />
      </Section>
      {usage ? (
        <Section id="run-usage" title="Tokens and cost">
          <UsageTable live={live} run={run} />
        </Section>
      ) : null}
    </>
  )
}

/** The run's activities, oldest first; earlier ones load on request. */
function Timeline({ run }: { run: RunView }) {
  const [earlier, setEarlier] = useState<RunActivity[]>([])
  const [loading, setLoading] = useState(false)
  const [failed, setFailed] = useState(false)
  const firstShown = run.activities[0]?.seq ?? Number.MAX_SAFE_INTEGER
  const hidden = Math.max(0, run.hiddenActivities - earlier.length)
  const loadEarlier = async () => {
    setLoading(true)
    setFailed(false)
    try {
      const page = await listRunActivities(run.id, earlier.at(-1)?.seq ?? 0)
      setEarlier((loaded) => [...loaded, ...page.activities.filter((activity) => activity.seq < firstShown)])
    } catch {
      setFailed(true)
    } finally {
      setLoading(false)
    }
  }
  const activities = [...earlier, ...run.activities]
  if (activities.length === 0) return <p className="aw-runs__quiet">The run hasn’t reported anything yet.</p>
  // Keep the time of the interruption. Its full question is already above
  // the log. A distinct summary supplied by the agent is still evidence.
  const questions = new Map(run.requests.map((request) => [request.title, request.kind]))
  return (
    <>
      {failed ? (
        <Banner onRetry={() => void loadEarlier()} title="Earlier activities didn’t load." tone="danger" />
      ) : hidden > 0 ? (
        <p className="aw-runs__quiet">
          {hidden === 1 ? 'One earlier activity isn’t shown.' : `${hidden.toLocaleString()} earlier activities aren’t shown.`}{' '}
          <Button busy={loading} onClick={() => void loadEarlier()} size="sm" variant="ghost">
            Show earlier
          </Button>
        </p>
      ) : null}
      <ol className="aw-runsteps">
        {activities.map((activity) => {
          const view = activityView(activity)
          const kind = activity.kind === 'interrupt' ? questions.get(view.title) : undefined
          const label = kind === 'approval' ? 'Asked for approval' : kind === 'question' ? 'Asked a question' : null
          return (
            <li key={activity.seq}>
              <ActivityRow createdAt={activity.occurredAt} icon={view.icon} tone={view.tone}>
                {label ?? view.title}
              </ActivityRow>
            </li>
          )
        })}
      </ol>
    </>
  )
}

function UsageTable({ live, run }: { live: boolean; run: RunView }) {
  if (run.usageByModel.length === 0) {
    return <p className="aw-runs__quiet">{live ? 'The run hasn’t reported any tokens yet.' : 'The run didn’t report any tokens.'}</p>
  }
  const total = costText(run.cost, run.currency, run.costConfidence)
  return (
    <div className="aw-runs__tablewrap">
      <table className="aw-runs__table">
        <caption className="aw-sr-only">Tokens and cost per model</caption>
        <thead>
          <tr>
            <th scope="col">Model</th>
            <th scope="col">Input</th>
            <th scope="col">Cached</th>
            <th scope="col">Output</th>
            <th scope="col">Cost</th>
          </tr>
        </thead>
        <tbody>
          {run.usageByModel.map((row) => {
            const cost = costText(row.cost, row.currency, row.confidence)
            return (
              <tr key={row.model}>
                <th scope="row">{row.model}</th>
                <td>{formatTokens(row.inputTokens)}</td>
                <td>{formatTokens(row.cachedInputTokens)}</td>
                <td>{formatTokens(row.outputTokens)}</td>
                <td title={cost?.hint ?? undefined}>{cost?.text ?? 'Not known'}</td>
              </tr>
            )
          })}
        </tbody>
        {run.usageByModel.length > 1 ? (
          <tfoot>
            <tr>
              <th scope="row">Total</th>
              <td>{formatTokens(run.inputTokens)}</td>
              <td>{formatTokens(run.cachedInputTokens)}</td>
              <td>{formatTokens(run.outputTokens)}</td>
              <td title={total?.hint ?? undefined}>{total?.text ?? 'Not known'}</td>
            </tr>
          </tfoot>
        ) : null}
      </table>
      {run.costConfidence === 'estimated' ? (
        <p className="aw-runs__quiet">≈ marks a cost shared out from a usage window the host reported, not one reported for this run.</p>
      ) : null}
    </div>
  )
}
