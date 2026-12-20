import { describe, expect, it } from 'vitest'

import { boxesOf, cardOf, cardsOf, newCard, sameBoxes, sameCards } from './cards'

const PAGE = '01a2917a-fe17-7f82-a077-e40dcf509a1e'
type Element = { id: string; x: number; y: number; width: number; height: number; angle?: number; isDeleted?: boolean; customData?: Record<string, unknown> | null }
const box = (id: string, extra: Partial<Element> = {}): Element => ({ id, x: 10, y: 20, width: 280, height: 88, ...extra })
const card = (id: string, kind = 'page', thing = PAGE) => box(id, { customData: { resource: { kind, id: thing } } })

describe('cards on a board', () => {
  it('reads the thing a card stands for and takes nothing else for a card', () => {
    expect(cardOf(card('a'))).toEqual({ kind: 'page', thingId: PAGE })
    for (const customData of [null, {}, { resource: 'page' }, { resource: { kind: 'page', id: 'not-an-id' } }, { resource: { kind: 'Page!', id: PAGE } }]) {
      expect(cardOf({ customData })).toBeNull()
    }
  })

  it('lists live cards with where they sit', () => {
    const cards = cardsOf([box('plain'), card('a'), card('gone', 'sheet', PAGE), { ...card('b', 'sheet'), isDeleted: false, angle: 0.5 }].map((element) => (element.id === 'gone' ? { ...element, isDeleted: true } : element)))
    expect(cards.map((entry) => [entry.id, entry.kind, entry.angle])).toEqual([
      ['a', 'page', 0],
      ['b', 'sheet', 0.5],
    ])
    expect(sameCards(cards, cardsOf([card('a'), { ...card('b', 'sheet'), angle: 0.5 }]))).toBe(true)
    expect(sameCards(cards, cardsOf([{ ...card('a'), x: 11 }, { ...card('b', 'sheet'), angle: 0.5 }]))).toBe(false)
  })

  it('gives the boxes of the elements asked for, turned the right way round', () => {
    const boxes = boxesOf([box('a'), box('b', { x: 100, width: -40 }), { ...box('c'), isDeleted: true }], ['b', 'c', 'missing'])
    expect(boxes).toEqual({ b: { x: 60, y: 20, width: 40, height: 88, angle: 0 } })
    expect(sameBoxes(boxes, { b: { x: 60, y: 20, width: 40, height: 88, angle: 0 } })).toBe(true)
    expect(sameBoxes(boxes, {})).toBe(false)
  })

  it('starts a new card centred where it was asked for, holding only the thing’s kind and id', () => {
    const made = newCard({ kind: 'sheet', id: PAGE }, { x: 500, y: 300 })
    expect([made.x, made.y, made.width, made.height]).toEqual([360, 256, 280, 88])
    expect(made.customData).toEqual({ resource: { kind: 'sheet', id: PAGE } })
    expect(cardOf(made)).toEqual({ kind: 'sheet', thingId: PAGE })
  })
})
