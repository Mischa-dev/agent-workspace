import { expect, test, type Locator, type Page, type Request } from '@playwright/test'

import { seededValue, storageStatePath, webOrigin } from './environment'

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

async function askedAlone(page: Page, address: string, shown: (page: Page) => Locator) {
  // Leave the page before first: one that is cut off while it still loads asks again for what it was waiting for.
  await page.goto('about:blank')
  const asked: Request[] = []
  let seen = false
  // The page before may still be finishing a read as this one is asked for;
  // only what comes after this page's own navigation is this page's.
  let opened = false
  const watch = (request: Request) => {
    if (request.isNavigationRequest() && request.frame() === page.mainFrame()) opened = true
    if (opened && !seen && new URL(request.url()).pathname.startsWith('/api/')) asked.push(request)
  }
  page.on('request', watch)
  const start = page.waitForResponse((response) => new URL(response.url()).pathname === '/api/v1/start')
  await page.goto(`${webOrigin}${address}`)
  await expect(shown(page)).toBeVisible()
  seen = true
  page.off('request', watch)
  const [promise] = (await (await start).text()).split('\n')
  const { reads } = JSON.parse(promise) as { reads: [string, string, unknown?][] }
  const listed = new Set(reads.map(([method, path]) => named(method, path)))
  expect(listed.size, 'the page’s reads').toBeGreaterThan(8)
  return asked
    // Writes, such as remembering where someone is, wait for nothing.
    .filter((request) => request.method() === 'GET' || request.url().includes('/ops/'))
    // Pictures in what's shown, which another test may have posted: the browser fetches those itself, after the page.
    .filter((request) => request.resourceType() !== 'image')
    .filter((request) => !ASIDE.test(new URL(request.url()).pathname))
    .map((request) => named(request.method(), request.url()))
    .filter((name) => !listed.has(name))
}

test('a page’s first screen comes in one request', async ({ page }) => {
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
