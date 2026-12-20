/**
 * Cards and marks over a board (AWD-340). A card is an element that stands
 * for another thing of the workspace: it keeps the thing's kind and id
 * under `customData.resource` and nothing the thing says. What shows on it
 * is read for whoever looks, so someone who can't open the thing sees a
 * card and none of its words. Marks are the boxes of a few elements the
 * page draws something over, such as a vote.
 */

/** Where an element sits, in board coordinates. */
export type Box = { x: number; y: number; width: number; height: number; angle: number }

/** A card on the board: the element, and the thing it stands for. */
export type BoardCard = Box & { id: string; kind: string; thingId: string }

type ElementLike = {
  id: string
  x: number
  y: number
  width: number
  height: number
  angle?: number
  isDeleted?: boolean
  customData?: Record<string, unknown> | null
}

/** How big a new card is, in board units. */
export const CARD_SIZE = { width: 280, height: 88 }

const THING_KIND = /^[a-z_]{1,32}$/
const THING_ID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i

/** The thing an element is a card of, when it is one. */
export function cardOf(element: Pick<ElementLike, 'customData'>): { kind: string; thingId: string } | null {
  const resource = element.customData?.resource
  if (!resource || typeof resource !== 'object') return null
  const { kind, id } = resource as { kind?: unknown; id?: unknown }
  if (typeof kind !== 'string' || typeof id !== 'string' || !THING_KIND.test(kind) || !THING_ID.test(id)) return null
  return { kind, thingId: id }
}

const boxOf = (element: ElementLike): Box => {
  // A shape dragged leftwards or upwards has a negative size until it is let go.
  const x = Math.min(element.x, element.x + element.width)
  const y = Math.min(element.y, element.y + element.height)
  return { x, y, width: Math.abs(element.width), height: Math.abs(element.height), angle: element.angle ?? 0 }
}

/** The board's live cards, in stacking order. */
export function cardsOf(elements: readonly ElementLike[]): BoardCard[] {
  const cards: BoardCard[] = []
  for (const element of elements) {
    if (element.isDeleted) continue
    const card = cardOf(element)
    if (card) cards.push({ id: element.id, ...card, ...boxOf(element) })
  }
  return cards
}

/** The boxes of the live elements with these ids. */
export function boxesOf(elements: readonly ElementLike[], ids: readonly string[]): Record<string, Box> {
  const boxes: Record<string, Box> = {}
  if (!ids.length) return boxes
  const wanted = new Set(ids)
  for (const element of elements) {
    if (!element.isDeleted && wanted.has(element.id)) boxes[element.id] = boxOf(element)
  }
  return boxes
}

const sameBox = (a: Box, b: Box) => a.x === b.x && a.y === b.y && a.width === b.width && a.height === b.height && a.angle === b.angle

export function sameCards(a: readonly BoardCard[], b: readonly BoardCard[]) {
  return a.length === b.length && a.every((card, index) => card.id === b[index].id && card.kind === b[index].kind && card.thingId === b[index].thingId && sameBox(card, b[index]))
}

export function sameBoxes(a: Record<string, Box>, b: Record<string, Box>) {
  const keys = Object.keys(a)
  return keys.length === Object.keys(b).length && keys.every((key) => key in b && sameBox(a[key], b[key]))
}

/** What a new card element starts as: a plain box, centred on a point. */
export function newCard(thing: { kind: string; id: string }, centre: { x: number; y: number }) {
  return {
    type: 'rectangle' as const,
    x: Math.round(centre.x - CARD_SIZE.width / 2),
    y: Math.round(centre.y - CARD_SIZE.height / 2),
    width: CARD_SIZE.width,
    height: CARD_SIZE.height,
    roughness: 0,
    strokeWidth: 1,
    customData: { resource: { kind: thing.kind, id: thing.id } },
  }
}
