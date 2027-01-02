import type { OpOutput } from '../api/ops'
import type { ChipTone } from '../ui'

export type WaitingTask = OpOutput<'task_waiting_list'>['tasks'][number]

export type TeamLook = NonNullable<WaitingTask['team']>
type Look = TeamLook['agents'][number]

const names = (agents: Look[]) => {
  const shown = agents.map((agent) => agent.name)
  return shown.length <= 2 ? shown.join(' and ') : `${shown[0]}, ${shown[1]} and ${shown.length - 2} more`
}

/**
 * What the agents here were told about a task and where that stands: a few
 * words for its card, a sentence for its page. `open` while one of them may
 * still take it, so telling them again would change nothing.
 */
export function teamWords(team: TeamLook): { label: string; sentence: string; open: boolean } {
  const of = (state: Look['state']) => team.agents.filter((agent) => agent.state === state)
  const looking = of('looking')
  const told = of('told')
  const answered = of('answered')
  const are = looking.length === 1 ? 'is' : 'are'
  const many = count(team.agents.length, 'agent')
  const were = team.agents.length === 1 ? 'was' : 'were'
  if (team.wantedFor === 'work') {
    if (looking.length) return { label: 'Being looked at', sentence: `${names(looking)} ${are} looking at this`, open: true }
    if (told.length) return { label: 'Nobody has it', sentence: `Nobody has this yet, ${many} ${were} told`, open: true }
    return { label: 'Nobody has it', sentence: `Nobody took this, ${many} ${were} told`, open: false }
  }
  if (looking.length) return { label: `${names(looking)} ${are} checking`, sentence: `${names(looking)} ${are} taking a second look`, open: true }
  if (answered.length) return { label: `Checked by ${names(answered)}`, sentence: `${names(answered)} took a second look`, open: false }
  if (told.length) return { label: 'Second look wanted', sentence: `Waiting for a second look, ${many} ${were} told`, open: true }
  return { label: 'Nobody’s looking', sentence: `Nobody took a second look, ${many} ${were} told`, open: false }
}

/** One agent's line when the sentence is opened. */
export function lookWords(look: Look): string {
  switch (look.state) {
    case 'told':
      return 'hasn’t looked yet'
    case 'looking':
      return look.words ? `is on it: ${look.words}` : 'is looking'
    case 'answered':
      return 'wrote about it below'
    case 'left_it':
      return look.words ? `left it to others: “${look.words}”` : 'left it to others'
    default:
      return 'didn’t look in time'
  }
}

/** The statuses that mean the work is finished and something is still to happen. */
export const isWaitingCategory = (category: string) => category === 'review' || category === 'verification'

const count = (many: number, one: string) => `${many} ${many === 1 ? one : `${one}s`}`

/**
 * What a task in review or verification waits on, in a few words for its
 * card and a sentence for its page. A blocked task already says so, so it
 * gets none here.
 */
export function waitingWords(task: Pick<WaitingTask, 'waitingOn' | 'person' | 'pullRequest' | 'openSubtasks' | 'openCriteria' | 'team'>, me: string): { label: string; sentence: string; tone: ChipTone } | null {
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
      // The agents were asked: that line says how it stands.
      if (task.team) {
        const { label, sentence } = teamWords(task.team)
        return { label, sentence, tone: 'muted' }
      }
      return { label: 'Nobody’s looking', sentence: 'Nobody was asked to look at this', tone: 'muted' }
    default:
      return null
  }
}
