import type { OpOutput } from '../api/ops'

export type Opportunity = OpOutput<'opportunity_get'>
export type Stage = Opportunity['stage']
export type Feedback = NonNullable<Opportunity['feedback']>[number]

/** Where an open opportunity sits on an agenda, most pressing first. */
export type AgendaGroup = 'suggested' | 'working' | 'watching' | 'reconsidering' | 'curious'

export const AGENDA_GROUPS: { id: AgendaGroup; title: string }[] = [
  { id: 'suggested', title: 'Suggested' },
  { id: 'working', title: 'Working on' },
  { id: 'watching', title: 'Keeping an eye on' },
  { id: 'reconsidering', title: 'Reconsidering' },
  { id: 'curious', title: 'Curious about' },
]

/**
 * The agenda group of an open opportunity: one put to someone first, then
 * what is being looked into, then anything waiting, then what to look at
 * again, then what was only noticed. Closed ones have none.
 */
export function agendaGroup(opportunity: Pick<Opportunity, 'stage' | 'closed' | 'wait'>, now: number = Date.now()): AgendaGroup | null {
  if (opportunity.closed) return null
  if (opportunity.stage === 'suggested') return 'suggested'
  if (opportunity.stage === 'investigating') return 'working'
  if (isWaiting(opportunity, now)) return 'watching'
  if (opportunity.stage === 'revisit') return 'reconsidering'
  return 'curious'
}

/** Waits on a time still to come, or on something its holder watches. */
export function isWaiting(opportunity: Pick<Opportunity, 'wait'>, now: number = Date.now()): boolean {
  const wait = opportunity.wait
  if (!wait) return false
  if (wait.until) return Date.parse(wait.until) > now
  return Boolean(wait.event || wait.thingId || wait.note)
}

/** Groups open opportunities for an agenda, in the groups' order, leaving out empty groups. */
export function groupAgenda<T extends Pick<Opportunity, 'stage' | 'closed' | 'wait'>>(opportunities: T[], now: number = Date.now()) {
  return AGENDA_GROUPS.map((group) => ({
    ...group,
    items: opportunities.filter((opportunity) => agendaGroup(opportunity, now) === group.id),
  })).filter((group) => group.items.length > 0)
}

export const STAGE_LABELS: Record<Stage, string> = {
  noticed: 'Noticed',
  checked: 'Checked',
  dismissed: 'Dismissed',
  revisit: 'Revisit',
  investigating: 'Investigating',
  suggested: 'Suggested',
  done: 'Done',
  promoted: 'Made a task',
  expired: 'Expired',
}

/** The moves offered from a stage, in the order of the lifecycle. */
export function nextStages(stage: Stage): Stage[] {
  const all: Stage[] = ['checked', 'investigating', 'revisit', 'suggested', 'done', 'dismissed']
  if (stage === 'promoted') return []
  if (stage === 'dismissed' || stage === 'done' || stage === 'expired') return ['noticed']
  return all.filter((next) => next !== stage)
}

/** Whether a person can put one in this stage: promoting makes a task, and only the server expires. */
export function canMoveTo(stage: Stage): boolean {
  return stage !== 'promoted' && stage !== 'expired'
}

/** A move's menu words. */
export const MOVE_LABELS: Record<Stage, string> = {
  noticed: 'Open again',
  checked: 'Mark checked',
  investigating: 'Look into it',
  revisit: 'Revisit later',
  suggested: 'Suggest it',
  done: 'Mark done',
  dismissed: 'Dismiss',
  promoted: 'Make a task',
  expired: 'Expire',
}

export const INTEREST = [
  { value: 'yes', label: 'Worth it' },
  { value: 'maybe', label: 'Maybe' },
  { value: 'no', label: 'Not for me' },
] as const

export const TIMING = [
  { value: 'right', label: 'Right time' },
  { value: 'too_early', label: 'Too early' },
  { value: 'too_late', label: 'Too late' },
] as const

export const EXECUTION = [
  { value: 'good', label: 'Done well' },
  { value: 'okay', label: 'Okay' },
  { value: 'poor', label: 'Done poorly' },
] as const

export const PERMISSION = [
  { value: 'just_do', label: 'Just do it' },
  { value: 'tell_me', label: 'Do it and tell me' },
  { value: 'ask_first', label: 'Ask me first' },
  { value: 'never', label: 'Don’t' },
] as const

/** One line saying what a piece of feedback said. */
export function feedbackSummary(feedback: Pick<Feedback, 'interest' | 'timing' | 'execution' | 'permission'>): string {
  const parts = [
    INTEREST.find((option) => option.value === feedback.interest)?.label,
    TIMING.find((option) => option.value === feedback.timing)?.label,
    EXECUTION.find((option) => option.value === feedback.execution)?.label,
    PERMISSION.find((option) => option.value === feedback.permission)?.label,
  ].filter(Boolean)
  return parts.join(' · ')
}
