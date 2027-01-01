import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import { loadPage } from './routes'
import { warmLinks } from './warm'

vi.mock('./routes', () => ({ loadPage: vi.fn() }))

describe('reading links ahead', () => {
  let stop: () => void
  const link = document.createElement('a')
  const child = document.createElement('span')
  const open = vi.fn()

  beforeEach(() => {
    vi.useFakeTimers()
    window.history.replaceState(null, '', '/w/acme/home')
    window.awStart = { open, take: () => null, drop: () => {}, config: Promise.resolve(new Response()) }
    link.href = '/w/acme/messages?filter=people'
    link.append(child)
    document.body.append(link)
    stop = warmLinks()
  })

  afterEach(() => {
    stop()
    link.remove()
    delete window.awStart
    vi.clearAllMocks()
    vi.unstubAllGlobals()
    vi.useRealTimers()
  })

  it('does not load every page crossed on the way to a link', () => {
    link.dispatchEvent(new MouseEvent('pointerover', { bubbles: true }))
    link.dispatchEvent(new MouseEvent('pointerout', { bubbles: true, relatedTarget: document.body }))
    vi.advanceTimersByTime(100)
    expect(loadPage).not.toHaveBeenCalled()
    expect(open).not.toHaveBeenCalled()
  })

  it('keeps the countdown while moving inside the same link and opens immediately on a tap', () => {
    link.dispatchEvent(new MouseEvent('pointerover', { bubbles: true }))
    vi.advanceTimersByTime(40)
    link.dispatchEvent(new MouseEvent('pointerout', { bubbles: true, relatedTarget: child }))
    child.dispatchEvent(new MouseEvent('pointerover', { bubbles: true, relatedTarget: link }))
    vi.advanceTimersByTime(40)
    expect(open).toHaveBeenCalledExactlyOnceWith('/w/acme/messages?filter=people', '/w/acme/home')
    link.href = '/w/acme/docs'
    child.dispatchEvent(new MouseEvent('pointerdown', { bubbles: true }))
    expect(open).toHaveBeenLastCalledWith('/w/acme/docs', '/w/acme/home')
  })

  it('does not warm when offline or saving data', () => {
    vi.stubGlobal('navigator', { onLine: true, connection: { saveData: true } })
    link.dispatchEvent(new FocusEvent('focusin', { bubbles: true }))
    vi.advanceTimersByTime(100)
    vi.stubGlobal('navigator', { onLine: false })
    link.dispatchEvent(new MouseEvent('pointerdown', { bubbles: true }))
    expect(loadPage).not.toHaveBeenCalled()
    expect(open).not.toHaveBeenCalled()
  })
})
