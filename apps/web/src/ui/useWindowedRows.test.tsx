import { act, cleanup, renderHook } from '@testing-library/react'
import { useLayoutEffect } from 'react'
import { afterEach, expect, it, vi } from 'vitest'

import { useWindowedRows } from './useWindowedRows'

afterEach(() => {
  cleanup()
  vi.useRealTimers()
  vi.restoreAllMocks()
})

it('does not redraw the same rows between scroll steps, and remeasures when row heights change', () => {
  vi.useFakeTimers()
  const scroller = document.createElement('div')
  scroller.style.overflowY = 'auto'
  Object.defineProperty(scroller, 'clientHeight', { value: 100 })
  const list = { current: document.createElement('div') }
  scroller.append(list.current)
  vi.spyOn(list.current, 'getBoundingClientRect').mockImplementation(() => new DOMRect(0, -scroller.scrollTop))
  const scroll = (top: number) => act(() => {
    scroller.scrollTop = top
    scroller.dispatchEvent(new Event('scroll'))
    vi.advanceTimersByTime(20)
  })

  const commit = vi.fn()
  const { result, rerender } = renderHook((heights: number[]) => {
    const rows = useWindowedRows(list, heights, 0)
    useLayoutEffect(() => { commit(rows.start, rows.end) })
    return rows
  }, { initialProps: Array.from({ length: 10_000 }, () => 50) })

  expect(result.current).toMatchObject({ start: 0, end: 3 })
  commit.mockClear()
  for (let top = 1; top <= 20; top++) scroll(top)
  expect(commit).not.toHaveBeenCalled()

  // The last 20 px did not move the old window, but do move this one.
  rerender(Array.from({ length: 10_000 }, () => 15))
  expect(result.current).toMatchObject({ start: 1, end: 9, before: 15 })
  scroll(90_000)
  expect(result.current).toMatchObject({ start: 6000, end: 6007, before: 90_000 })
})
