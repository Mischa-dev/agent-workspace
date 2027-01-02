import { describe, expect, it } from 'vitest'

import { circling, namesOf, pathOf, stepHref, type ChainSummary, type WakeChain, type WakeStep } from './words'

const worker = (name: string) => ({ id: name, name, handle: name.toLowerCase(), kind: 'external_agent' })
const step = (eventId: string, more: Partial<WakeStep> = {}): WakeStep => ({
  eventId,
  chainId: 'chain',
  at: '2027-01-02T08:00:00Z',
  hidden: false,
  guessed: false,
  acted: true,
  waiting: false,
  ...more,
})

describe('the words about a chain', () => {
  it('follows only the steps that led to the message, in order', () => {
    const chain = { known: true, steps: [step('a'), step('b'), step('aside'), step('c')], ledHere: ['a', 'c'], guessed: false, cut: false } as WakeChain
    expect(pathOf(chain).map((found) => found.eventId)).toEqual(['a', 'c'])
  })

  it('names those who keep waking each other, not everyone who was there', () => {
    const chain = {
      turns: [
        { account: worker('Wren'), turns: 4 },
        { account: worker('Moss'), turns: 1 },
        { account: worker('Rook'), turns: 3 },
      ],
    } as ChainSummary
    expect(namesOf(circling(chain))).toBe('Wren and Rook')
  })

  it('opens the message where there is one, and the task otherwise', () => {
    expect(stepHref(step('a', { href: '/messages/1', messageId: 'm' }))).toBe('/messages/1#message-m')
    expect(stepHref(step('a', { href: '/projects/1/tasks/2', messageId: 'm', task: { id: '2', spaceId: '1', key: 'AWD-1', title: 'Fix it' } }))).toBe('/projects/1/tasks/2')
    expect(stepHref(step('a'))).toBeNull()
  })
})
