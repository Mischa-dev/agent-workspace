import { readFile } from 'node:fs/promises'

import { expect, test, type Page } from '@playwright/test'

import { spaceHref, workspaceHref } from '../../src/app/href'
import { at } from '../addresses'
import { storageStatePath, webOrigin } from '../environment'
import { APPEARANCE, agentIn, teammate } from '../support/acceptance'
import { freshSpace, look } from '../support/review'

// AWD-340, acceptance scenario 4. Two people and an agent at one long page:
// words are selected and asked about, the agent suggests a change to them
// while the other person moves the section, the change is reviewed,
// accepted and undone, the page is downloaded, one of them goes offline and
// comes back, and the page is opened again: its words, the place the
// comment hangs from and its versions are all as they should be. Then the
// same kind of collision for a large paste into a sheet, and for a board
// with a comment on it, drawn on from two browsers.

test.use({ storageState: storageStatePath, deviceScaleFactor: 1 })

test.beforeEach(async ({ page }) => {
  await page.addInitScript(APPEARANCE)
})

const viewport = { width: 1440, height: 900 }

/** Whether `first` comes before `second` in the page's own text. */
async function comesBefore(page: Page, first: string, second: string) {
  return page.evaluate(
    ([a, b]) => {
      const text = document.querySelector('.aw-live__doc')?.textContent ?? ''
      return text.indexOf(a) >= 0 && text.indexOf(b) >= 0 && text.indexOf(a) < text.indexOf(b)
    },
    [first, second],
  )
}

/** Puts the caret at the end of the block that holds `text`. */
async function caretAfter(page: Page, text: string) {
  const block = page.locator('.aw-live__doc').getByText(text, { exact: false }).first()
  await block.scrollIntoViewIfNeeded()
  await block.click()
  await page.keyboard.press('End')
}

test('4a. a suggested change meets a moved section; it is accepted, undone, downloaded, and the page comes back whole', async ({ page, browser, playwright }) => {
  test.setTimeout(300_000)
  await page.setViewportSize(viewport)
  const errors: string[] = []
  page.on('pageerror', (error) => errors.push(error.message))
  await page.goto('/')
  await expect(page.getByRole('heading', { level: 1 })).toBeVisible()
  const { op, projectId, tag, workspace } = await freshSpace(page, 'Handbook')
  const bare = await playwright.request.newContext({ baseURL: webOrigin, storageState: { cookies: [], origins: [] } })
  const finch = await agentIn(page, bare, projectId, 'Finch')
  const mate = await teammate(browser, page, viewport)
  await op('space_member_add', { spaceId: projectId, account: mate.actorId, role: 'member' })

  // A long page: forty sections, the one about price in the middle.
  const title = `Handbook ${tag}`
  const old = 'We charge 40 a seat, billed yearly.'
  const sections = Array.from({ length: 40 }, (_, index) =>
    index === 24 ? `## Pricing\n\n${old}` : `## Section ${index + 1}\n\nParagraph ${index + 1} covers part ${index + 1} of the handbook.`,
  )
  const made = await op('page_create', { projectId, title, body: `${sections.join('\n\n')}\n` })
  const address = at(spaceHref(projectId, `/pages/${made.id}`, workspace))
  await page.goto(address)
  await expect(page.getByRole('heading', { level: 1, name: title })).toBeVisible()
  const doc = page.locator('.aw-live__doc')

  // The words are selected and asked about.
  const words = doc.getByText(old)
  await words.scrollIntoViewIfNeeded()
  await words.click({ clickCount: 3 })
  await page.locator('.aw-live__group').getByRole('button', { name: /^Comment/ }).click()
  await page.getByLabel('Your comment on these words').fill('Finch, is this still the price?')
  await page.locator('.aw-discussion__new').getByRole('button', { name: 'Comment' }).click()
  await expect(page.locator('.aw-discussion__thread').getByText('Finch, is this still the price?')).toBeVisible()
  const [thread] = (await op('page_comment_list', { pageId: made.id })).threads
  expect(thread.anchorFound).toBe(true)

  // The agent answers with a suggestion on those words, while the teammate moves the whole section up.
  await mate.page.goto(address)
  const theirs = mate.page.locator('.aw-live__doc')
  await expect(theirs.getByText(old)).toBeVisible()
  const read = await finch.done('page_blocks_get', { pageId: made.id })
  const block = read.blocks.find((line) => (line.preview ?? line.markdown ?? '').includes('We charge 40'))
  if (!block) throw new Error('The agent did not find the block about the price')
  const suggesting = finch.done('page_update_blocks', {
    pageId: made.id,
    suggest: true,
    threadId: thread.id,
    note: 'It went up in January',
    edits: [{ op: 'replace', blockId: block.id, hash: block.hash, markdown: 'We charge 45 a seat, billed yearly.' }],
  })
  for (const part of ['Pricing', old]) {
    const piece = part === 'Pricing' ? theirs.getByRole('heading', { name: 'Pricing' }) : theirs.getByText(old)
    await piece.scrollIntoViewIfNeeded()
    await piece.click()
    await mate.page.keyboard.press('Alt+Shift+ArrowUp')
    await mate.page.keyboard.press('Alt+Shift+ArrowUp')
  }
  await suggesting
  await expect(mate.page.getByText('Saved', { exact: true })).toBeVisible()
  // The first browser follows the move live.
  await expect.poll(() => comesBefore(page, 'Pricing', 'Section 24')).toBe(true)
  await expect.poll(() => comesBefore(page, old, 'Section 24')).toBe(true)

  // Review: the suggestion shows what it would change. Accepted, it lands on the words where they are now.
  const suggestion = page.locator('.aw-discussion__suggestion').filter({ hasText: 'It went up in January' })
  await expect(suggestion.getByText('We charge 45 a seat, billed yearly.')).toBeVisible()
  await suggestion.scrollIntoViewIfNeeded()
  await look(page, 'acceptance-4-suggestion')
  await suggestion.getByRole('button', { name: 'Accept' }).click()
  await expect(doc.getByText('We charge 45 a seat, billed yearly.')).toBeVisible()
  await expect(doc.getByText(old)).toHaveCount(0)
  expect(await comesBefore(page, 'We charge 45 a seat', 'Section 24')).toBe(true)
  await expect(theirs.getByText('We charge 45 a seat, billed yearly.')).toBeVisible()

  // Undone: the old words are back, in the place the section was moved to.
  await page.locator('.aw-recent-edits').getByRole('button', { name: 'Undo' }).click()
  await expect(doc.getByText(old)).toBeVisible()
  await expect(doc.getByText('We charge 45 a seat')).toHaveCount(0)
  expect(await comesBefore(page, old, 'Section 24')).toBe(true)
  await expect(theirs.getByText(old)).toBeVisible()

  // Downloaded, the file says the same.
  await page.getByRole('button', { name: 'More page actions' }).click()
  const downloading = page.waitForEvent('download')
  await page.getByRole('menuitem', { name: 'Markdown (.md)' }).click()
  const file = await (await downloading).path()
  const text = await readFile(file, 'utf8')
  expect(text).toContain(`## Pricing\n\n${old}`)
  expect(text.indexOf('## Pricing')).toBeLessThan(text.indexOf('## Section 24'))
  expect(text).toContain('## Section 40')
  expect(text).not.toContain('45 a seat')

  // The teammate loses their connection, keeps typing, and comes back; the first person types meanwhile.
  await mate.context.setOffline(true)
  await caretAfter(mate.page, 'Paragraph 3 covers part 3')
  await mate.page.keyboard.type(' Typed on the train.')
  await expect(mate.page.getByText('Offline. Saves on reconnect.')).toBeVisible({ timeout: 30_000 })
  await caretAfter(page, 'Paragraph 5 covers part 5')
  await page.keyboard.type(' Typed at the desk.')
  await expect(page.getByText('Saved', { exact: true })).toBeVisible()
  await look(mate.page, 'acceptance-4-offline')
  await mate.context.setOffline(false)
  await expect(mate.page.getByText('Saved', { exact: true })).toBeVisible({ timeout: 60_000 })
  await expect(theirs.getByText('Typed at the desk.')).toBeVisible({ timeout: 30_000 })
  await expect(doc.getByText('Typed on the train.')).toBeVisible({ timeout: 30_000 })

  // Opened again: the words, the comment's place and the versions.
  await page.reload()
  await expect(page.getByRole('heading', { level: 1, name: title })).toBeVisible()
  for (const kept of [old, 'Typed on the train.', 'Typed at the desk.', 'Paragraph 40 covers part 40']) await expect(doc.getByText(kept, { exact: false })).toBeVisible()
  expect(await comesBefore(page, old, 'Section 24')).toBe(true)
  const [after] = (await op('page_comment_list', { pageId: made.id })).threads
  expect(after).toMatchObject({ id: thread.id, anchorFound: true, blockId: block.id })
  await expect(page.getByText('No longer in the page')).toHaveCount(0)
  // The address of the part still finds it, wherever it has moved.
  await page.goto(`${address}?block=${block.id}`)
  await expect(page.locator('.aw-live__target')).toContainText(old)
  // History holds each step: the move, the accepted change, its undoing, and what was typed.
  const versions = page.getByRole('list', { name: 'Versions' })
  await versions.scrollIntoViewIfNeeded()
  expect(await versions.getByRole('listitem').count()).toBeGreaterThanOrEqual(4)
  await look(page, 'acceptance-4-reopened')
  const decided = await op('page_suggestion_list', { pageId: made.id, includeDecided: true })
  expect(decided.suggestions.map((line) => line.status)).toEqual(['accepted'])

  await mate.context.close()
  expect(errors).toEqual([])
})

/** A cell of the grid by row and column, found by the row's own number. */
const cell = (page: Page, row: number, column: number) =>
  page
    .locator('.aw-grid__table tr')
    .filter({ has: page.locator(`th.aw-grid__rowhead:text-is("${row}")`) })
    .locator('td')
    .nth(column - 1)

test('4b. a large paste into a sheet that someone else just changed is refused whole, then made again and undone as one change', async ({ page, browser }) => {
  test.setTimeout(300_000)
  await page.setViewportSize(viewport)
  const errors: string[] = []
  page.on('pageerror', (error) => errors.push(error.message))
  await page.goto('/')
  await expect(page.getByRole('heading', { level: 1 })).toBeVisible()
  const { op, projectId, tag, workspace } = await freshSpace(page, 'Stock')
  const mate = await teammate(browser, page, viewport)
  await op('space_member_add', { spaceId: projectId, account: mate.actorId, role: 'member' })
  const name = `Stock ${tag}`
  const sheet = await op('sheet_create', {
    projectId,
    name,
    cells: [
      { cell: 'A1', input: 'Item' }, { cell: 'B1', input: 'Shelf' }, { cell: 'C1', input: 'Count' }, { cell: 'D1', input: 'Min' }, { cell: 'E1', input: 'Max' }, { cell: 'F1', input: 'Note' },
      { cell: 'A2', input: 'Bolt' }, { cell: 'B2', input: 'A1' }, { cell: 'C2', input: '40' },
      { cell: 'A3', input: 'Nut' }, { cell: 'B3', input: 'A2' }, { cell: 'C3', input: '55' },
    ],
  })
  const address = at(spaceHref(projectId, `/sheets/${sheet.id}`, workspace))
  await page.goto(address)
  await expect(page.getByRole('heading', { level: 1, name })).toBeVisible()
  await expect(cell(page, 3, 3)).toHaveText('55')
  const before = await op('sheet_get', { projectId, sheet: sheet.id })

  // The teammate changes one cell. This screen doesn't learn of it: its reads of the sheet don't arrive.
  const sheetReads = new RegExp(`/api/v1/projects/${projectId}/sheets/${sheet.id}(\\?|$)`)
  await page.route(sheetReads, (route) => (route.request().method() === 'GET' ? route.abort() : route.continue()))
  const theirs = await mate.call('sheet_update', { projectId, sheet: sheet.id, cells: [{ cell: 'C3', input: '7' }] })
  expect(theirs.outcome).toBe('ok')

  // 300 rows of six columns are pasted over the block that holds that cell.
  const rows = Array.from({ length: 300 }, (_, index) => [`Part ${index + 1}`, `S${(index % 12) + 1}`, String(index * 3), '5', '500', index === 299 ? `Last of ${tag}` : ''])
  await page.context().grantPermissions(['clipboard-read', 'clipboard-write'])
  await page.evaluate((text) => navigator.clipboard.writeText(text), rows.map((line) => line.join('\t')).join('\n'))
  await cell(page, 2, 1).click()
  await page.keyboard.press('ControlOrMeta+v')
  // Refused whole: one clash in 1,800 cells and none of them is written.
  await expect(page.getByText('Someone changed that first')).toBeVisible()
  await look(page, 'acceptance-4-paste-refused')
  await page.unroute(sheetReads)
  const refused = await op('sheet_get', { projectId, sheet: sheet.id, range: 'A2:F301' })
  expect(refused.sheet.revision).toBe(before.sheet.revision + 1)
  const held = Object.fromEntries((refused.cells ?? []).map((line) => [line.cell, line.display ?? String(line.value)]))
  expect(held).toMatchObject({ A2: 'Bolt', C3: '7' })
  expect(held.F301).toBeUndefined()
  expect(Object.keys(held)).toHaveLength(6)

  // The screen shows their change; the paste is made again on top of it, as one change.
  await page.reload()
  await expect(cell(page, 3, 3)).toHaveText('7')
  await mate.page.goto(address)
  await expect(cell(mate.page, 3, 3)).toHaveText('7')
  await cell(page, 2, 1).click()
  await page.keyboard.press('ControlOrMeta+v')
  // The grid follows the paste to its last cell.
  await expect(cell(page, 301, 6)).toHaveText(`Last of ${tag}`)
  await expect(cell(page, 301, 1)).toHaveText('Part 300')
  await expect.poll(async () => (await op('sheet_get', { projectId, sheet: sheet.id, range: 'F301:F301' })).cells?.[0]?.value).toBe(`Last of ${tag}`)
  const pasted = await op('sheet_get', { projectId, sheet: sheet.id })
  expect(pasted.sheet.revision).toBe(before.sheet.revision + 2)
  // The other browser has it without reloading.
  await expect(cell(mate.page, 2, 1)).toHaveText('Part 1')
  await expect(cell(mate.page, 3, 3)).toHaveText('3')

  // Undone as one change, from the list of recent edits: every pasted cell goes back, and their change is there again.
  await page.getByRole('button', { name: 'Recent edits' }).click()
  const bar = page.locator('.aw-recent-edits')
  // 1,800 cells were sent; the 299 empty notes changed nothing.
  await expect(bar).toContainText('changed 1501 cells')
  await look(page, 'acceptance-4-paste-landed')
  await bar.getByRole('button', { name: 'Undo' }).click()
  await expect(cell(page, 301, 1)).toHaveText('')
  await expect(cell(mate.page, 2, 1)).toHaveText('Bolt')
  await expect(cell(mate.page, 3, 3)).toHaveText('7')
  const undone = await op('sheet_get', { projectId, sheet: sheet.id, range: 'A2:F301' })
  expect((undone.cells ?? []).filter((line) => line.value !== null && line.value !== '')).toHaveLength(6)

  await mate.context.close()
  expect(errors).toEqual([])
})

const canvas = (page: Page) => page.locator('canvas.excalidraw__canvas.interactive')

/** Draws a rectangle on the board, `dx` and `dy` from the middle of the canvas. */
async function drawBox(page: Page, dx: number, dy: number) {
  const box = await canvas(page).boundingBox()
  if (!box) throw new Error('The canvas has no size')
  const x = box.x + box.width / 2 + dx
  const y = box.y + box.height / 2 + dy
  await canvas(page).click({ position: { x: box.width / 2, y: box.height - 150 } })
  await page.keyboard.press('r')
  await page.mouse.move(x, y)
  await page.mouse.down()
  await page.mouse.move(x + 140, y + 80, { steps: 8 })
  await page.mouse.up()
}

test('4c. a board with a comment on it is drawn on from two browsers, one of them offline for a while, and holds all of it', async ({ page, browser }) => {
  test.setTimeout(300_000)
  await page.setViewportSize(viewport)
  const errors: string[] = []
  page.on('pageerror', (error) => errors.push(error.message))
  await page.goto('/')
  await expect(page.getByRole('heading', { level: 1 })).toBeVisible()
  const { op, projectId, tag, workspace } = await freshSpace(page, 'Retro')
  const mate = await teammate(browser, page, viewport)
  await op('space_member_add', { spaceId: projectId, account: mate.actorId, role: 'member' })
  const board = await op('whiteboard_create', {
    projectId,
    title: `Retro ${tag}`,
    operations: [{ op: 'add', type: 'rectangle', id: 'went-well', x: -520, y: -300, width: 240, height: 110, text: 'Went well' }],
  })
  const boardId = board.whiteboard.id
  await op('comment_create', { thing: { kind: 'whiteboard', id: boardId }, text: `Say more about this (${tag}).`, anchor: { kind: 'elements', elementIds: ['went-well'], at: { x: -280, y: -300 } } })
  const address = at(workspaceHref(workspace, `/whiteboards/${boardId}`))
  const scene = async () => {
    const answer = await page.request.get(`/api/v1/whiteboards/${boardId}/scene`)
    return ((await answer.json()) as { elements: Array<{ id: string; type: string; isDeleted: boolean }> }).elements.filter((element) => !element.isDeleted)
  }
  const boxes = async () => (await scene()).filter((element) => element.type === 'rectangle').length

  await page.goto(address)
  await mate.page.goto(address)
  for (const client of [page, mate.page]) {
    await expect(canvas(client)).toBeVisible()
    await expect(client.getByRole('button', { name: 'One comment on an element' })).toBeVisible()
  }

  // Both draw at once, in different places: the board holds both, and each sees the other's.
  await Promise.all([drawBox(page, -60, 40), drawBox(mate.page, 220, 40)])
  await expect(page.getByText('All changes saved')).toBeVisible()
  await expect(mate.page.getByText('All changes saved')).toBeVisible()
  await expect.poll(boxes).toBe(3)

  // The teammate loses their connection and keeps drawing; the first person draws meanwhile.
  await mate.context.setOffline(true)
  await drawBox(mate.page, 220, 180)
  await expect(mate.page.getByText('Offline: changes will save when you reconnect')).toBeVisible({ timeout: 30_000 })
  await look(mate.page, 'acceptance-4-board-offline')
  await drawBox(page, -60, 180)
  await expect(page.getByText('All changes saved')).toBeVisible()
  await expect.poll(boxes).toBe(4)
  await mate.context.setOffline(false)
  await expect(mate.page.getByText('All changes saved')).toBeVisible({ timeout: 60_000 })
  await expect.poll(boxes, { timeout: 30_000 }).toBe(5)

  // Opened again in both: five boxes, and the comment still hangs from the one it was made on.
  for (const client of [page, mate.page]) {
    await client.reload()
    await expect(canvas(client)).toBeVisible()
    await expect(client.getByRole('button', { name: 'One comment on an element' })).toBeVisible()
  }
  expect(await boxes()).toBe(5)
  expect((await scene()).some((element) => element.id === 'went-well')).toBe(true)
  await look(page, 'acceptance-4-board-reopened')
  const read = await op('whiteboard_get', { whiteboardId: boardId })
  expect(read.revisions.length).toBeGreaterThanOrEqual(1)

  await mate.context.close()
  expect(errors).toEqual([])
})
