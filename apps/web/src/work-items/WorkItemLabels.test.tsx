import { act, cleanup, render, screen } from '@testing-library/react'
import { Profiler } from 'react'
import { afterEach, expect, it, vi } from 'vitest'

import { WorkItemLabels } from './WorkItemLabels'

afterEach(() => {
  cleanup()
  vi.unstubAllGlobals()
  vi.restoreAllMocks()
})

it('fits the labels before paint without redrawing them for unchanged measurements', () => {
  let width = 200
  let measure: () => void
  vi.stubGlobal('ResizeObserver', class {
    constructor(callback: () => void) { measure = callback }
    observe() {}
    disconnect() {}
  })
  vi.spyOn(HTMLElement.prototype, 'clientWidth', 'get').mockImplementation(() => width)
  vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockImplementation(function (this: HTMLElement) {
    return new DOMRect(0, 0, this.hasAttribute('data-chip') ? 80 : 20, 20)
  })

  const rendered = vi.fn()
  const labels = [{ id: 'bug', name: 'Bug', color: '#ee3030' }, { id: 'review', name: 'Review', color: '#eebb22' }]
  render(
    <Profiler id="labels" onRender={rendered}>
      <WorkItemLabels fit labels={labels} />
    </Profiler>,
  )
  act(() => measure())
  expect(rendered).toHaveBeenCalledTimes(1)

  width = 120
  act(() => measure())
  expect(screen.getByLabelText('1 more: Review')).toBeVisible()
  width = 200
  act(() => measure())
  expect(screen.queryByLabelText('1 more: Review')).toBeNull()
})
