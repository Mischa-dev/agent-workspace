import { spaceHref } from '../app/href'

// Two designs beside each other: what the address holds, and what a change
// of it means for the frames that are already running.

/** One of the two: an artifact on one saved design, or (null) on its newest. */
export type Compared = { artifactId: string; design: number | null }
/** The two; `right` is null once one was closed and the other stays. */
export type Pair = { left: Compared; right: Compared | null }
export type Side = keyof Pair
/** Where a frame sits in the document. It never moves: a browser loads a moved frame again. */
export type Slot = 'a' | 'b'

export const otherSide = (side: Side): Side => (side === 'left' ? 'right' : 'left')
export const otherSlot = (slot: Slot): Slot => (slot === 'a' ? 'b' : 'a')

/** The design an address names, or null when it names none that could be one. */
export function designIn(value: string | null): number | null {
  return value && /^[1-9][0-9]{0,8}$/.test(value) ? Number(value) : null
}

/** An artifact's own page, on the design it was compared on. */
export function artifactHref(spaceId: string, { artifactId, design }: Compared): string {
  return spaceHref(spaceId, `/artifacts/${encodeURIComponent(artifactId)}${design ? `?design=${design}` : ''}`)
}

/** A comparison's address: the left one's, then the right one, if there is one. It names both, and says nothing about either. */
export function compareHref(spaceId: string, { left, right }: Pair): string {
  const search = new URLSearchParams()
  if (left.design) search.set('design', String(left.design))
  if (right?.design) search.set('otherDesign', String(right.design))
  const query = search.toString()
  return spaceHref(spaceId, `/artifacts/${encodeURIComponent(left.artifactId)}/compare${right ? `/${encodeURIComponent(right.artifactId)}` : ''}${query ? `?${query}` : ''}`)
}

export const capital = (word: string) => `${word[0].toUpperCase()}${word.slice(1)}`

export const sameDesign = (one: Compared, two: Compared) => one.artifactId === two.artifactId && one.design === two.design

/**
 * Which slot is on the left once the address says `next`: the one that
 * leaves the most frames where they are. Trading sides moves the slots and
 * closing the left one keeps the right one's, so a frame that is still shown
 * never loads again. `closed` settles it when both showed the same design.
 */
export function leftSlotAfter(before: Pair, next: Pair, leftIn: Slot, closed?: Slot): Slot {
  const twins = before.right !== null && sameDesign(before.left, before.right)
  const staying = (left: Slot) =>
    (['a', 'b'] as const).filter((slot) => {
      const was = slot === leftIn ? before.left : before.right
      const is = slot === left ? next.left : next.right
      return was && is && sameDesign(was, is) && !(twins && slot === closed)
    }).length
  const other = otherSlot(leftIn)
  return staying(other) > staying(leftIn) ? other : leftIn
}

/** The narrowest and widest the left one gets, in percent. */
export const MIN_SHARE = 25
export const MAX_SHARE = 75
export const EVEN_SHARE = 50
export const clampShare = (share: number) => Math.min(MAX_SHARE, Math.max(MIN_SHARE, Math.round(share)))
