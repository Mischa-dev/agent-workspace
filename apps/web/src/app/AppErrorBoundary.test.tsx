import { cleanup, fireEvent, render, screen } from '@testing-library/react'
import { afterEach, describe, expect, it, vi } from 'vitest'

import { AppErrorBoundary } from './AppErrorBoundary'
import { failingComponent } from './failingComponent'

const reportError = vi.hoisted(() => vi.fn())
vi.mock('../telemetry/reportErrors', () => ({ reportError }))
const reloadForCode = vi.hoisted(() => vi.fn())
vi.mock('./missingCode', async (original) => ({ ...(await original<typeof import('./missingCode')>()), reloadForCode }))

let broken = true

function Flaky() {
  if (broken) {
    throw new Error('Cannot read properties of undefined')
  }
  return <p>Back to work</p>
}

afterEach(() => {
  cleanup()
  reportError.mockReset()
  reloadForCode.mockReset()
  window.sessionStorage.clear()
  vi.restoreAllMocks()
  broken = true
})

describe('AppErrorBoundary', () => {
  it('reports the error and recovers on Try again', () => {
    vi.spyOn(console, 'error').mockImplementation(() => undefined)
    render(
      <AppErrorBoundary>
        <Flaky />
      </AppErrorBoundary>,
    )

    expect(screen.getByRole('alert')).toHaveTextContent('Something went wrong on this page')
    expect(reportError).toHaveBeenCalledTimes(1)
    expect(reportError).toHaveBeenCalledWith('Cannot read properties of undefined', 'react:Flaky')

    broken = false
    fireEvent.click(screen.getByRole('button', { name: 'Try again' }))
    expect(screen.getByText('Back to work')).toBeInTheDocument()
    expect(screen.queryByRole('button', { name: 'Reload workspace' })).toBeNull()
  })

  it('clears the error when the address changes, so Back works again', () => {
    vi.spyOn(console, 'error').mockImplementation(() => undefined)
    const { rerender } = render(
      <AppErrorBoundary resetKey="/broken">
        <Flaky />
      </AppErrorBoundary>,
    )
    expect(screen.getByRole('alert')).toHaveTextContent('Something went wrong on this page')

    broken = false
    rerender(
      <AppErrorBoundary resetKey="/home">
        <Flaky />
      </AppErrorBoundary>,
    )
    expect(screen.getByText('Back to work')).toBeInTheDocument()
  })

  it('loads the page again, once, when a part’s code didn’t arrive', () => {
    vi.spyOn(console, 'error').mockImplementation(() => undefined)
    const Missing = () => {
      throw new TypeError('Failed to fetch dynamically imported module: http://localhost/assets/Part-abc.js')
    }
    const page = () => render(<AppErrorBoundary><Missing /></AppErrorBoundary>)
    const first = page()
    expect(reloadForCode).toHaveBeenCalledTimes(1)
    expect(screen.queryByRole('alert')).toBeNull()
    first.unmount()

    // Still missing right after that: it says so instead of going round.
    window.sessionStorage.setItem('aw.reloaded-for-code', String(Date.now()))
    page()
    expect(screen.getByRole('alert')).toHaveTextContent('Something went wrong on this page')
    expect(reloadForCode).toHaveBeenCalledTimes(1)
  })

  it('names the failing component without URLs', () => {
    expect(failingComponent('\n    at ThreadPage (http://localhost:5173/src/threads/ThreadPage.tsx:10:3)\n    at div')).toBe(
      'ThreadPage',
    )
    expect(failingComponent('\nThreadPage@http://localhost/x.js:1:1')).toBe('ThreadPage')
    expect(failingComponent(undefined)).toBeUndefined()
  })
})
