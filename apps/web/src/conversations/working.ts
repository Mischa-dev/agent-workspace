import { useQuery } from '@tanstack/react-query'

import { previewQuery } from '../api/errors'
import { opQuery, type OpOutput } from '../api/ops'
import { useWorkspaceId } from '../app/workspace'
import { useLiveReply } from '../realtime/realtimeContext'
import { answerNow } from './liveReplies'

/** An answer an agent is writing now, wherever that is (`working_list`). */
export type WorkingAnswer = OpOutput<'working_list'>['answers'][number]

/** How often the list is read again, for what no event announces. */
export const LOOK_AGAIN_MS = 30_000

/** The read behind `useWorking`; Home's is asked for before Home is opened (`app/Ahead.tsx`). */
export const workingQuery = (workspaceId: string | null | undefined, input: { spaceId?: string; taskId?: string } = {}) => ({
  ...opQuery('working_list', input, { workspaceId: workspaceId ?? undefined }),
  ...previewQuery,
})

/** Who is working now, among the conversations and tasks you can see. */
export function useWorking(input: { spaceId?: string; taskId?: string } = {}, enabled = true) {
  const workspaceId = useWorkspaceId()
  return useQuery({ ...workingQuery(workspaceId, input), enabled, refetchInterval: LOOK_AGAIN_MS })
}

const PLACES: Record<string, string> = {
  dm: 'in a direct message',
  group: 'in a group',
  channel: 'in a channel',
  thread: 'in a thread',
}

/** Where an answer goes, in words. */
export function answersWhere(answer: Pick<WorkingAnswer, 'conversationKind' | 'conversationName' | 'task'>) {
  if (answer.task) return `on “${answer.task.title}”`
  if (answer.conversationName && answer.conversationKind !== 'dm') return `in ${answer.conversationKind === 'channel' ? '#' : ''}${answer.conversationName}`
  return PLACES[answer.conversationKind] ?? ''
}

/** The one line saying what an agent is doing, kept true by what is heard from it. */
export function useDoing(answer: WorkingAnswer) {
  const heard = useLiveReply(answer.requestId)
  const now = answerNow({ generation: answer.generation, draft: null, progress: answer.progress ?? null, steps: [], stepCount: answer.stepCount }, heard)
  return answer.waiting ? 'Waiting for an answer' : (now.doing ?? 'Working')
}
