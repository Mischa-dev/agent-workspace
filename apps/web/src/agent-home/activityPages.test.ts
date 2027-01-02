import { describe, expect, it } from 'vitest'

import { withNewest } from './activityPages'

const page = (positions: number[], nextBefore: number | null) => ({ entries: positions.map((position) => ({ position })), nextBefore })
const shown = (data: ReturnType<typeof withNewest>) => data.pages.flatMap((held) => held.entries.map((entry) => entry.position))

describe('the newest page of an agent’s activity, read again', () => {
  const held = { pages: [page([9, 8, 7], 7), page([6, 5, 4], 4)], pageParams: [null, 7] }

  it('adds what is new and loses nothing before the next page', () => {
    const next = withNewest(held, page([11, 10, 9], 9))
    expect(shown(next)).toEqual([11, 10, 9, 8, 7, 6, 5, 4])
    expect(next.pages[0].nextBefore).toBe(7)
  })

  it('drops an entry the reader no longer sees', () => {
    // The fresh page reaches into the second one, which keeps its own.
    expect(shown(withNewest(held, page([9, 7, 6], 6)))).toEqual([9, 7, 6, 5, 4])
  })

  it('starts again when more happened than one page holds', () => {
    const next = withNewest(held, page([20, 19, 18], 18))
    expect(shown(next)).toEqual([20, 19, 18])
    expect(next.pageParams).toEqual([null])
  })

  it('keeps the older work opened under a first page with nothing to show', () => {
    const quiet = { pages: [page([], 1000), page([500, 499], 400)], pageParams: [null, 1000] }
    const next = withNewest(quiet, page([], 1001))
    expect(shown(next)).toEqual([500, 499])
    expect(next.pages[0].nextBefore).toBe(1000)
    expect(shown(withNewest(quiet, page([1500], 1001)))).toEqual([1500, 500, 499])
  })

  it('is the fresh page alone when that is everything', () => {
    expect(shown(withNewest({ pages: [page([2, 1], null)], pageParams: [null] }, page([3, 2, 1], null)))).toEqual([3, 2, 1])
  })
})
