import { useQuery } from '@tanstack/react-query'

import { opQuery } from '../api/ops'
import { useWorkspaceId } from '../app/workspace'
import { WorkingRows } from '../conversations/WatchWork'
import { useWorking } from '../conversations/working'
import { RequestReview } from '../pieces/RequestReview'

/**
 * What is happening on a task now (AWD-350): agents answering in its
 * comments, each opening into a live view, and work handed in that waits
 * for your yes. Shows nothing while neither is so.
 */
export function TaskWork({ taskId, title }: { taskId: string; title: string }) {
  const workspaceId = useWorkspaceId() ?? undefined
  const working = useWorking({ taskId })
  const waiting = useQuery({ ...opQuery('request_list', { taskId }, { workspaceId }), refetchInterval: 30_000 })
  const results = (waiting.data?.requests ?? []).filter((request) => request.kind === 'result')
  return (
    <>
      {results.map((request) => (
        <RequestReview
          key={request.id}
          onAnswered={() => void waiting.refetch()}
          said={title}
          summary={request}
          titleAs="h3"
          variant="inline"
        />
      ))}
      <WorkingRows answers={working.data?.answers ?? []} where={false} />
    </>
  )
}
