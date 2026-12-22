import { useQuery } from '@tanstack/react-query'
import type { ReactNode } from 'react'

import { isApiError } from '../../api/errors'
import { type OpInput, type OpOutput, callOp, opKey, opQuery } from '../../api/ops'
import { patchQueries, useInstantMutation } from '../../app/mutations'
import { Button, ErrorState, Icon, Row, RowList, Section, SelectField, SettingsSkeleton, countLabel, formatFullDate, formatRelative } from '../../ui'

type Problems = OpOutput<'server_problem_list'>
type Problem = Problems['open'][number]

const EVERY_MINUTE = 60_000

/** What is wrong with the server now, what cleared this week, and who looks at a new problem first. */
export function ServerProblems({ workspaceId }: { workspaceId: string }) {
  const problems = useQuery({ ...opQuery('server_problem_list', {}, { workspaceId }), refetchInterval: EVERY_MINUTE })
  if (problems.isPending) return <SettingsSkeleton label="Looking for problems" sections={1} />
  if (problems.isError) {
    // The rest of the page is still useful to someone who may not see these.
    if (isApiError(problems.error) && problems.error.status === 403) return null
    return <ErrorState error={problems.error} onRetry={() => void problems.refetch()} title="The list of problems didn’t load" />
  }
  return (
    <>
      <ProblemList data={problems.data} workspaceId={workspaceId} />
      <FirstLook data={problems.data} workspaceId={workspaceId} />
    </>
  )
}

function ProblemList({ data, workspaceId }: { data: Problems; workspaceId: string }) {
  const key = opKey('server_problem_list', {}, workspaceId)
  const hide = useInstantMutation({
    mutationFn: (input: OpInput<'server_problem_hide'>) => callOp('server_problem_hide', input, { workspaceId }),
    optimistic: (client, input) =>
      patchQueries<Problems>(client, key, (current) => ({
        ...current,
        open: current.open.map((problem) => (problem.id === input.problemId ? { ...problem, hidden: input.hidden ?? true } : problem)),
      })),
    invalidate: () => [key],
    errorTitle: 'The problem didn’t change',
  })
  const change = (problem: Problem, hidden: boolean) => hide.mutate({ problemId: problem.id, hidden })
  const shown = data.open.filter((problem) => !problem.hidden)
  const hidden = data.open.filter((problem) => problem.hidden)
  return (
    <Section
      description="The server looks every minute. A problem leaves this list by itself once it’s over."
      id="server-problems-heading"
      title={shown.length ? countLabel(shown.length, 'problem') : 'Problems'}
    >
      {shown.length ? (
        <RowList label="Problems with the server now">
          {shown.map((problem) => (
            <ProblemRow
              action={
                <Button aria-label={`Hide: ${problem.headline}`} onClick={() => change(problem, true)} size="sm" variant="ghost">
                  Hide
                </Button>
              }
              key={problem.id}
              looker={data.firstLook?.name ?? null}
              problem={problem}
            />
          ))}
        </RowList>
      ) : (
        <p className="aw-serverproblems__clear">
          <Icon name="circle-check" size={16} /> Nothing is wrong right now.
        </p>
      )}
      {hidden.length ? (
        <details className="aw-disclosure">
          <summary>{hidden.length} hidden</summary>
          <RowList label="Hidden problems">
            {hidden.map((problem) => (
              <ProblemRow
                action={
                  <Button aria-label={`Show: ${problem.headline}`} onClick={() => change(problem, false)} size="sm" variant="ghost">
                    Show
                  </Button>
                }
                key={problem.id}
                looker={null}
                problem={problem}
              />
            ))}
          </RowList>
        </details>
      ) : null}
      {data.cleared.length ? (
        <details className="aw-disclosure">
          <summary>{data.cleared.length} over in the last week</summary>
          <RowList label="Problems that are over">
            {data.cleared.map((problem) => (
              <ProblemRow key={problem.id} looker={null} problem={problem} />
            ))}
          </RowList>
        </details>
      ) : null}
    </Section>
  )
}

function ProblemRow({ action, looker, problem }: { action?: ReactNode; looker: string | null; problem: Problem }) {
  const over = problem.clearedAt
  return (
    <Row
      actions={action}
      className="aw-serverproblem"
      heading
      leading={
        <span className={over || problem.hidden ? 'aw-serverproblem__mark' : 'aw-serverproblem__mark is-now'}>
          <Icon name={over ? 'check' : 'triangle-alert'} size={16} />
        </span>
      }
      meta={
        <>
          <span title={formatFullDate(over ?? problem.firstSeenAt)}>{over ? `Over ${formatRelative(over)}` : `Started ${formatRelative(problem.firstSeenAt)}`}</span>
          {!over && problem.askedAt && looker ? ` · ${problem.answered ? `${looker} answered in your DM` : `${looker} is looking`}` : null}
        </>
      }
      title={problem.headline}
    >
      <p className="aw-serverproblem__meaning">{problem.meaning}</p>
      {problem.detail ? (
        <details className="aw-disclosure">
          <summary>What the server said</summary>
          <code className="aw-serverproblem__detail">{problem.detail}</code>
        </details>
      ) : null}
    </Row>
  )
}

function FirstLook({ data, workspaceId }: { data: Problems; workspaceId: string }) {
  const key = opKey('server_problem_list', {}, workspaceId)
  const agents = useQuery({ ...opQuery('agent_list', { limit: 100 }, { workspaceId }), staleTime: EVERY_MINUTE })
  const choices = agents.data?.agents ?? []
  const current = data.firstLook
  const save = useInstantMutation({
    mutationFn: (account: string | null) => callOp('server_first_look_set', { account }, { workspaceId }),
    optimistic: (client, account) =>
      patchQueries<Problems>(client, key, (before) => ({
        ...before,
        firstLook: account ? { accountId: account, name: choices.find((agent) => agent.actorId === account)?.name ?? before.firstLook?.name ?? '' } : null,
      })),
    invalidate: () => [key],
    success: (result) => ({ tone: 'success', title: result.firstLook ? `${result.firstLook.name} looks first` : 'You’re told straight away' }),
    errorTitle: 'Who looks first didn’t change',
  })
  return (
    <Section
      description={`Pick an agent and it gets a message from you about each new problem, asking for the likely cause. You’re told once it answers, or after ${data.firstLookMinutes} minutes if it doesn’t.`}
      id="server-first-look-heading"
      title="Who looks first"
    >
      <div className="aw-form">
        <SelectField
          disabled={agents.isPending || save.isPending}
          error={agents.isError ? 'The agents didn’t load. Reload the page to try again.' : undefined}
          hint={choices.length || !agents.isSuccess ? 'It can read this list, and gets no other rights.' : 'There are no agents in this workspace yet.'}
          id="server-first-look"
          label="Ask"
          onChange={(event) => save.mutate(event.target.value || null)}
          value={current?.accountId ?? ''}
        >
          <option value="">Nobody, tell me straight away</option>
          {current && !choices.some((agent) => agent.actorId === current.accountId) ? <option value={current.accountId}>{current.name}</option> : null}
          {choices.map((agent) => (
            <option key={agent.actorId} value={agent.actorId}>
              {agent.name}
            </option>
          ))}
        </SelectField>
      </div>
    </Section>
  )
}
