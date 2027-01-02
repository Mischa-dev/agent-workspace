import { useQuery } from '@tanstack/react-query'
import type { ReactNode } from 'react'

import { isApiError } from '../../api/errors'
import { type OpInput, type OpOutput, callOp, opKey, opQuery } from '../../api/ops'
import { useInstantMutation } from '../../app/mutations'
import { Attachments } from '../../files/Attachments'
import { formatBytes, normalizeFiles } from '../../files/model'
import { Banner, Button, Icon, type IconName, Row, RowList, Section, countLabel, formatFullDate, formatRelative } from '../../ui'

type Updates = OpOutput<'server_update_list'>
type Update = NonNullable<Updates['open']>
type Change = Update['changes'][number]
type Decide = OpInput<'server_update_decide'>

const WHILE_WORKING = 3_000
const OTHERWISE = 30_000
/** The updater looks every minute, so this long without a word means it stopped. */
const QUIET_TOO_LONG = 10 * 60_000
/** Changes shown before the rest fold away. */
const SHOWN = 3

const SHORT = 12

/** The new version of the app that waits for a yes, or how it is going, and how the ones before it went. */
export function ServerUpdate({ workspaceId }: { workspaceId: string }) {
  const updates = useQuery({
    ...opQuery('server_update_list', {}, { workspaceId }),
    refetchInterval: (query) => (inHand(query.state.data?.open) ? WHILE_WORKING : OTHERWISE),
    // The app restarts in the middle of an update, and comes back.
    retry: (count, error) => !isApiError(error) || error.status >= 500 ? count < 3 : false,
  })
  const key = opKey('server_update_list', {}, workspaceId)
  const decide = useInstantMutation({
    mutationFn: (input: Decide) => callOp('server_update_decide', input, { workspaceId }),
    invalidate: () => [key],
    errorTitle: 'The update didn’t change',
  })
  const data = updates.data
  // Not for someone who doesn't run the server, and nothing to show on one
  // that is updated by hand.
  if (!data?.updater) return null
  const answer = (update: Update, approved: boolean) =>
    decide.mutate({ updateId: update.id, commit: update.commit, accepts: update.asks, approved })
  const last = data.past[0]
  const quiet = updates.dataUpdatedAt - Date.parse(data.updater.seenAt) > QUIET_TOO_LONG
  return (
    <>
      {quiet && data.open?.state !== 'working' ? (
        <Banner title="Updates have stopped." tone="warning">
          The program that puts new versions live was last heard from {formatRelative(data.updater.seenAt)}. Look at agent-workspace-updater on the server.
        </Banner>
      ) : null}
      {data.open ? (
        <OpenUpdate busy={decide.isPending} onAnswer={answer} update={data.open} />
      ) : last && last.state !== 'live' ? (
        <Trouble busy={decide.isPending} onAgain={() => answer(last, true)} update={last} />
      ) : null}
      {data.past.length ? <Past updates={data.past} /> : null}
    </>
  )
}

const inHand = (update: Updates['open'] | undefined) => Boolean(update && (update.state === 'working' || update.approvedAt || !update.asks.length))

function OpenUpdate({ busy, onAnswer, update }: { busy: boolean; onAnswer: (update: Update, approved: boolean) => void; update: Update }) {
  const working = update.state === 'working'
  const asked = update.asks.length > 0
  return (
    <Section
      description={working ? 'The app restarts on the way, so it is away for a moment.' : undefined}
      id="server-update-heading"
      title={working ? 'Going live' : asked && !update.approvedAt ? 'A new version is ready' : 'A new version goes live next'}
    >
      <div className="aw-serverupdate">
        {working ? <Progress update={update} /> : null}
        <Changes update={update} />
        {working ? null : <Facts update={update} />}
        <p className="aw-serverupdate__commit">
          {working ? 'This version: ' : 'You approve exactly this version: '}
          <code title={update.commit}>{update.commit.slice(0, SHORT)}</code>
          {update.codeAddress ? (
            <>
              {' · '}
              <a href={update.codeAddress} rel="noreferrer" target="_blank">
                See the code
              </a>
            </>
          ) : null}
        </p>
        {working ? null : update.approvedAt ? (
          <div className="aw-serverupdate__answer">
            <p aria-live="polite">
              <Icon name="circle-check" size={16} />
              <span title={formatFullDate(update.approvedAt)}>
                Approved by {update.approvedBy ?? 'someone who runs the server'} {formatRelative(update.approvedAt)}. It starts within a minute.
              </span>
            </p>
            <Button busy={busy} onClick={() => onAnswer(update, false)}>
              Take it back
            </Button>
          </div>
        ) : asked ? (
          <div className="aw-serverupdate__answer">
            <Button busy={busy} className="aw-serverupdate__approve" onClick={() => onAnswer(update, true)} variant="primary">
              Approve
            </Button>
          </div>
        ) : (
          <p>It is a safe one, so it goes live by itself within a minute.</p>
        )}
      </div>
    </Section>
  )
}

/** What changes for the people using the app: in someone's own words where there are some, else what it was merged as. */
function Changes({ update }: { update: Update }) {
  const { changes } = update
  if (!changes.length) return <p>Nobody listed what changes in it.</p>
  const rest = changes.slice(SHOWN)
  return (
    <>
      <ChangeList changes={changes.slice(0, SHOWN)} label="What changes" />
      {rest.length ? (
        <details className="aw-disclosure">
          <summary>{countLabel(rest.length, 'more change')}</summary>
          <ChangeList changes={rest} label="More that changes" />
        </details>
      ) : null}
    </>
  )
}

function ChangeList({ changes, label }: { changes: Change[]; label: string }) {
  return (
    <ul aria-label={label} className="aw-serverupdate__changes">
      {changes.map((change) => (
        <li key={change.commit}>
          <p>{change.words ?? change.title}</p>
          {change.words ? <p className="aw-serverupdate__title">{change.title}</p> : null}
          <Attachments files={normalizeFiles(change.pictures)} />
        </li>
      ))}
    </ul>
  )
}

type Fact = { icon: IconName; text: string; mark?: boolean }

/** What was looked at before asking. What needs a thought comes first and is marked. */
function facts(update: Update): Fact[] {
  const room = `${formatBytes(update.freeBytes)} free on the server`
  const all: Fact[] = [
    update.databaseChanges > 0
      ? { icon: 'triangle-alert', text: `It makes ${countLabel(update.databaseChanges, 'change')} to the database. The server can’t undo those by itself: if something is wrong, the backup is the way back.`, mark: true }
      : { icon: 'check', text: 'The database stays as it is. If the new version doesn’t work, the server goes back by itself.' },
    update.checks === 'green'
      ? { icon: 'check', text: 'Every check passed.' }
      : { icon: 'triangle-alert', text: update.checks === 'failed' ? 'Not every check passed.' : 'Nobody can say whether its checks passed.', mark: true },
    update.asks.includes('little_room') ? { icon: 'triangle-alert', text: `Only ${room}.`, mark: true } : { icon: 'check', text: `${room}.` },
    { icon: 'check', text: 'It was tried on this server’s own data. A backup is made before anything changes.' },
  ]
  return [...all.filter((fact) => fact.mark), ...all.filter((fact) => !fact.mark)]
}

function Facts({ update }: { update: Update }) {
  return (
    <ul aria-label="Before you approve" className="aw-serverupdate__facts">
      {facts(update).map((fact) => (
        <li className={fact.mark ? 'is-marked' : undefined} key={fact.text}>
          <Icon name={fact.icon} size={16} />
          <span>{fact.text}</span>
        </li>
      ))}
    </ul>
  )
}

const STEPS = [
  { id: 'backup', doing: 'Backing up' },
  { id: 'rehearse', doing: 'Trying it on the live data' },
  { id: 'switch', doing: 'Switching' },
  { id: 'check', doing: 'Checking that it works' },
]

function Progress({ update }: { update: Update }) {
  const back = update.step === 'go_back'
  const now = back ? STEPS.length : STEPS.findIndex((step) => step.id === update.step)
  const steps = [
    ...STEPS.map((step, index) => ({ ...step, state: index < now ? 'done' : index === now ? 'now' : 'next' })),
    ...(back ? [{ id: 'go_back', doing: 'It didn’t work. Going back to the version before', state: 'now' }] : []),
  ]
  return (
    <ol aria-label="How far it is" aria-live="polite" className="aw-serverupdate__steps">
      {steps.map((step) => (
        <li aria-current={step.state === 'now' ? 'step' : undefined} className={`is-${step.state}`} key={step.id}>
          {step.state === 'now' ? <Icon className="aw-spin" name="loader" size={16} /> : <Icon name={step.state === 'done' ? 'check' : 'unassigned'} size={16} />}
          <span>{step.doing}</span>
        </li>
      ))}
    </ol>
  )
}

const ENDED: Record<string, { title: string; text: string }> = {
  stopped: { title: 'The last update was stopped', text: 'The app runs the version it had before.' },
  went_back: { title: 'The last update was undone', text: 'The app runs the version it had before. A newer version is offered here when there is one.' },
  stuck: { title: 'The last update needs you', text: 'Somebody has to look at the server.' },
}

/** The last one didn't go live: what was found, and another try where that can help. */
function Trouble({ busy, onAgain, update }: { busy: boolean; onAgain: () => void; update: Update }) {
  const ended = ENDED[update.state]
  if (!ended) return null
  return (
    <Section id="server-update-heading" title={ended.title}>
      <div className="aw-serverupdate">
        {update.detail ? <p>{update.detail}</p> : null}
        <p>{ended.text}</p>
        {update.canGo ? (
          <div className="aw-serverupdate__answer">
            <Button busy={busy} icon="retry" onClick={onAgain}>
              Approve it again
            </Button>
          </div>
        ) : null}
      </div>
    </Section>
  )
}

const PAST: Record<string, { icon: IconName; text: string }> = {
  live: { icon: 'check', text: 'Went live' },
  went_back: { icon: 'undo', text: 'Undone' },
  stopped: { icon: 'circle-minus', text: 'Stopped' },
  stuck: { icon: 'triangle-alert', text: 'Needs you' },
}

function Past({ updates }: { updates: Update[] }): ReactNode {
  return (
    <Section id="server-updates-heading" title="Earlier updates">
      <details className="aw-disclosure">
        <summary>{countLabel(updates.length, 'update')}</summary>
        <RowList label="Earlier updates">
          {updates.map((update) => {
            const how = PAST[update.state] ?? PAST.stopped
            const [first, ...others] = update.changes
            return (
              <Row
                key={update.id}
                leading={<Icon name={how.icon} size={16} />}
                meta={
                  <>
                    {how.text} {update.finishedAt ? <span title={formatFullDate(update.finishedAt)}>{formatRelative(update.finishedAt)}</span> : null}
                    {update.approvedBy ? ` · approved by ${update.approvedBy}` : ''}
                    {' · '}
                    <code>{update.commit.slice(0, SHORT)}</code>
                  </>
                }
                title={first ? `${first.words ?? first.title}${others.length ? `, and ${countLabel(others.length, 'more change')}` : ''}` : 'An update'}
              />
            )
          })}
        </RowList>
      </details>
    </Section>
  )
}
