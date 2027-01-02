import type { InfiniteData } from '@tanstack/react-query'

type Page = { entries: { position: number }[]; nextBefore?: number | null }

/**
 * The pages held, with the newest one read again. The fresh page reaches
 * down to its `nextBefore`; what the first page held below that stays, so
 * nothing falls between it and the next page. When more happened than one
 * page holds, the pages no longer meet and it starts again from the top.
 */
export function withNewest<P extends Page>(held: InfiniteData<P, number | null>, fresh: P): InfiniteData<P, number | null> {
  const [first, ...older] = held.pages
  const edge = fresh.nextBefore ?? null
  const newest = first?.entries[0]?.position
  // A first page with nothing to show can still have older ones below it.
  const apart = newest === undefined ? !older.length : edge !== null && newest < edge
  if (edge === null || apart) return { pages: [fresh], pageParams: [null] }
  // Where the first page ended: the next one begins just below it.
  const end = first.nextBefore ?? null
  if (!older.length && end !== null && edge <= end) return { pages: [fresh], pageParams: [null] }
  const entries = [
    ...fresh.entries.filter((entry) => end === null || entry.position >= end),
    ...first.entries.filter((entry) => entry.position < edge),
  ]
  return { pages: [{ ...fresh, entries, nextBefore: end }, ...older], pageParams: held.pageParams }
}
