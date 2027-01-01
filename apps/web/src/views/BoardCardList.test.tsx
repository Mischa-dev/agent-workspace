import { act, cleanup, render } from '@testing-library/react'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'

import { BoardCardList, BoardGrid } from './BoardCardList'

const cards = Array.from({ length: 50 }, (_, index) => <li key={index} tabIndex={index === 0 ? 0 : -1}>Task {index}</li>)

function board(immediate = false, group = 'status') {
  return (
    <BoardGrid immediate={immediate} lanes={false}>
      <BoardCardList column={0} first key={group}>{cards}</BoardCardList>
    </BoardGrid>
  )
}

beforeEach(() => {
  vi.useFakeTimers()
  vi.stubGlobal('innerHeight', 900)
})
afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
  vi.useRealTimers()
})

it('paints the first viewport before mounting the remaining loaded cards in order', () => {
  const view = render(board())
  const first = view.getByText('Task 0')
  expect(view.getByRole('list')).toHaveAttribute('aria-busy', 'true')
  act(() => vi.advanceTimersToNextFrame())
  expect(view.getAllByRole('listitem')).toHaveLength(15)
  act(() => vi.advanceTimersToNextFrame())
  expect(view.getByRole('list')).not.toHaveAttribute('aria-busy')
  expect(view.getAllByRole('listitem').map((card) => card.textContent)).toEqual(cards.map((_, i) => `Task ${i}`))
  expect(view.getByText('Task 0')).toBe(first)
})

it('does not shorten the board when regrouping remounts its columns after opening', () => {
  const view = render(board())
  act(() => vi.advanceTimersByTime(50))
  const original = view.getByRole('list')
  expect(original.children).toHaveLength(50)
  view.rerender(board(false, 'priority'))
  const regrouped = view.getByRole('list')
  expect(regrouped).not.toBe(original)
  expect(regrouped.children).toHaveLength(50)
  expect(regrouped).not.toHaveAttribute('aria-busy')
})

it('keeps the entire page mounted once a keyboard or drag action needs it', () => {
  const view = render(board())
  const first = view.getByText('Task 0')
  first.focus()
  view.rerender(board(true))
  expect(first).toHaveFocus()
  view.rerender(board())
  expect(view.getByText('Task 49')).toBeVisible()
  expect(first).toHaveFocus()
})

it('keeps the edge of the next column on a phone and mounts the rest after paint', () => {
  vi.stubGlobal('innerWidth', 390)
  const view = render(
    <BoardGrid immediate={false} lanes={false}>
      <BoardCardList column={1} first>{cards}</BoardCardList>
      <BoardCardList column={2}>{cards}</BoardCardList>
    </BoardGrid>,
  )
  const [edge, later] = view.getAllByRole('list')
  expect(edge.children).toHaveLength(15)
  expect(later.children).toHaveLength(0)
  act(() => vi.advanceTimersByTime(50))
  expect(edge.children).toHaveLength(50)
  expect(later.children).toHaveLength(50)
})

it('keeps the tab stop when the first nonempty column starts offscreen', () => {
  vi.stubGlobal('innerWidth', 390)
  const view = render(
    <BoardGrid immediate={false} lanes={false}>
      <BoardCardList column={0}>{[]}</BoardCardList>
      <BoardCardList column={1}>{[]}</BoardCardList>
      <BoardCardList column={2} first>{cards}</BoardCardList>
      <BoardCardList column={3}>{cards}</BoardCardList>
    </BoardGrid>,
  )
  expect(view.getByText('Task 0')).toHaveAttribute('tabindex', '0')
  expect(view.getAllByRole('listitem')).toHaveLength(15)
})
