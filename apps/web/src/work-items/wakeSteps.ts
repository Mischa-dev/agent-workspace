import type { WakeView } from '../api/generated/operations'
import type { ChipTone } from '../ui'
import { formatFullDate } from '../ui/time'

// How a task's wake-ups read (AWD-283): one step each for the delivery,
// the claim and what was left on the task.

export type Step = { label: string; tone: ChipTone; title?: string }

const REFUSALS: Record<string, string> = {
  wake_claimed: 'another claim already used this wake',
  wake_superseded: 'a newer wake replaced it',
  wake_reassigned: 'the task was given to someone else',
  wake_moved: 'the task moved to another project',
  wake_other_task: 'the wake was for another task',
  wake_unknown: 'the wake wasn’t theirs',
  task_archived: 'the task was archived',
  task_finished: 'the task was already finished',
  task_blocked: 'the task was blocked',
  claimed: 'someone else held the task',
  already_yours: 'they already held the task',
}

/** How far the wake got on its way: sent, retried, answered. */
export function deliveryStep({ delivery }: WakeView): Step {
  if (!delivery.expected) return { label: 'Read from their feed', tone: 'muted', title: 'They have no address wakes are sent to, so they read it themselves.' }
  const tries = delivery.attempts === 1 ? '1 try' : `${delivery.attempts} tries`
  const answered = delivery.status ? `, last answered ${delivery.status}` : ''
  switch (delivery.state) {
    case 'accepted':
      return { label: 'Delivered', tone: 'success', title: 'Their address answered that it took the call. That alone doesn’t mean work started.' }
    case 'queued':
      return { label: 'Sending', tone: 'muted' }
    case 'retrying':
      return { label: 'Retrying', tone: 'warning', title: `${tries}${answered}` }
    case 'failed':
      return { label: 'Not delivered', tone: 'danger', title: `Gave up after ${tries}${answered}` }
    case 'skipped':
      return { label: 'Not sent', tone: 'muted', title: 'They could no longer hear about this task when it was sent.' }
    default:
      return { label: 'Not sent yet', tone: 'muted', title: 'Sent once their connection hears of it. One that doesn’t hear assigned tasks in this project never sends it.' }
  }
}

/** Whether the account took the task for this wake. */
export function claimStep({ claim }: WakeView): Step {
  switch (claim.state) {
    case 'claimed':
      return { label: 'Picked up', tone: 'success', title: claim.at ? formatFullDate(claim.at) : undefined }
    case 'unverified':
      return { label: 'Working, unverified', tone: 'warning', title: 'They took the task after the wake, but their claim didn’t name it.' }
    case 'refused': {
      const why = claim.refusedBecause ? REFUSALS[claim.refusedBecause] ?? claim.refusedBecause : null
      return { label: 'Claim refused', tone: 'danger', title: why ? `Refused because ${why}.` : undefined }
    }
    default:
      return { label: 'Not picked up', tone: 'muted' }
  }
}

/** What the account left on the task, if anything. */
export function outcomeStep({ outcome }: WakeView): Step | null {
  const title = outcome.at ? formatFullDate(outcome.at) : undefined
  switch (outcome.state) {
    case 'result':
      return { label: 'Result', tone: 'success', title }
    case 'blocker':
      return { label: 'Blocked', tone: 'warning', title }
    case 'handed_off':
      return { label: 'Handed off', tone: 'muted', title }
    case 'released':
      return { label: 'Let go', tone: 'muted', title }
    case 'expired':
      return { label: 'Claim ran out', tone: 'warning', title: 'Their claim expired with nothing left on the task.' }
    default:
      return null
  }
}
