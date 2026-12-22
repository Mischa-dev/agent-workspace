import { act, cleanup, fireEvent, render, screen } from '@testing-library/react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { MemoryRouter } from 'react-router-dom'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { ReactNode } from 'react'

import type { ConversationTimelineEntry, ReplyRequest } from '../conversations/types'
import { AlertsOffer } from './AlertsOffer'
import { alertsOffer, declineAlerts, declinedAlerts, readAlerts, rememberAlertsOn, waitingOn } from './whenToOffer'
import { keepAlerts } from './keepAlerts'

const push = vi.hoisted(() => ({
  support: 'supported',
  here: null as string | null,
  enable: vi.fn(),
  shows: true,
}))
vi.mock('../settings/account/pushDevice', () => ({
  PushPermissionDenied: class PushPermissionDenied extends Error {},
  currentEndpointHash: async () => push.here,
  enablePushHere: push.enable,
  pushSupport: () => push.support,
}))
vi.mock('../settings/account/usageApi', async (original) => ({
  ...(await original<typeof import('../settings/account/usageApi')>()),
  listDevices: async () => ({ devices: [] }),
}))
vi.mock('../auth/session', () => ({ useAuthenticatedSession: () => ({ user: { actorId: 'me' } }) }))
vi.mock('../experience/layout', () => ({ useHomeExperience: () => ({ shows: () => push.shows }) }))

const DAY = 24 * 60 * 60 * 1000
const permission = (value: NotificationPermission) => vi.stubGlobal('Notification', { permission: value })

function show(offer: ReactNode) {
  return render(
    <QueryClientProvider client={new QueryClient()}>
      <MemoryRouter>{offer}</MemoryRouter>
    </QueryClientProvider>,
  )
}

beforeEach(() => {
  window.localStorage.clear()
  push.support = 'supported'
  push.here = null
  push.shows = true
  push.enable.mockReset()
  permission('default')
})
afterEach(() => {
  cleanup()
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

describe('whether to offer alerts', () => {
  it('asks only where the browser can and hasn’t been answered', () => {
    expect(alertsOffer('me')).toBe('ask')
    permission('granted')
    expect(alertsOffer('me')).toBeNull()
    permission('denied')
    expect(alertsOffer('me')).toBeNull()
    push.support = 'unsupported'
    expect(alertsOffer('me')).toBeNull()
    vi.stubGlobal('navigator', { userAgent: 'Mozilla/5.0 (iPhone; CPU iPhone OS 19_0 like Mac OS X) Safari', maxTouchPoints: 5 })
    expect(alertsOffer('me')).toBe('install')
  })

  it('takes “Not now” for two weeks, then three months, then for good, per person', () => {
    declineAlerts('me', 0)
    expect(declinedAlerts('me', 13 * DAY)).toBe(true)
    expect(declinedAlerts('me', 15 * DAY)).toBe(false)
    expect(declinedAlerts('someone-else', DAY)).toBe(false)
    declineAlerts('me', 15 * DAY)
    expect(declinedAlerts('me', 100 * DAY)).toBe(true)
    expect(declinedAlerts('me', 106 * DAY)).toBe(false)
    declineAlerts('me', 106 * DAY)
    expect(declinedAlerts('me', 10_000 * DAY)).toBe(true)
  })

  it('names who the reader waits on, and nobody else’s wait', () => {
    const entry = (id: string, author: string) => ({ message: { id, author: { id: author } } }) as unknown as ConversationTimelineEntry
    const request = (messageId: string, displayName: string, status = 'pending') => ({ messageId, status, agent: { displayName } }) as unknown as ReplyRequest
    const entries = [entry('mine', 'me'), entry('theirs', 'them')]
    expect(waitingOn([request('mine', 'Comet')], entries, 'me')).toBe('Comet')
    expect(waitingOn([request('theirs', 'Comet')], entries, 'me')).toBeNull()
    expect(waitingOn([request('mine', 'Comet', 'answered')], entries, 'me')).toBeNull()
    expect(waitingOn([request('mine', 'Comet'), request('mine', 'Mizu', 'claimed')], entries, 'me')).toBe('someone')
  })
})

describe('the offer', () => {
  it('waits a few seconds, stays when the answer comes, and turns alerts on', async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true })
    push.enable.mockResolvedValue({ endpointHash: 'abc' })
    const view = show(<AlertsOffer waitingFor="Comet" />)
    expect(screen.queryByRole('button')).toBeNull()
    act(() => void vi.advanceTimersByTime(4100))
    await screen.findByText('Get an alert when Comet answers?')
    view.rerender(
      <QueryClientProvider client={new QueryClient()}>
        <MemoryRouter>
          <AlertsOffer waitingFor={null} />
        </MemoryRouter>
      </QueryClientProvider>,
    )
    fireEvent.click(await screen.findByRole('button', { name: 'Turn on alerts' }))
    await vi.waitFor(() => expect(readAlerts('me').on).toBe('abc'))
    await vi.waitFor(() => expect(screen.queryByText(/Get an alert/)).toBeNull())
  })

  it('never asks the browser before a yes, and goes away on “Not now”', async () => {
    show(<AlertsOffer approving />)
    fireEvent.click(await screen.findByRole('button', { name: 'Not now' }))
    expect(screen.queryByText(/Get an alert/)).toBeNull()
    expect(push.enable).not.toHaveBeenCalled()
    expect(alertsOffer('me')).toBeNull()
  })

  it('stays away where the layout leaves it out', () => {
    push.shows = false
    show(<AlertsOffer approving />)
    expect(screen.queryByText(/Get an alert/)).toBeNull()
  })
})

describe('keeping alerts working', () => {
  it('registers a changed address again, and only for someone who turned them on', async () => {
    permission('granted')
    push.here = 'new'
    push.enable.mockResolvedValue({ endpointHash: 'new' })
    await keepAlerts('me')
    expect(push.enable).not.toHaveBeenCalled()
    rememberAlertsOn('me', 'old')
    await keepAlerts('me')
    expect(push.enable).toHaveBeenCalledOnce()
    await keepAlerts('me')
    expect(push.enable).toHaveBeenCalledOnce()
  })

  it('never asks again once permission was taken back', async () => {
    rememberAlertsOn('me', 'old')
    permission('denied')
    await keepAlerts('me')
    expect(push.enable).not.toHaveBeenCalled()
    expect(readAlerts('me').on).toBeUndefined()
  })
})
