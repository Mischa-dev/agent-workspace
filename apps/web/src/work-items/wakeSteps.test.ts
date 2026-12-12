import { describe, expect, it } from 'vitest'

import type { WakeView } from '../api/generated/operations'
import { claimStep, deliveryStep, outcomeStep } from './wakeSteps'

function wake(change: Partial<WakeView> = {}): WakeView {
  return {
    account: { id: 'a', name: 'Rook' },
    at: '2026-12-12T10:00:00Z',
    claim: { state: 'none' },
    delivery: { expected: true, state: 'accepted', attempts: 1, status: 200 },
    eventId: 'evt_1',
    kind: 'assigned',
    outcome: { state: 'none' },
    ...change,
  }
}

describe('wake steps', () => {
  it('never reads a delivered call as work started', () => {
    expect(deliveryStep(wake())).toMatchObject({ label: 'Delivered', tone: 'success' })
    expect(claimStep(wake()).label).toBe('Not picked up')
    expect(outcomeStep(wake())).toBeNull()
  })

  it('says why a delivery or a claim fell through', () => {
    expect(deliveryStep(wake({ delivery: { expected: true, state: 'failed', attempts: 3, status: 503 } }))).toMatchObject({
      label: 'Not delivered',
      title: 'Gave up after 3 tries, last answered 503',
    })
    expect(deliveryStep(wake({ delivery: { expected: false, state: 'none', attempts: 0 } })).label).toBe('Read from their feed')
    expect(claimStep(wake({ claim: { state: 'refused', refusedBecause: 'wake_claimed' } })).title).toBe(
      'Refused because another claim already used this wake.',
    )
    expect(claimStep(wake({ claim: { state: 'unverified' } })).tone).toBe('warning')
  })

  it('names what was left on the task', () => {
    expect(outcomeStep(wake({ outcome: { state: 'result', at: '2026-12-12T11:00:00Z' } }))?.label).toBe('Result')
    expect(outcomeStep(wake({ outcome: { state: 'blocker' } }))?.label).toBe('Blocked')
    expect(outcomeStep(wake({ outcome: { state: 'expired' } }))?.label).toBe('Claim ran out')
  })
})
