import type { OpOutput } from '../api/ops'
import { here } from '../app/href'
import type { Schedule } from '../automations/schedule'
import { projectLocationHref } from '../projects/locations'
import type { ChipTone } from '../ui'

export type Job = OpOutput<'automation_job_list'>['jobs'][number]

/** What a job is, before someone says who does it and where. */
export type ReadyMade = {
  id: string
  name: string
  /** One line on what comes back. */
  gives: string
  prompt: string
  schedule: Pick<Schedule, 'frequency' | 'every' | 'weekdays' | 'monthDay' | 'time'>
  /** It is about one project, so it asks which. */
  project?: boolean
}

const WORKDAYS = [1, 2, 3, 4, 5]

/** Jobs most teams want, ready to set up. Each is only words and a time: change either, or write your own. */
export const READY_MADE: readonly ReadyMade[] = [
  {
    id: 'changed',
    name: 'What changed',
    gives: 'What got done, what is stuck and what needs you',
    prompt:
      'Tell me what changed since yesterday: what got done, what moved, what is stuck and what needs me. Put what needs me first, link each thing, and keep it short. If nothing changed, say so in one line.',
    schedule: { frequency: 'weekly', every: 1, weekdays: WORKDAYS, time: '08:00' },
  },
  {
    id: 'update',
    name: 'Weekly project update',
    gives: 'An update to post, change or turn down',
    prompt:
      'Read what moved in {project} this week: finished tasks, open pull requests, threads and anything blocked. Then offer the project’s next status update for me to post: how it’s going, what moved, what’s next and what’s in the way. Offer it, don’t post it.',
    schedule: { frequency: 'weekly', every: 1, weekdays: [5], time: '15:00' },
    project: true,
  },
  {
    id: 'review',
    name: 'Keep the board true',
    gives: 'Every task in review closed, moved or given to someone',
    prompt:
      'Go through the tasks in review in {project} and check what each one waits on. Close the ones whose work is done and live, move back the ones that need more work, and give the rest to whoever should look. Tell me what you changed and what waits on me.',
    schedule: { frequency: 'weekly', every: 1, weekdays: [1], time: '09:00' },
    project: true,
  },
  {
    id: 'docs',
    name: 'Keep the docs true',
    gives: 'Old documents fixed, confirmed or archived',
    prompt:
      'Look through the docs in {project} for ones that say they may be out of date. Read each: fix it, say it’s still right, or mark which document replaces it. Put loose documents into the folder they belong in. Tell me what you changed.',
    schedule: { frequency: 'monthly', every: 1, monthDay: 1, time: '09:00' },
    project: true,
  },
]

/** Whether the short form can edit a job: it asks one agent one thing. A rule that does more is edited in its project's settings. */
export function asksOnly(job: Pick<Job, 'does' | 'asks' | 'conversation'>): boolean {
  return job.does.length === 1 && job.does[0] === 'ask_agent' && Boolean(job.asks && job.conversation)
}

/** Whether a job talks in a group or thread, which the short form keeps and doesn't offer to change. */
export function staysPut(job: Pick<Job, 'conversation'> | undefined): boolean {
  return Boolean(job?.conversation && !['dm', 'channel'].includes(job.conversation.kind))
}

/** The conversation an edited job keeps when `agentId` does it; none when it needs another (a DM is with one agent). */
export function keptConversation(job: Pick<Job, 'asks' | 'conversation'> | undefined, agentId: string): string | null {
  if (!job?.conversation) return null
  return staysPut(job) || (job.conversation.kind === 'dm' && job.asks?.id === agentId) ? job.conversation.id : null
}

/** What a job's chip says. A job that did what it's for gets none. */
export function jobMark(job: Pick<Job, 'state' | 'enabled'>): { label: string; tone: ChipTone } | null {
  switch (job.state) {
    case 'failed':
      return { label: job.enabled ? 'Failed' : 'Turned off', tone: 'danger' }
    case 'working':
      return { label: 'Working', tone: 'agent' }
    case 'off':
      return { label: 'Off', tone: 'muted' }
    default:
      return null
  }
}

/**
 * Where a job's last run can be read: the answer in a DM, or in a channel the
 * message it asked with, whose replies hold the answer.
 */
export function lastRunHref(job: Pick<Job, 'conversation' | 'lastRun'>): string | null {
  const place = job.conversation
  const run = job.lastRun
  if (!place || !run) return null
  const message = place.spaceId ? run.messageId : (run.answerMessageId ?? run.messageId)
  if (!message) return null
  const conversation = place.spaceId
    ? projectLocationHref(place.spaceId, { kind: place.kind === 'thread' ? 'thread' : 'channel', conversationId: place.id })
    : here(`/messages/${encodeURIComponent(place.id)}`)
  return `${conversation}#message-${message}`
}

/** What asking an agent to fix a failed job says. */
export function fixText(job: Pick<Job, 'name' | 'problem' | 'prompt'>): string {
  return [
    `The standing job “${job.name}” failed${job.problem ? `: ${job.problem}` : '.'}`,
    'Find out why and fix what you can, then do the job now. If you need something from me, say what.',
    ...(job.prompt ? [`The job: ${job.prompt}`] : []),
  ].join('\n\n')
}
