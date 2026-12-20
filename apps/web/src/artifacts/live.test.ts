import { QueryClient } from '@tanstack/react-query'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import { opKey } from '../api/ops'
import { COLLECTION_DELAY_MS } from '../realtime/liveDocuments'
import artifactChanged from './live'
import { onArtifactSignal, type ArtifactSignal } from './signals'

const SHEET = '01a00000-0000-7000-8000-000000000001'
const OTHER = '01a00000-0000-7000-8000-000000000002'

describe('an artifact follows the sheet it reads', () => {
  beforeEach(() => vi.useFakeTimers())
  afterEach(() => vi.useRealTimers())

  it('asks again and rereads what it depends on when a named range changes', () => {
    const client = new QueryClient()
    const reads = opKey('artifact_get', { artifactId: 'reads', revision: null })
    const apart = opKey('artifact_get', { artifactId: 'apart', revision: null })
    client.setQueryData(reads, { dependencies: [{ thingId: SHEET, name: 'totals' }] })
    client.setQueryData(apart, { dependencies: [{ thingId: OTHER, name: 'totals' }] })
    const heard: ArtifactSignal[] = []
    const stop = onArtifactSignal((change) => heard.push(change))

    artifactChanged(client, { type: 'sheet.ranges_changed', projectId: 'space', payload: { sheetId: SHEET } })
    // A change to its cells in the same moment is its own signal, not swallowed by the first.
    artifactChanged(client, { type: 'sheet.updated', projectId: 'space', payload: { sheetId: SHEET } })
    expect(heard).toEqual([])
    // Only the burst's delay: running every timer would also clear the unobserved queries.
    vi.advanceTimersByTime(COLLECTION_DELAY_MS)
    stop()

    expect(heard).toEqual([{ sheetId: SHEET }, { sheetId: SHEET }])
    expect(client.getQueryState(reads)?.isInvalidated).toBe(true)
    expect(client.getQueryState(apart)?.isInvalidated).toBe(false)
  })
})
