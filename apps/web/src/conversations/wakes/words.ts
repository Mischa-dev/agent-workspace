import type { OpOutput } from '../../api/ops'
import { countLabel, formatRelative } from '../../ui'

// What is said about a chain of wakes (AWD-394), from what the server
// answers: which steps to show, and who keeps waking whom.

export type WakeChain = OpOutput<'wake_chain_get'>
export type WakeStep = WakeChain['steps'][number]
export type ChainSummary = NonNullable<WakeChain['chain']>

/** "Wren", "Wren and Rook", "Wren, Rook and 2 others". */
export function namesOf(people: readonly { name: string }[]): string {
  const names = people.map((person) => person.name)
  if (names.length <= 2) return names.join(' and ')
  if (names.length === 3) return `${names[0]}, ${names[1]} and ${names[2]}`
  return `${names[0]}, ${names[1]} and ${names.length - 2} others`
}

/** Those who keep waking each other: the ones with the most turns, at least the two it takes. */
export function circling(chain: ChainSummary): { name: string }[] {
  const often = chain.turns.filter((turn) => turn.turns >= 3)
  return (often.length >= 2 ? often : chain.turns).map((turn) => turn.account)
}

/** "Smoke Tester started it 10 minutes ago, 8 turns so far." */
export function startedWords(chain: ChainSummary): string {
  const turns = countLabel(
    chain.turns.reduce((sum, turn) => sum + turn.turns, 0),
    'turn',
  )
  const when = formatRelative(chain.startedAt)
  return `${chain.startedBy ? `${chain.startedBy.name} started it ${when}` : `It started ${when}`}, ${turns} so far.`
}

/** The steps that led to the message, the first one first. */
export function pathOf(chain: WakeChain): WakeStep[] {
  const steps = new Map(chain.steps.map((step) => [step.eventId, step]))
  return chain.ledHere.flatMap((id) => steps.get(id) ?? [])
}

/** Where a step happened, to open it. */
export function stepHref(step: WakeStep): string | null {
  if (!step.href) return null
  return step.messageId && !step.task ? `${step.href}#message-${step.messageId}` : step.href
}

/** Where a step happened, in a word or two. */
export function placeOf(step: WakeStep): string | null {
  if (step.task) return `${step.task.key} ${step.task.title}`
  if (step.conversationKind === 'channel' && step.conversationName) return `#${step.conversationName}`
  if (step.conversationName) return step.conversationName
  if (step.conversationKind === 'dm') return 'Direct message'
  if (step.conversationKind === 'group') return 'Group'
  return step.conversationKind === 'thread' ? 'Thread' : null
}
