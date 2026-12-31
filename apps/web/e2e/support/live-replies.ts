import { expect, test as base, type APIRequestContext, type Page, type WebSocketRoute } from '@playwright/test'

import type { LiveResume } from '../../src/realtime/live/api'
import { parseServerFrame } from '../../src/realtime/live/protocol'
import { parseRealtimeEnvelope } from '../../src/realtime/realtimeModel'
import { storageStatePath, webOrigin } from '../environment'
import { APPEARANCE, type agentIn } from './acceptance'
import { look } from './review'

// AWD-350. The browser is the person. A scripted peer on the local v2
// boundary stands in for an adapter. It has no inherited session, webhook,
// provider or runner. Each walk has its own space and connections.
export const test = base.extend<{ bare: APIRequestContext }>({
  storageState: storageStatePath,
  viewport: { width: 1440, height: 900 },
  page: async ({ page }, provide) => {
    page.setDefaultTimeout(10_000)
    await page.addInitScript(APPEARANCE)
    await provide(page)
  },
  bare: async ({ playwright }, provide) => {
    const bare = await playwright.request.newContext({ baseURL: webOrigin, storageState: { cookies: [], origins: [] } })
    try {
      await provide(bare)
    } finally {
      await bare.dispose()
    }
  },
})

export type Peer = Awaited<ReturnType<typeof agentIn>>

export async function checkLayout(page: Page, name: string) {
  if (process.env.E2E_LOOK) return look(page, name)
  await expect.poll(() => page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth)).toBeLessThanOrEqual(1)
}

export async function claim(peer: Peer) {
  const { requests } = await peer.done('inbox_list', {})
  expect(requests).toHaveLength(1)
  expect(requests[0].status).toBe('pending')
  return peer.done('reply_claim', { requestId: requests[0].requestId })
}

export function live(page: Page, peer: Peer) {
  return page.getByRole('article', { name: `${peer.name} is answering`, exact: true })
}

/** Keep the real socket and resume endpoint. Drop the connection, then
 * hold its next resume until the agent has made the missed writes. */
export async function wire(page: Page) {
  let current: WebSocketRoute
  let ready = 0
  const messages = new Set<string>()
  const drafts = new Set<string>()
  await page.routeWebSocket('**/live/v1/socket', (client) => {
    const server = client.connectToServer()
    server.onMessage((message) => {
      const frame = parseServerFrame(JSON.parse(message.toString()))
      if (frame?.type === 'ready') {
        current = client
        ready++
      }
      client.send(message)
      // Duplicate delivery must not append text twice or add another row.
      if (frame?.type === 'reply.live') {
        client.send(message)
        if (frame.wire.text && typeof frame.wire.requestId === 'string') drafts.add(frame.wire.requestId)
      } else if (frame?.type === 'event') {
        const event = parseRealtimeEnvelope(frame.event)
        if (event?.type !== 'message.created' || typeof event.payload.messageId !== 'string') return
        client.send(message)
        messages.add(event.payload.messageId)
      }
    })
  })
  return {
    messages, drafts,
    async miss(write: () => Promise<void>) {
      const connected = ready
      expect(connected).toBeGreaterThan(0)
      const resume = '**/api/v2/live/resume?*'
      let release!: () => void
      const gate = new Promise<void>((resolve) => { release = resolve })
      await page.route(resume, async (route) => {
        await gate
        await route.continue()
      }, { times: 1 })
      const waiting = page.waitForRequest(resume)
      const resumed = page.waitForResponse(resume)
      await current.close({ code: 1001, reason: 'Test connection drop' })
      const request = await waiting
      try {
        await write()
      } finally {
        release()
      }
      const response = await resumed
      expect(response.ok()).toBe(true)
      const { events, resync, more, position } = await response.json() as LiveResume
      expect(resync).toBe(false)
      expect(more).toBe(false)
      const after = new URL(request.url()).searchParams.get('after')
      expect(after).toMatch(/^\d+$/)
      await expect.poll(() => ready).toBeGreaterThan(connected)
      return { after: BigInt(after!), events, position: BigInt(position) }
    },
  }
}
