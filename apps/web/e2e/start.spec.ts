import { expect, test, type Locator, type Page, type Request } from '@playwright/test'

import { seededValue, storageStatePath, webOrigin } from './environment'
import { teammate } from './support/acceptance'
import { freshSpace } from './support/review'

// AWD-348: a page asks for everything its first screen reads in one request
// (`GET /api/v1/start`), so no read waits a round trip for the one before.
// The server lists what each page reads (apps/server/src/start/screens.rs).
// This opens the main pages and fails, with the reads to add there, when one
// had to ask for something itself before it could be seen.

test.use({ storageState: storageStatePath })

/**
 * Requests that aren't part of what a page shows, and the details of the
 * request the inbox happens to open first: its card is drawn from the inbox's
 * own answer meanwhile, and which one it is isn't known before that.
 */
const ASIDE = /^\/api\/(v1\/start|v2\/live\/|v1\/telemetry|v1\/auth\/csrf|v2\/(w\/[^/]+\/)?ops\/request_get$)/

/** A read as both sides name it, whatever order its parameters come in. */
function named(method: string, address: string) {
  const url = new URL(address, webOrigin)
  url.searchParams.sort()
  return `${method} ${url.pathname}${url.search}`
}

type FirstScreenWindow = Window & { startManifest?: Promise<string> }

async function askedAlone(page: Page, address: string, shown: (page: Page) => Locator) {
  // Leave the page before first: one that is cut off while it still loads asks again for what it was waiting for.
  await page.goto('about:blank')
  const asked: Request[] = []
  let seen = false
  const watch = (request: Request) => {
    if (!seen && new URL(request.url()).pathname.startsWith('/api/')) asked.push(request)
  }
  page.on('request', watch)
  await page.goto(`${webOrigin}${address}`)
  await expect(shown(page)).toBeVisible()
  seen = true
  page.off('request', watch)
  expect(asked.filter((request) => {
    const url = new URL(request.url())
    return url.pathname === '/api/v1/start' && !url.searchParams.has('from')
  }), address).toHaveLength(1)
  const promise = await page.evaluate(() => (window as FirstScreenWindow).startManifest)
  if (!promise) throw new Error(`Missing start manifest for ${address}`)
  const { reads } = JSON.parse(promise) as { reads: [string, string, unknown?][] }
  const listed = new Set(reads.map(([method, path]) => named(method, path)))
  expect(listed.size, 'the page’s reads').toBeGreaterThan(8)
  return asked
    // Writes, such as remembering where someone is, wait for nothing.
    .filter((request) => request.method() === 'GET' || request.url().includes('/ops/'))
    // Pictures and videos in what's shown, which another test may have posted: the browser fetches those itself, after the page.
    .filter((request) => !['image', 'media'].includes(request.resourceType()))
    .filter((request) => !ASIDE.test(new URL(request.url()).pathname))
    .map((request) => named(request.method(), request.url()))
    .filter((name) => !listed.has(name))
}

test('a page’s first screen comes in one request', async ({ page }) => {
  // Chromium can discard the streamed response body before Playwright's
  // response.text() reads it. Observe a copy in this document without
  // intercepting, buffering or replacing the stream the app receives.
  await page.addInitScript(() => {
    const original = window.fetch.bind(window)
    const here = window as FirstScreenWindow
    window.fetch = async (...args) => {
      const response = await original(...args)
      const url = new URL(response.url)
      if (url.pathname === '/api/v1/start' && !url.searchParams.has('from')) {
        here.startManifest ??= response.clone().text().then((body) => body.split('\n', 1)[0])
      }
      return response
    }
  })
  // The first visit settles the workspace and installs the app's files.
  await page.goto(webOrigin)
  await expect(page.getByRole('heading', { level: 1 })).toBeVisible()
  const space = `/w/-/s/${seededValue('E2E_PROJECT_ID')}`
  const heading = (name: string | RegExp) => (at: Page) => at.getByRole('main').getByRole('heading', { name }).first()
  const pages: [string, (page: Page) => Locator][] = [
    ['/w/-/home', heading(/./)],
    ['/w/-/inbox', heading('Inbox')],
    ['/w/-/messages', heading('Chats')],
    ['/w/-/docs', heading('Docs')],
    ['/w/-/messages/agents', heading('Agents')],
    [space, heading(/./)],
    [`${space}/tasks`, heading('Tasks')],
    [`${space}/tasks?view=board`, heading('Tasks')],
    [`${space}/docs`, heading('Docs')],
    [`${space}/chat/${seededValue('E2E_CHANNEL_ID')}`, heading(/./)],
  ]
  for (const [address, shown] of pages) {
    expect(await askedAlone(page, address, shown), `${address}: add these to screens.rs`).toEqual([])
  }
})

test('the first paint stays visible while the client configuration is pending', async ({ page }) => {
  let resume!: () => void
  const held = new Promise<void>((resolve) => { resume = resolve })
  await page.route('**/client-config', async (route) => {
    await held
    await route.continue()
  })
  try {
    await page.goto('/w/smoke-org/home', { waitUntil: 'domcontentloaded' })
    await expect(page.getByText('Opening your workspace…')).toBeVisible()
  } finally {
    resume()
  }
  await expect(page.getByRole('main').getByRole('heading', { level: 1 })).toBeVisible()
})

// A heading can render before a card or message, and a listed read can be
// requested twice. Refuse standalone data reads and check actual content.
test('non-status boards and both DM addresses draw from the start response alone', async ({ browser, page }) => {
  const { op, projectId } = await freshSpace(page, 'First screen')
  const title = 'Check the overnight delivery'
  await op('task_create', { projectId, title, priority: 'high' })
  const other = await teammate(browser, page, { width: 1280, height: 800 })
  const text = `Morning count for ${projectId}`
  const { conversation } = await op('conversation_start', { people: [other.actorId], text })
  await other.context.close()
  const duplicates: string[] = []
  await page.route(`**/projects/${projectId}/work-items/{board,groups}*`, async (route) => {
    duplicates.push(route.request().url())
    await route.abort()
  })
  const space = `/w/smoke-org/s/${projectId}`
  for (const query of ['view=board', 'view=board&columnsBy=priority', 'view=board&columnsBy=assignee&showDone=true']) {
    await page.goto(`${space}/tasks?${query}`)
    await expect(page.getByRole('region', { name: 'Task board' }).getByText(title)).toBeVisible()
  }
  await page.route(`**/conversations/${conversation.id}/timeline*`, async (route) => {
    duplicates.push(route.request().url())
    await route.abort()
  })
  // The other person's optional presence is discovered from the overview.
  // Messages must appear without waiting for that answer.
  let resume!: () => void
  const held = new Promise<void>((resolve) => { resume = resolve })
  await page.route('**/ops/status_list', async (route) => {
    await held
    await route.continue()
  })
  try {
    for (const route of ['dm', 'messages']) {
      await page.goto(`/w/smoke-org/${route}/${conversation.id}`)
      await expect(page.locator('.aw-timeline').getByText(text)).toBeVisible()
    }
  } finally {
    resume()
  }
  expect(duplicates).toEqual([])
})
