import { act, cleanup, render } from '@testing-library/react'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'

import { BoardCardList } from './BoardCardList'

const cards = Array.from({ length: 50 }, (_, index) => <li key={index} tabIndex={0}>Task {index}</li>)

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
  const view = render(<BoardCardList column={0} immediate={false}>{cards}</BoardCardList>)
  const first = view.getByText('Task 0')
  expect(view.getByRole('list')).toHaveAttribute('aria-busy', 'true')
  act(() => vi.advanceTimersToNextFrame())
  expect(view.getAllByRole('listitem')).toHaveLength(15)
  act(() => vi.advanceTimersToNextFrame())
  expect(view.getByRole('list')).not.toHaveAttribute('aria-busy')
  expect(view.getAllByRole('listitem').map((card) => card.textContent)).toEqual(cards.map((_, i) => `Task ${i}`))
  expect(view.getByText('Task 0')).toBe(first)
})

it('keeps the entire page mounted once a keyboard or drag action needs it', () => {
  const view = render(<BoardCardList column={0} immediate={false}>{cards}</BoardCardList>)
  const first = view.getByText('Task 0')
  first.focus()
  view.rerender(<BoardCardList column={0} immediate>{cards}</BoardCardList>)
  expect(first).toHaveFocus()
  view.rerender(<BoardCardList column={0} immediate={false}>{cards}</BoardCardList>)
  expect(view.getByText('Task 49')).toBeVisible()
  expect(first).toHaveFocus()
})

it('keeps the edge of the next column on a phone and mounts the rest after paint', () => {
  vi.stubGlobal('innerWidth', 390)
  const view = render(<>
    <BoardCardList column={1} immediate={false}>{cards}</BoardCardList>
    <BoardCardList column={2} immediate={false}>{cards}</BoardCardList>
  </>)
  const [edge, later] = view.getAllByRole('list')
  expect(edge.children).toHaveLength(15)
  expect(later.children).toHaveLength(0)
  act(() => vi.advanceTimersByTime(50))
  expect(edge.children).toHaveLength(50)
  expect(later.children).toHaveLength(50)
})
