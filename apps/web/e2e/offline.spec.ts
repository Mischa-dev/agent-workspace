import { expect, test, type Page } from '@playwright/test'

import { spaceHref } from '../src/app/href'
import { screenshotDir, seededValue, storageStatePath } from './environment'
import { freshSpace } from './support/review'

// W1.31, reading offline: a person turns it on for themselves, opens a page
// and a channel, loses the connection and opens the app again, and both
// still read. The connection is "lost" by refusing every API call and saying
// the browser is offline; the dev server still serves the app itself, as the
// service worker does for an installed app.

// The built app's service worker takes the page over a moment after it opens.
// When that happened just as a test cut the connection, the page's requests
// weren't refused and what it did "offline" went straight through (AWD-379).
test.use({ storageState: storageStatePath, serviceWorkers: 'block' })

test.beforeEach(async ({ page }) => {
  await page.addInitScript(() => {
    const w = window as unknown as { __log: string[] }
    w.__log = []
    const say = (text: string) => w.__log.push(`${Math.round(performance.now())} ${text}`)
    const name = (node: EventTarget | null) => (node instanceof HTMLElement ? `${node.tagName}.${node.className}`.slice(0, 40) : String(node))
    for (const kind of ['focusin', 'focusout', 'input', 'change']) document.addEventListener(kind, (event) => say(`${kind} ${name(event.target)}`), true)
    const push = history.replaceState.bind(history)
    history.replaceState = (...rest: Parameters<typeof history.replaceState>) => {
      say(`replace ${String(rest[2])}`)
      return push(...rest)
    }
    const ask = window.fetch.bind(window)
    window.fetch = async (...rest: Parameters<typeof fetch>) => {
      const input = rest[0]
      const url = (typeof input === 'string' ? input : input instanceof URL ? input.href : input.url).replace(/^https?:\/\/[^/]+/, '').slice(0, 90)
      try {
        const answer = await ask(...rest)
        say(`${answer.status} ${url}`)
        return answer
      } catch (error) {
        say(`LOST ${url}`)
        throw error
      }
    }
    say(`controlled=${Boolean(navigator.serviceWorker?.controller)}`)
    navigator.serviceWorker?.addEventListener('controllerchange', () => say('controllerchange'))
    // The worker takes over somewhere around the moment the connection goes.
    if (navigator.serviceWorker) {
      const register = navigator.serviceWorker.register.bind(navigator.serviceWorker)
      const late = 0
      navigator.serviceWorker.register = (...rest) => new Promise((resolve) => setTimeout(resolve, late)).then(() => register(...rest))
    }
    let title: Element | null = null
    new MutationObserver(() => {
      const now = document.querySelector('.aw-task__title')
      if (now !== title) {
        say(now ? (title ? 'title replaced' : 'title appears') : 'title gone')
        title = now
      }
    }).observe(document, { childList: true, subtree: true })
  })
})

test.afterEach(async ({ page }, info) => {
  const when = await page.evaluate(() => (window as unknown as { __log?: string[] }).__log?.filter((line) => /control|connection|ops.task_update/.test(line)).join(' | ')).catch(() => '')
  console.log(`LOOK ${info.status} #${info.repeatEachIndex} ${when}`)
  if (info.status === info.expectedStatus) return
  const seen = await page.evaluate(() => ({
    url: location.pathname,
    focus: document.activeElement?.outerHTML.slice(0, 160),
    toasts: [...document.querySelectorAll('[class*="toast"]')].map((node) => node.textContent).slice(0, 4),
    title: (document.querySelector('.aw-task__title') as HTMLTextAreaElement | null)?.value,
    saving: document.querySelector('.aw-task__saving')?.textContent,
    blocks: [...document.querySelectorAll('.aw-live__doc > *')].slice(0, 20).map((node) => `${node.tagName} ${node.getAttribute('data-block-id')} ${node.textContent?.slice(0, 24)}`),
    main: document.querySelector('main')?.textContent?.slice(0, 300),
    log: (window as unknown as { __log?: string[] }).__log?.slice(-70),
  })).catch((error: unknown) => String(error))
  console.log(`LOOK-DETAIL ${info.title} #${info.repeatEachIndex}\n${JSON.stringify(seen, null, 1)}\nLOOK-END`)
})

test.describe('queued replies on a narrow phone', () => {
  test.use({ viewport: { width: 320, height: 640 }, isMobile: true, hasTouch: true, reducedMotion: 'reduce' })

  test('retrying preserves the reading position and posts one copy', async ({ page }) => {
    const { op, projectId } = await freshSpace(page, 'Import reports')
    const { id } = await op('channel_create', { projectId, name: 'site-reports', autoJoin: true })
    const row = (batch: number) => `Batch ${batch} reconciled. The delivery time and shipping address match the original invoice.`
    for (let batch = 1; batch <= 16; batch++) await op('message_send', { conversationId: id, text: row(batch) })
    await page.goto(spaceHref(projectId, `/channels/${id}`, 'smoke-org'))
    const log = page.getByRole('log', { name: /Messages in/ })
    await expect(log.getByText(row(16), { exact: true })).toBeInViewport()

    const keys = new Set<string>()
    let disconnected = true
    await page.route('**/ops/message_send', (route) => {
      keys.add(route.request().headers()['idempotency-key'])
      return disconnected ? route.abort('internetdisconnected') : route.continue()
    })
    const composer = page.getByRole('combobox', { name: 'Message #site-reports' })
    const reply = 'Confirmed the invoice date for batch four. Hold the address update until Friday.'
    await composer.fill(reply)
    await page.getByRole('button', { name: 'Send message', exact: true }).tap()
    const retry = page.getByRole('button', { name: 'Try now' })
    const waiting = page.getByRole('list', { name: 'Waiting to send' })
    await expect(waiting.getByText(reply, { exact: true })).toBeVisible()
    await expect(retry).toBeEnabled()
    await expect(retry).toBeInViewport({ ratio: 1 })
    await expect(log.getByText(reply, { exact: true })).toHaveCount(0)
    const earlier = log.getByText(row(4), { exact: true })
    await earlier.evaluate((node) => node.scrollIntoView({ block: 'center' }))
    await expect(earlier).toBeInViewport()
    const before = await earlier.evaluate((node) => node.getBoundingClientRect().top)
    await page.screenshot({ path: `${screenshotDir}/review/queued-320.png` })
    disconnected = false
    await retry.tap()
    await expect(waiting).toHaveCount(0)
    await expect(log.getByText(reply, { exact: true })).toHaveCount(1)
    await expect.poll(() => earlier.evaluate((node, top) => Math.abs(node.getBoundingClientRect().top - top), before)).toBeLessThan(3)
    expect(keys.size).toBe(1)
    expect([...keys][0]).toBeTruthy()
    await page.reload()
    await expect(log.getByText(reply, { exact: true })).toHaveCount(1)
    await expect(waiting).toHaveCount(0)
  })
})

async function writer(page: Page) {
  const csrf = (await page.context().cookies()).find((cookie) => cookie.name.endsWith('agent_workspace_csrf'))?.value ?? ''
  return (key: string) => ({ 'x-csrf-token': csrf, 'idempotency-key': key, origin: new URL(page.url()).origin })
}

/** Whether this device's offline copy holds `text` yet (it's written shortly after answers arrive). */
const kept = (page: Page, text: string) =>
  page.evaluate(
    (text) =>
      new Promise<boolean>((resolve) => {
        const opening = indexedDB.open('agent-workspace-offline', 1)
        opening.onerror = () => resolve(false)
        opening.onsuccess = () => {
          const db = opening.result
          if (!db.objectStoreNames.contains('copies')) return resolve(false)
          const all = db.transaction('copies').objectStore('copies').getAll()
          all.onsuccess = () => resolve(JSON.stringify(all.result).includes(text))
          all.onerror = () => resolve(false)
        }
      }),
    text,
  )

test('a page and a channel opened earlier still read with no connection', async ({ page }) => {
  const projectId = seededValue('E2E_PROJECT_ID')
  const channelId = seededValue('E2E_CHANNEL_ID')
  const stamp = Date.now() % 100000
  const pageText = `Kept for the train ${stamp}`
  const messageText = `Read this on the plane ${stamp}`

  await page.goto('/settings/account/security')
  const toggle = page.getByRole('switch', { name: 'Read offline' })
  if (!(await toggle.isChecked())) await toggle.click()
  await expect(toggle).toBeChecked()

  const headers = await writer(page)
  const created = await page.request.post('/api/v2/ops/page_create', {
    headers: headers(`offline-page-${stamp}`),
    data: { projectId, title: `Offline ${stamp}`, body: pageText },
  })
  expect(created.ok(), await created.text()).toBe(true)
  const { id: pageId } = ((await created.json()) as { value: { id: string } }).value
  const sent = await page.request.post('/api/v2/ops/message_send', {
    headers: headers(`offline-message-${stamp}`),
    data: { conversationId: channelId, text: messageText },
  })
  expect(sent.ok(), await sent.text()).toBe(true)

  const pageHref = `/projects/${projectId}/pages/${pageId}`
  await page.goto(pageHref)
  await expect(page.getByText(pageText).first()).toBeVisible()
  await expect.poll(() => kept(page, pageText), { timeout: 15_000 }).toBe(true)
  await page.goto(`/projects/${projectId}/channels/${channelId}`)
  await expect(page.getByText(messageText).first()).toBeVisible()
  await expect.poll(() => kept(page, messageText), { timeout: 15_000 }).toBe(true)
  // Opening the app again kept what was kept before, not just this page.
  await expect.poll(() => kept(page, pageText), { timeout: 15_000 }).toBe(true)

  // The connection goes.
  await page.context().route((url) => url.pathname.startsWith('/api/'), (route) => route.abort('internetdisconnected'))
  await page.context().addInitScript(() => {
    Object.defineProperty(Navigator.prototype, 'onLine', { configurable: true, get: () => false })
  })

  await page.goto(pageHref)
  await expect(page.getByText(pageText).first()).toBeVisible()
  await expect(page.getByText('You’re offline,')).toBeVisible()
  await page.goto(`/projects/${projectId}/channels/${channelId}`)
  await expect(page.getByText(messageText).first()).toBeVisible()
})

test('turning it off forgets what this device kept', async ({ page }) => {
  await page.goto('/settings/account/security')
  const toggle = page.getByRole('switch', { name: 'Read offline' })
  if (!(await toggle.isChecked())) await toggle.click()
  await expect(toggle).toBeChecked()
  await expect.poll(() => page.evaluate(() => localStorage.getItem('agent-workspace:offline-reading'))).not.toBeNull()
  await toggle.click()
  await expect(toggle).not.toBeChecked()
  await expect.poll(() => page.evaluate(() => localStorage.getItem('agent-workspace:offline-reading'))).toBeNull()
})

// W1.30, writing offline: a task edit made with no connection is kept on this
// device, shows at once, and goes through once the connection is back.
for (let again = 0; again < 50; again += 1) test(`a task edit made with no connection goes through when it comes back ${again}`, async ({ page }, testInfo) => {
  const projectId = seededValue('E2E_PROJECT_ID')
  const stamp = `${Date.now() % 100000}-${again}-${testInfo.project.name}`
  await page.goto(`/projects/${projectId}/work-items`)
  const headers = await writer(page)
  const created = await page.request.post('/api/v2/ops/task_create', {
    headers: headers(`offline-task-${stamp}`),
    data: { projectId, title: `Edited on the train ${stamp}` },
  })
  expect(created.ok(), await created.text()).toBe(true)
  const taskId = ((await created.json()) as { value: { workItemId: string } }).value.workItemId
  await page.goto(`/projects/${projectId}/work-items/${taskId}`)
  const title = page.getByRole('textbox', { name: 'Title' })
  await expect(title).toHaveValue(`Edited on the train ${stamp}`)

  // The connection goes.
  const refuse = (url: URL) => url.pathname.startsWith('/api/')
  await page.route(refuse, (route) => route.abort('internetdisconnected'))
  await page.evaluate(() => (window as unknown as { __log: string[] }).__log.push(`${Math.round(performance.now())} -- connection goes, controlled=${Boolean(navigator.serviceWorker?.controller)}`))
  await title.fill(`Kept on the device ${stamp}`)
  await title.blur()
  await expect(page.getByText('Saved offline, sends when you’re back')).toBeVisible()
  await expect(title).toHaveValue(`Kept on the device ${stamp}`)

  // It comes back.
  await page.unroute(refuse)
  await page.evaluate(() => window.dispatchEvent(new Event('online')))
  await expect(page.getByText('Saved offline, sends when you’re back')).toBeHidden()
  await expect
    .poll(async () => ((await (await page.request.get(`/api/v1/projects/${projectId}/work-items/${taskId}`)).json()) as { title: string }).title)
    .toBe(`Kept on the device ${stamp}`)
})
