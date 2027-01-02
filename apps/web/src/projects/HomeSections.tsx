import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { previewQuery } from '../api/errors'
import { Link } from 'react-router-dom'

import { toastError } from '../app/mutations'
import { useHomeExperience } from '../experience/layout'
import { getOnboarding, onboardingKeys, progressText, STEP_TITLES, updateOnboarding } from '../onboarding/api'
import type { AccountUsage, UsageWindow } from '../settings/account/usageApi'
import { formatCountdown, useNow, windowTone } from '../settings/account/usageModel'
import { Banner, ErrorState, Icon, IconButton, ListSkeleton, Section } from '../ui'
import type { MyWork } from '../views/api'
import type { Piece, Thing, ThingDecl } from '../modules/contract'
import { PieceView } from '../pieces/Pieces'
import { things as taskThings } from '../../../../modules/tasks.json'
import { homeQueries, homeData } from './homeQueries'
import { MoreLink } from './MoreLink'
import { here, spaceHref } from '../app/href'

const MAX_ROWS = 5

/** The first-run path, until it's done or put away (P5). */
export function SetupCard({ organizationId }: { organizationId: string }) {
  const queryClient = useQueryClient()
  const onboarding = useQuery({ ...previewQuery, queryKey: onboardingKeys.workspace(organizationId), queryFn: () => getOnboarding(organizationId) })
  const hide = useMutation({
    mutationFn: () => updateOnboarding(organizationId, { dismissed: true }),
    onSuccess: (updated) => queryClient.setQueryData(onboardingKeys.workspace(organizationId), updated),
    onError: (reason) => toastError('Setup wasn’t hidden', reason),
  })
  const data = homeData(onboarding)
  if (!data || data.complete || data.dismissed || !data.nextStep) return null
  return (
    <section aria-label="Workspace setup" className="aw-home__setup">
      <Link className="aw-home__continue" to={here('/welcome')}>
        <Icon name="checklist" size={18} />
        <span>
          <strong>{data.canManageWorkspace ? 'Continue setup' : 'Get started'}</strong>
          <span className="aw-home__progress">{progressText(data)}</span>
          <span className="aw-home__next">{STEP_TITLES[data.nextStep]}</span>
        </span>
        <Icon name="chevron-right" />
      </Link>
      <IconButton disabled={hide.isPending} icon="x" label="Hide setup" onClick={() => hide.mutate()} />
    </section>
  )
}

/** The window that resets soonest; one whose reset has passed counts as resetting now. */
function nextWindow(account: AccountUsage, now: number): UsageWindow | null {
  return (
    [...account.windows]
      .filter((window) => window.resetsAt && Date.parse(window.resetsAt) > now)
      .sort((left, right) => Date.parse(left.resetsAt ?? '') - Date.parse(right.resetsAt ?? ''))[0] ??
    account.windows[0] ??
    null
  )
}

function resetLabel(resetsInMs: number) {
  return resetsInMs <= 0 ? 'Resetting now' : `Resets in ${formatCountdown(resetsInMs).replace(/ \d+ s$/, '')}`
}

/** Each account's soonest window, counting down to its reset. */
export function Capacity() {
  const usage = useQuery(homeQueries.capacity)
  const now = useNow(30_000)
  const data = homeData(usage)
  const accounts = (data?.accounts ?? []).filter((account) => !account.connected || nextWindow(account, now))
  if (usage.isSuccess && accounts.length === 0) return null
  return (
    <Section actions={<MoreLink to="/settings/account/usage">Usage</MoreLink>} id="home-capacity" title="Capacity">
      {usage.isError && data ? <Banner tone="warning" onRetry={() => void usage.refetch()}>Capacity may be out of date.</Banner> : null}
      {usage.isPending ? (
        <ListSkeleton label="Loading capacity" rows={2} />
      ) : !data ? (
        <ErrorState error={usage.error} onRetry={() => void usage.refetch()} title="Usage didn’t load" />
      ) : (
        <ul aria-label="Capacity" className="aw-home__capacity">
          {accounts.map((account) => {
            const window = nextWindow(account, now)
            const tone = window ? windowTone(window) : 'unknown'
            const resets = window?.resetsAt ? Date.parse(window.resetsAt) - now : null
            return (
              <li className={`aw-home__window is-${tone}`} key={account.accountId}>
                <Link className="aw-home__window-link" to={`/settings/account/usage?account=${encodeURIComponent(account.accountId)}`}>
                  <span className="aw-home__window-name">
                    {account.name}
                    {window ? <span className="aw-home__window-label"> · {window.label}</span> : null}
                  </span>
                  <span className="aw-home__window-left">
                    {window?.unusedPercent != null ? `${window.unusedPercent}% left` : account.connected ? 'No usage yet' : 'Signed out'}
                  </span>
                  {window?.usedPercent != null ? (
                    <span aria-hidden="true" className="aw-home__meter">
                      <span style={{ width: `${Math.min(100, Math.max(0, window.usedPercent))}%` }} />
                    </span>
                  ) : null}
                  {resets != null ? <span className="aw-home__window-reset">{resetLabel(resets)}</span> : null}
                </Link>
              </li>
            )
          })}
        </ul>
      )}
    </Section>
  )
}

/**
 * Tasks assigned to you or claimed by you, each once. How many more there are
 * is exact only when every task came back; past that, a task both assigned to
 * and claimed by you would count twice, so it just points to My tasks.
 */
function moreTasks(work: MyWork, shown: number, unique: number, plural: string) {
  const complete = work.assigned.items.length >= work.assigned.total && work.claimed.items.length >= work.claimed.total
  if (complete) return unique > shown ? `View all ${unique} ${plural}` : null
  return 'View all in My tasks'
}

const TASK_THING = taskThings.find((thing) => thing.kind === 'task') as ThingDecl
const TASK_ROWS: Piece = { type: 'list', thing: 'task', fields: ['flags', 'project', 'status', 'priority'] }

/** One of your tasks, as the list piece draws it: what needs attention first, then where it is and how urgent. */
function taskThing(item: MyWork['assigned']['items'][number], keys: boolean, showProject: boolean): Thing {
  return {
    id: item.id,
    kind: 'task',
    module: 'tasks',
    key: keys ? item.key : undefined,
    title: item.title,
    status: item.statusName,
    projectId: item.projectId,
    href: spaceHref(item.projectId, `/work-items/${encodeURIComponent(item.id)}`),
    fields: {
      flags: item.overdue ? ['Overdue'] : item.blocked ? ['Blocked'] : [],
      project: showProject ? item.projectName : null,
      priority: item.priority && item.priority !== 'no_priority' ? item.priority : null,
    },
  }
}

export function YourTasks() {
  const work = useQuery(homeQueries.tasks)
  const data = homeData(work)
  const items = data ? [...data.claimed.items, ...data.assigned.items] : []
  const seen = new Set<string>()
  const unique = items.filter((item) => (seen.has(item.id) ? false : (seen.add(item.id), true)))
  const visible = unique.slice(0, MAX_ROWS)
  const shared = visible.length > 1 && visible.every((task) => task.projectId === visible[0].projectId) ? visible[0] : null
  const experience = useHomeExperience()
  const more = data ? moreTasks(data, visible.length, unique.length, experience.word('task', 'many')) : null
  const keys = experience.shows('tech.task_keys')
  return (
    <Section description={shared?.projectName} actions={<MoreLink to={here('/my-work')}>My tasks</MoreLink>} id="home-tasks" title={`Your ${experience.word('task', 'many')}`}>
      {work.isError && data ? <Banner tone="warning" onRetry={() => void work.refetch()}>Your tasks may be out of date.</Banner> : null}
      {work.isPending ? (
        <ListSkeleton label="Loading your tasks" rows={3} />
      ) : !data ? (
        <ErrorState error={work.error} onRetry={() => void work.refetch()} title="Your tasks didn’t load" />
      ) : unique.length === 0 ? (
        <p className="aw-home__quiet">Nothing is assigned to you. Tasks assigned to you or claimed by you show here.</p>
      ) : (
        <>
          <PieceView decl={TASK_THING} label="Your tasks" piece={TASK_ROWS} things={visible.map((item) => taskThing(item, keys, !shared))} />
          {more ? <Link className="aw-textlink aw-home__more" to={here('/my-work')}>{more}</Link> : null}
        </>
      )}
    </Section>
  )
}
