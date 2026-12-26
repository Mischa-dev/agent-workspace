import type { OpOutput } from '../api/ops'
import type { ChipTone } from '../ui'

export type WaitingTask = OpOutput<'task_waiting_list'>['tasks'][number]

/** The statuses that mean the work is finished and something is still to happen. */
export const isWaitingCategory = (category: string) => category === 'review' || category === 'verification'

const count = (many: number, one: string) => `${many} ${many === 1 ? one : `${one}s`}`

type TaskOffer = OpOutput<'task_offer_list'>['offers'][number]

/** Who a task is put to now, or that nobody took it. */
export function offerWords(offer: Pick<TaskOffer, 'asked' | 'state' | 'wantedFor'>) {
  const check = offer.wantedFor === 'check'
  if (offer.state === 'nobody') return check ? 'No agent could check this' : 'No agent could take this'
  if (!offer.asked) return check ? 'Finding someone to check this' : 'Finding someone for this'
  if (offer.asked.looking) return check ? `${offer.asked.name} is checking this` : `${offer.asked.name} is looking at this`
  return check ? `Asking ${offer.asked.name} to check this` : `Asking ${offer.asked.name} to take this`
}

/**
 * What a task in review or verification waits on, in a few words for its
 * card and a sentence for its page. A blocked task already says so, so it
 * gets none here.
 */
export function waitingWords(task: Pick<WaitingTask, 'waitingOn' | 'person' | 'pullRequest' | 'openSubtasks' | 'openCriteria'>, me: string): { label: string; sentence: string; tone: ChipTone } | null {
  switch (task.waitingOn) {
    case 'person':
      return task.person?.id === me
        ? { label: 'Needs you', sentence: 'Waiting on you', tone: 'warning' }
        : { label: `Waiting on ${task.person?.name ?? 'someone'}`, sentence: `Waiting on ${task.person?.name ?? 'someone'}`, tone: 'muted' }
    case 'pull_request': {
      const number = task.pullRequest ? ` #${task.pullRequest.number}` : ''
      return task.pullRequest?.checks === 'failure'
        ? { label: 'Checks failing', sentence: `Waiting on pull request${number}, whose checks are failing`, tone: 'danger' }
        : { label: 'Pull request open', sentence: `Waiting on pull request${number}`, tone: 'muted' }
    }
    case 'subtasks':
      return { label: `${count(task.openSubtasks, 'subtask')} open`, sentence: `Waiting on ${count(task.openSubtasks, 'open subtask')}`, tone: 'muted' }
    case 'criteria':
      return { label: `${count(task.openCriteria, 'check')} open`, sentence: `Waiting on ${count(task.openCriteria, 'unticked criterion').replace('criterions', 'criteria')}`, tone: 'muted' }
    case 'release':
      return { label: 'Not live yet', sentence: 'Merged, waiting to go live', tone: 'muted' }
    case 'nobody':
      return { label: 'Nobody’s looking', sentence: 'Nobody was asked to look at this', tone: 'muted' }
    default:
      return null
  }
}
