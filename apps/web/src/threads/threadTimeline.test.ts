import { expect, it } from 'vitest'

import { pendingRunRequest } from './threadTimeline'
import type { ThreadRequest } from './threadTypes'

it('prioritizes a run request the reader may answer and keeps other requests read-only', () => {
  const waiting: ThreadRequest = {
    id: 'ledger', runId: 'reconcile', status: 'open', kind: 'approval', title: 'Accept the export?',
    addressedAccounts: [], addressedRoles: [], allowText: true, options: [],
    raisedBy: 'finch', createdAt: '2026-01-02T12:00:00Z', version: 1, mayAnswer: false,
  }
  const mine = { ...waiting, id: 'report', mayAnswer: true }
  const others = [{ ...mine, id: 'settled', status: 'answered' }, { ...mine, id: 'separate', runId: null }]
  expect(pendingRunRequest(others)).toBeUndefined()
  expect(pendingRunRequest([...others, waiting, mine])).toBe(mine)
  expect(pendingRunRequest([...others, waiting])).toBe(waiting)
})
