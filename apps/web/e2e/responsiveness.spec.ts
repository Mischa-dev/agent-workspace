import { expect, test, type Browser, type Page, type Request } from '@playwright/test'

import { spaceHref, workspaceHref } from '../src/app/href'
import { seededValue, storageStatePath } from './environment'
import { sql, teammate } from './support/acceptance'
import { reviewWriter } from './support/review'

// Run on its own with the built app. The ordinary start.spec.ts checks the
// network contract on every build without this fixture or a timing budget.
test.skip(!process.env.E2E_RESPONSIVENESS, 'Large isolated fixture. See e2e/README.md.')
test.use({ storageState: storageStatePath, trace: 'off' })

const sizes = [
  { width: 1440, height: 900 },
  { width: 1024, height: 768 },
  { width: 390, height: 844 },
]
const milestone = 'The last crate is on the afternoon ferry'

async function seed(browser: Browser, page: Page) {
  const projectId = seededValue('E2E_PROJECT_ID')
  const channel = seededValue('E2E_CHANNEL_ID')
  const { op } = await reviewWriter(page)
  // Match the server's 10k test in w3_tasks_http.rs. Only the throwaway
  // database is used. The normal create supplies the collection and owner.
  const first = sql("SELECT id FROM task_rows WHERE project_id = :'project' ORDER BY number DESC LIMIT 1", { project: projectId })
  const { label } = await op('label_create', { projectId, name: 'Arrivals' })
  const count = sql(`
    BEGIN;
    INSERT INTO collection_records (id, project_id, collection_id, number, title, created_by_actor_id,
                                    updated_by_actor_id, created_at, updated_at)
    SELECT gen_random_uuid(), r.project_id, r.collection_id, r.number + n,
           'Reconcile the dispatch sheet for container ' || n || ' with warehouse inventory',
           r.created_by_actor_id, r.created_by_actor_id, now() - n * interval '1 minute', now() - n * interval '1 minute'
    FROM collection_records r, generate_series(1, 9999) n WHERE r.id = :'first';
    INSERT INTO work_items (id, project_id, number, description, type_id, status_id, priority, assignee_actor_id,
                            created_by_actor_id, board_rank, due_date, created_at, updated_at)
    SELECT r.id, r.project_id, r.number, 'Match the packing list with the signed receipt.', t.type_id,
           (SELECT id FROM work_item_statuses s WHERE s.project_id = t.project_id ORDER BY s.position OFFSET r.number % 7 LIMIT 1),
           (ARRAY['no_priority', 'low', 'medium', 'high', 'urgent'])[1 + r.number % 5],
           CASE WHEN r.number % 3 = 0 THEN t.created_by_actor_id END,
           t.created_by_actor_id, 1000 + r.number, current_date + (r.number % 90)::integer, r.created_at, r.updated_at
    FROM work_items t JOIN collection_records seed ON seed.id = t.id
    JOIN collection_records r ON r.collection_id = seed.collection_id AND r.number > t.number
    WHERE t.id = :'first';
    INSERT INTO work_item_labels (project_id, work_item_id, label_id, added_by_actor_id)
    SELECT project_id, id, :'label', created_by_actor_id FROM task_rows WHERE project_id = :'project' AND number % 2 = 0;
    COMMIT;
    ANALYZE work_items, collection_records, work_item_labels;
    SELECT count(*) FROM task_rows WHERE project_id = :'project';`,
    { first, label: label.id, project: projectId })
  expect(Number(count)).toBe(10_000)
  // A label board still has a drop target for each unused label.
  for (let n = 1; n <= 20; n++) await op('label_create', { projectId, name: `Dock ${n}` })
  for (let n = 1; n <= 30; n++) {
    await op('page_create', { projectId, title: `Shipment manifest ${n}`, body: 'Check the packing list at the dock.' })
  }
  const other = await teammate(browser, page, sizes[0])
  const { conversation } = await op('conversation_start', { people: [other.actorId], text: 'When is the loading bay closing?' })
  await other.context.close()
  for (const conversationId of [channel, conversation.id]) {
    for (let n = 1; n <= 20; n++) {
      await op('message_send', { conversationId, text: `Container ${n} cleared the inbound inspection and is ready for pickup.` })
    }
    await op('message_send', { conversationId, text: milestone })
  }
  return { projectId, channel, dm: conversation.id }
}

// Optional on the throwaway cluster. Include background activity in these
// deltas and never reset shared counters.
function statementCount() {
  if (!process.env.E2E_STATEMENTS) return null
  const [statements, pages, evictions, reset] = sql(`
    SELECT coalesce(sum(calls), 0),
           coalesce(sum(calls) FILTER (WHERE query LIKE 'SELECT record.id,% AS group_key,% AS keys FROM %'
                                       OR query LIKE 'SELECT id, group_key, group_label, keys% FROM (SELECT %position_in_group%'), 0),
           (SELECT dealloc FROM pg_stat_statements_info),
           (SELECT extract(epoch FROM stats_reset) FROM pg_stat_statements_info)
    FROM pg_stat_statements
    WHERE dbid = (SELECT oid FROM pg_database WHERE datname = current_database())`).split('|').map(Number)
  return { statements, pages, evictions, reset }
}

function statementDelta(before: ReturnType<typeof statementCount>) {
  const after = statementCount()
  if (!before || !after) return { statements: null, pages: null }
  // A busy cluster may have discarded counters between samples. A
  // negative or partial count would make the comparison misleading.
  if (before.evictions !== after.evictions || before.reset !== after.reset) {
    expect.soft(false, 'SQL counters reset or evicted. Use an isolated cluster with a higher pg_stat_statements.max.').toBe(true)
    return { statements: null, pages: null }
  }
  return { statements: after.statements - before.statements, pages: after.pages - before.pages }
}

type Surface = { name: string; path: string; selector: string; text?: string }

async function visit(page: Page, surface: Surface) {
  await page.goto('about:blank')
  const waterfall: { at: number; method: string; path: string }[] = []
  let first = 0
  const watch = (request: Request) => {
    const url = new URL(request.url())
    if (!url.pathname.startsWith('/api/')) return
    const now = performance.now()
    first ||= now
    waterfall.push({ at: Math.round(now - first), method: request.method(), path: url.pathname + url.search })
  }
  page.on('request', watch)
  const before = statementCount()
  await page.goto(surface.path, { waitUntil: 'commit' })
  console.log('Opening', surface.name, page.viewportSize()?.width)
  const shown = await page.waitForFunction(({ selector, text }) => {
    const visible = Array.from(document.querySelectorAll<HTMLElement>(selector)).some((element) => {
      const box = element.getBoundingClientRect()
      return box.bottom > 0 && box.top < innerHeight && box.right > 0 && box.left < innerWidth &&
        box.width > 0 && box.height > 0 && (!text || element.innerText.includes(text))
    })
    if (!visible) return false
    return {
      ms: Math.round(performance.now()),
      nodes: document.querySelectorAll('#main-workspace *').length,
      cards: document.querySelectorAll('[data-drag-id]').length,
      rows: document.querySelectorAll('[data-row-key]').length,
    }
  }, surface, { timeout: 10_000 })
  page.off('request', watch)
  const frame = await shown.jsonValue()
  if (!frame) throw new Error('No visible frame')
  const counts = statementDelta(before)
  const data = await page.evaluate(() => ({
    start: performance.getEntriesByType('resource').filter((e) => new URL(e.name).pathname === '/api/v1/start')
      .map((e) => ({ bytes: (e as PerformanceResourceTiming).decodedBodySize, end: Math.round(e.startTime + e.duration) })),
    scripts: performance.getEntriesByType('resource').filter((e) => /\.js$/.test(new URL(e.name).pathname)).length,
    taskBundles: performance.getEntriesByType('resource').filter((e) => /\/WorkItems?(Board|Page)-.*\.js$/.test(e.name))
      .map((e) => ({ name: e.name.split('/').at(-1), start: Math.round(e.startTime), end: Math.round(e.startTime + e.duration) })),
    fcp: Math.round(performance.getEntriesByName('first-contentful-paint')[0]?.startTime ?? 0),
    longTasks: performance.getEntriesByName('long-task').length,
  }))
  const extras = waterfall.filter(({ path, method }) =>
    !/^\/api\/(v1\/(start\?|auth\/csrf|telemetry)|v2\/live\/)/.test(path) && (method === 'GET' || path.includes('/ops/')),
  )
  const starts = waterfall.filter(({ path }) => path.startsWith('/api/v1/start?') && !path.includes('&from=')).length
  const sample = {
    name: surface.name, width: page.viewportSize()?.width, ...frame, ...data, starts,
    ...counts,
    extras, waterfall,
  }
  console.log(JSON.stringify({ ...sample, waterfall: undefined }))
  const view = `${surface.name} at ${sample.width}px`
  expect.soft(starts, view).toBe(1)
  if (['board', 'priority', 'labels'].includes(surface.name)) {
    expect.soft(frame.ms, view).toBeLessThan(1000)
    // All fifty loaded cards per occupied column must be reachable without
    // any more input, before selection and drag. Two completed status columns are folded.
    await expect(page.locator('.aw-tcard[data-drag-id]')).toHaveCount(surface.name === 'labels' ? 100 : 250)
    if (sample.pages !== null) expect.soft(sample.pages, view).toBe(1)
  }
  if (['list', 'grouped'].includes(surface.name)) {
    expect.soft(frame.rows, view).toBeGreaterThan(0)
    expect.soft(frame.rows, view).toBeLessThan(100)
  }
  if (['board', 'priority', 'labels', 'list', 'grouped'].includes(surface.name)) {
    expect.soft(extras.filter(({ path }) => /\/work-items|\/task_waiting_list/.test(path)), view).toEqual([])
  }
  if (['dm', 'messages', 'channel'].includes(surface.name)) {
    expect.soft(extras.filter(({ path }) => /\/(timeline|threads|pins|notification-level|scheduled-messages|message_draft_list|dm_standing_get)\b/.test(path)), view).toEqual([])
  }
  return sample
}

// A list-to-board switch already knows the project and workflow. Measure
// it independently from a cold link, using the narrow toolbar when present.
async function switchToBoard(page: Page, list: string) {
  await page.goto(list, { waitUntil: 'commit' })
  await expect(page.locator('[data-row-key]').first()).toBeVisible()
  const options = page.getByRole('button', { name: 'View options' })
  if (await options.isVisible()) await options.click()
  const board = page.getByRole('radiogroup', { name: 'View', exact: true }).getByRole('radio', { name: 'Board' })
  await board.evaluate((button) => button.addEventListener('click', () => performance.mark('switch'), { once: true }))
  const reads: string[] = []
  const watch = (request: Request) => {
    const url = new URL(request.url())
    if (request.method() === 'GET' && /\/work-items(?:\/|$)/.test(url.pathname)) reads.push(url.pathname + url.search)
  }
  page.on('request', watch)
  const before = statementCount()
  await board.click()
  const shown = await page.waitForFunction(() => {
    const card = document.querySelector('.aw-tcard[data-drag-id]')?.getBoundingClientRect()
    if (!card || !card.width || !card.height || card.top >= innerHeight || card.left >= innerWidth) return false
    return Math.round(performance.measure('board-switch', 'switch').duration)
  })
  page.off('request', watch)
  const ms = Number(await shown.jsonValue())
  const { pages } = statementDelta(before)
  const width = page.viewportSize()!.width
  console.log('Board switch', width, ms, 'ms', reads.length, 'reads', pages, 'page queries')
  expect.soft(reads, 'switch from List to Board').toEqual([expect.stringContaining('/work-items/board?')])
  if (pages !== null) expect.soft(pages, 'board switch page queries').toBe(1)
  expect.soft(ms, 'switch from List to Board').toBeLessThan(1000)
  return { ms, reads, pages }
}

// Navigate via the sidebar or the phone's bottom bar. The browser's clock
// steps past query freshness so a cached row really is being revalidated.
async function returnHome(page: Page) {
  const nav = page.getByRole('navigation', { name: page.viewportSize()!.width < 860 ? 'Main' : 'Sidebar' })
  const task = page.locator('.aw-home__day a[href*="/tasks/"]').first()
  await expect(task).toBeVisible()
  const title = await task.innerText()
  await nav.getByRole('link', { name: /^Docs/ }).first().click()
  await expect(page.locator('.aw-doccard').first()).toBeVisible()
  await page.clock.setFixedTime(new Date(Date.now() + 65_000))
  let release!: () => void
  const gate = new Promise<void>((resolve) => { release = resolve })
  await page.route(/\/api\/v1\/(start\?|my-work$)/, async (route) => {
    await gate
    if (route.request().url().endsWith('/my-work')) {
      await route.fulfill({ status: 503, json: {} })
    } else {
      await route.abort()
    }
  })
  let heldMs: number
  try {
    const back = nav.getByRole('link', { name: /^Home/ }).first()
    await back.evaluate((link) => link.addEventListener('click', () => performance.mark('back'), { once: true }))
    await back.click()
    const ms = await page.waitForFunction((expected) => {
      const row = document.querySelector<HTMLElement>('.aw-home__day a[href*="/tasks/"]')
      if (row?.innerText !== expected) return false
      return Math.round(performance.measure('back-home', 'back').duration)
    }, title, { timeout: 3000 })
    heldMs = Number(await ms.jsonValue())
    console.log('Home with refresh held', page.viewportSize()?.width, heldMs)
  } finally {
    release()
  }
  await expect(page.getByText(/Your tasks (may be out of date|didn’t load)/)).toBeVisible()
  const retained = await task.isVisible() && await task.innerText() === title
  console.log('Home retained tasks after 503', retained)
  expect.soft(retained).toBe(true)
  return { heldMs, retained }
}

test('first visible content and request waterfall across the workspace', async ({ browser, page }) => {
  test.setTimeout(600_000)
  const { projectId, channel, dm } = await seed(browser, page)
  const space = (tail: string) => spaceHref(projectId, tail, 'smoke-org')
  const here = (tail: string) => workspaceHref('smoke-org', tail)
  const surfaces: Surface[] = [
    { name: 'board', path: space('/tasks?view=board'), selector: '.aw-tcard[data-drag-id]' },
    { name: 'priority', path: space('/tasks?view=board&columnsBy=priority'), selector: '.aw-tcard[data-drag-id]' },
    { name: 'labels', path: space('/tasks?view=board&columnsBy=label'), selector: '.aw-tcard[data-drag-id]' },
    { name: 'list', path: space('/tasks?view=list&includeDone=false'), selector: '[data-row-key]' },
    { name: 'grouped', path: space('/tasks?groupBy=priority&showDone=true'), selector: '[data-row-key]' },
    { name: 'dm', path: here(`/dm/${dm}`), selector: '.aw-timeline', text: milestone },
    { name: 'messages', path: `${here('/messages')}/${dm}`, selector: '.aw-timeline', text: milestone },
    { name: 'channel', path: space(`/chat/${channel}`), selector: '.aw-timeline', text: milestone },
    { name: 'chats', path: here('/messages'), selector: '[data-part="chat-row"]', text: milestone },
    { name: 'docs', path: here('/docs'), selector: '.aw-doccard', text: 'Shipment manifest' },
    { name: 'inbox', path: here('/inbox'), selector: '.aw-inbox h1' },
    { name: 'home', path: here('/home'), selector: '.aw-home__day a[href*="/tasks/"]' },
  ]
  const samples = []
  const interactions = []
  for (const viewport of sizes) {
    const context = await browser.newContext({ viewport, serviceWorkers: 'block', storageState: storageStatePath, isMobile: viewport.width < 860, hasTouch: viewport.width < 1200 })
    await context.addInitScript(() => {
      performance.setResourceTimingBufferSize(2000)
      new PerformanceObserver((entries) => {
        for (const task of entries.getEntries()) performance.mark('long-task', { startTime: task.startTime })
      }).observe({ type: 'longtask', buffered: true })
    })
    const tab = await context.newPage()
    const selectionMs = []
    let boardSwitch
    for (const surface of surfaces) {
      if (surface.name === 'home') boardSwitch = await switchToBoard(tab, space('/tasks?view=list'))
      const sample = await visit(tab, surface)
      samples.push(sample)
      if (surface.name === 'board') {
        const card = tab.locator('.aw-tcard[data-drag-id]').first()
        await card.focus()
        for (let i = 0; i < 6; i++) {
          await tab.evaluate(() => performance.mark('select'))
          await tab.keyboard.press('x')
          await expect(card).toHaveClass(i % 2 === 0 ? /is-selected/ : /^(?!.*is-selected)/, { timeout: 1000 })
          selectionMs.push(await tab.evaluate(() => Math.round(performance.measure('selected', 'select').duration)))
        }
        console.log('Board selection', selectionMs)
      }
      // A plain list has no Done toggle after the 100th loaded task.
      if (surface.name === 'list') {
        const grid = tab.getByRole('grid', { name: 'Tasks' })
        const first = grid.locator('[data-row-key][aria-rowindex="2"]')
        const last = grid.locator('[data-row-key][aria-rowindex="101"]')
        await expect(last).toHaveCount(0)
        await first.focus()
        for (const [key, target] of [['End', last], ['Home', first]] as const) {
          await tab.keyboard.press(key)
          await expect(target).toBeFocused()
          await expect(target).toBeInViewport({ ratio: 0.98 })
        }
      }
    }
    const home = await returnHome(tab)
    interactions.push({ width: viewport.width, selectionMs, boardSwitch, home })
    await context.close()
  }
  await test.info().attach('first screens', { body: JSON.stringify({ samples, interactions }, null, 2), contentType: 'application/json' })
})
