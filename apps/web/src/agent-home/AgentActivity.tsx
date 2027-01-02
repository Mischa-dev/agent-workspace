import { type InfiniteData, useInfiniteQuery, useQuery, useQueryClient } from '@tanstack/react-query'
import { Link } from 'react-router-dom'

import { callOp } from '../api/ops'
import type { OpOutput } from '../api/ops'
import { useWorkspaceId } from '../app/workspace'
import { hrefFor } from '../app/thingHref'
import type { AgentHomeViewProps } from '../modules/define'
import { RequestCard } from '../pieces/RequestCard'
import {
  Button,
  EmptyState,
  ErrorState,
  ListSkeleton,
  PageHeader,
  Row,
  RowList,
  Section,
  StatusChip,
  formatDateTime,
  formatFullDate,
  formatRelative,
} from '../ui'
import { withNewest } from './activityPages'
import { agentHomeKeys } from './keys'
import { conversationHref } from './paths'

const PAGE = 40

type Activity = OpOutput<'agent_activity_list'>
type Entry = Activity['entries'][number]
type Run = Activity['runs'][number]

/** Run states that mean it is still going, as a person would say them. */
const RUN_WORDS: Record<string, string> = {
  queued: 'Queued',
  starting: 'Starting',
  start_uncertain: 'Starting',
  accepted: 'Started',
  working: 'Working',
  waiting: 'Waiting',
  cancel_requested: 'Stopping',
  done: 'Done',
  failed: 'Failed',
  cancelled: 'Cancelled',
  refused: 'Refused',
  interrupted: 'Interrupted',
}

function runHref(run: Run): string {
  return hrefFor({ kind: 'run', id: run.id })
}

function entryHref(entry: Entry): string | null {
  if (entry.thingKind && entry.thingId && entry.thingKind !== 'message') {
    return hrefFor({ kind: entry.thingKind, id: entry.thingId, spaceId: entry.spaceId })
  }
  if (entry.conversationId) {
    return conversationHref({ id: entry.conversationId, kind: entry.conversationKind, spaceId: entry.spaceId, parentId: entry.conversationParentId })
  }
  return null
}

/**
 * An agent's Activity: what needs you first (requests it raised that you
 * can answer), then what it is doing now (runs, replies it owes, tasks
 * under way), then what it did, newest first. All of it read with your
 * access, from what the workspace already records.
 */
export default function AgentActivity({ agentId }: AgentHomeViewProps) {
  const workspaceId = useWorkspaceId()
  const queryClient = useQueryClient()
  const key = agentHomeKeys.activity(agentId, workspaceId)
  const read = (before: number | null, signal: AbortSignal) =>
    callOp(
      'agent_activity_list',
      { agent: agentId, limit: PAGE, ...(before === null ? {} : { before }) },
      { workspaceId: workspaceId ?? undefined, signal, retries: 0 },
    )
  const query = useInfiniteQuery({
    queryKey: key,
    queryFn: ({ pageParam, signal }) => read(pageParam, signal),
    initialPageParam: null as number | null,
    getNextPageParam: (last) => last.nextBefore ?? null,
  })
  // Only the newest page is asked for again: older ones don't change, and
  // may be read from archived files.
  useQuery({
    queryKey: agentHomeKeys.newestActivity(agentId, workspaceId),
    queryFn: async ({ signal }) => {
      const fresh = await read(null, signal)
      queryClient.setQueryData<InfiniteData<Activity, number | null>>(key, (held) => held && withNewest(held, fresh))
      return fresh.nextBefore ?? null
    },
    enabled: query.isSuccess && !query.isFetching,
    initialData: null,
    staleTime: Infinity,
    refetchInterval: 30_000,
  })
  if (query.isError) return <ErrorState error={query.error} onRetry={() => void query.refetch()} title="Activity didn’t load" />
  if (!query.data) return <ListSkeleton label="Loading activity" rows={6} />
  const first = query.data.pages[0]
  const name = first.agent.name
  const entries = query.data.pages.flatMap((page) => page.entries)
  const running = first.runs.filter((run) => !run.finishedAt)
  const finished = first.runs.filter((run) => run.finishedAt)
  const nothingNow = !first.waiting.length && !running.length && !first.replies.length && !first.tasks.length
  return (
    <>
      <PageHeader level={2} title="Activity">
        What {name} is doing and has done, as far as you can see it.
      </PageHeader>
      {first.waiting.length ? (
        <Section description="Requests it raised that are still open. Answer the ones meant for you here." title="Needs an answer">
          <div className="aw-agent-home__requests">
            {first.waiting.map(({ request, mayAnswer }) => (
              <RequestCard
                canAnswer={mayAnswer}
                key={request.id}
                onAnswered={() => void query.refetch()}
                request={request}
                titleAs="h4"
              />
            ))}
          </div>
        </Section>
      ) : null}
      {nothingNow ? null : (
        <Section title="Now">
          <RowList label="What it is doing now">
            {running.map((run) => (
              <Row
                aside={<StatusChip>{RUN_WORDS[run.state] ?? run.state}</StatusChip>}
                className="aw-row--link"
                key={run.id}
                meta={run.statusLine ?? `Started ${formatRelative(run.createdAt)}`}
                title={<Link className="aw-row__link" to={runHref(run)}>{run.title}</Link>}
              />
            ))}
            {first.replies.map((reply) => (
              <Row
                className="aw-row--link"
                key={reply.id}
                meta={`Asked ${formatRelative(reply.askedAt)}`}
                title={
                  <Link className="aw-row__link" to={conversationHref({ id: reply.conversationId, kind: reply.conversationKind, spaceId: reply.spaceId, parentId: reply.parentId })}>
                    {reply.status === 'claimed' ? 'Replying' : 'Asked to reply'}
                    {reply.place ? ` in ${reply.place}` : ''}
                  </Link>
                }
              />
            ))}
            {first.tasks.map((task) => (
              <Row
                aside={task.status ? <StatusChip>{task.status === 'started' ? 'In progress' : task.status === 'review' ? 'In review' : 'Checking'}</StatusChip> : null}
                className="aw-row--link"
                key={task.id}
                meta={`Changed ${formatRelative(task.updatedAt)}`}
                title={<Link className="aw-row__link" to={hrefFor({ kind: 'task', id: task.id, spaceId: task.spaceId })}>{task.title ?? 'A task'}</Link>}
              />
            ))}
          </RowList>
        </Section>
      )}
      {finished.length ? (
        <Section title="Recent runs">
          <RowList label="Recent runs">
            {finished.map((run) => (
              <Row
                aside={<StatusChip>{RUN_WORDS[run.state] ?? run.state}</StatusChip>}
                className="aw-row--link"
                key={run.id}
                meta={run.finishedAt ? `Finished ${formatRelative(run.finishedAt)}` : null}
                title={<Link className="aw-row__link" to={runHref(run)}>{run.title}</Link>}
              />
            ))}
          </RowList>
        </Section>
      ) : null}
      <Section title="What it did">
        {entries.length ? (
          <RowList label="What it did">
            {entries.map((entry) => {
              const href = entryHref(entry)
              const what = entry.title ?? entry.place
              return (
                <Row
                  className={href ? 'aw-row--link' : undefined}
                  key={entry.position}
                  meta={
                    <span className="aw-row__metaline aw-wrap">
                      <time dateTime={entry.at} title={formatFullDate(entry.at)}>
                        {formatDateTime(entry.at)}
                      </time>
                      {entry.changed.length > 0 && <span>Changed {entry.changed.join(', ')}</span>}
                    </span>
                  }
                  title={
                    <span>
                      {entry.summary}
                      {what ? (
                        <>
                          {' · '}
                          {href ? <Link className="aw-row__link" to={href}>{what}</Link> : what}
                        </>
                      ) : href ? (
                        <>
                          {' · '}
                          <Link className="aw-row__link" to={href}>Open</Link>
                        </>
                      ) : null}
                    </span>
                  }
                />
              )
            })}
          </RowList>
        ) : (
          <EmptyState icon="activity" title={query.hasNextPage ? 'Nothing recent you can see' : 'Nothing yet'}>
            {query.hasNextPage ? 'There may be something in its older work.' : `When ${name} works on something you can see, it shows up here.`}
          </EmptyState>
        )}
        {query.hasNextPage ? (
          <Button busy={query.isFetchingNextPage} onClick={() => void query.fetchNextPage()} size="sm" variant="ghost">
            Show older
          </Button>
        ) : null}
      </Section>
    </>
  )
}
