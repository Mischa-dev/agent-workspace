import { expect, it } from 'vitest'

import type { DropTarget } from '../ui/useBoardDrag'
import { boardDropStep, boardNeighbor } from './boardKeys'

const columns = [{ key: 'next', size: 2 }, { key: 'locked', size: 1 }, { key: 'active', size: 0 }]
const lanes = [{ key: 'one' }, { key: 'retired' }, { key: 'two' }]
const start = { columnKey: 'next', laneKey: 'one', index: 2 }

function step(from: DropTarget, key: string) {
  return boardDropStep(from, key, columns, lanes, (column) => column.key !== 'locked', (lane) => lane !== 'retired', (column) => column.size)
}

it('can read a locked column and carry a card past it into the only slot of an empty one', () => {
  expect(boardNeighbor(columns, 'next', 'ArrowRight')?.key).toBe('locked')
  expect(step(start, 'ArrowRight')).toEqual({ ...start, columnKey: 'active', index: 0 })
  expect(step(start, 'ArrowLeft')).toBeUndefined()
  expect(step({ ...start, columnKey: 'gone' }, 'ArrowRight')).toBeUndefined()
})

it('crosses a skipped lane in both directions and keeps the last slot reachable', () => {
  const top = { ...start, laneKey: 'two', index: 0 }
  expect(step({ ...start, index: 1 }, 'ArrowDown')).toEqual(start)
  expect(step(start, 'ArrowDown')).toEqual(top)
  expect(step(top, 'ArrowUp')).toEqual(start)
  expect(step({ ...top, index: 2 }, 'ArrowDown')).toBeUndefined()
})
