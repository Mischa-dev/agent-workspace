import { expect, test, type Page } from '@playwright/test'

import { spaceHref, workspaceHref } from '../../src/app/href'
import { at } from '../addresses'
import { storageStatePath, webOrigin } from '../environment'
import { APPEARANCE, agentIn, notBuilt, teammate, withoutIds } from '../support/acceptance'
import { freshSpace, look } from '../support/review'

// AWD-340, acceptance scenario 2. Someone makes a budget sheet. An agent puts
// a live chart of it into a page. A board refers to the same sheet. An
// artifact offers a what-if over its numbers that changes nothing in the
// sheet. A reviewed copy is frozen into a page of its own and published by
// link. Then the source changes, a teammate is taken out of the space and
// Sheets is switched off: who may see the numbers sees the new ones, who may
// not sees none, the public copy stays as it was reviewed, and the page and
// the board still work. Sheets comes back with the live chart in place, and
// nothing that was public by link is public again by itself.

test.use({ storageState: storageStatePath, deviceScaleFactor: 1 })

test.beforeEach(async ({ page }) => {
  await page.addInitScript(APPEARANCE)
})

/** Opens the menu in the corner of the embed that shows `text`. */
async function embedMenu(page: Page, text: string, label: string) {
  const embed = page.locator('.aw-live .aw-embed').filter({ hasText: text }).first()
  await embed.scrollIntoViewIfNeeded()
  await embed.hover()
  await embed.getByRole('button', { name: `Actions for ${label}` }).click()
  return embed
}

test('2. a budget sheet feeds a page, a board and a what-if; a frozen copy is published; access and Sheets change under them', async ({ page, browser, playwright }) => {
  test.setTimeout(300_000)
  const viewport = { width: 1440, height: 900 }
  await page.setViewportSize(viewport)
  const errors: string[] = []
  page.on('pageerror', (error) => errors.push(error.message))
  await page.goto('/')
  await expect(page.getByRole('heading', { level: 1 })).toBeVisible()
  const { op, projectId, tag, workspace } = await freshSpace(page, 'Offsite')
  const bare = await playwright.request.newContext({ baseURL: webOrigin, storageState: { cookies: [], origins: [] } })
  const finch = await agentIn(page, bare, projectId, 'Finch')
  const mate = await teammate(browser, page, viewport)
  const joined = await op('space_member_add', { spaceId: projectId, account: mate.actorId, role: 'member' })

  // The budget, and a chart of it.
  const budget = `Budget ${tag}`
  const sheet = await op('sheet_create', {
    projectId,
    name: budget,
    cells: [
      { cell: 'A1', input: 'Item' }, { cell: 'B1', input: 'Cost' },
      { cell: 'A2', input: 'Venue' }, { cell: 'B2', input: '4200' },
      { cell: 'A3', input: 'Catering' }, { cell: 'B3', input: '1850' },
      { cell: 'A4', input: 'Travel' }, { cell: 'B4', input: '960' },
    ],
  })
  const chart = await op('sheet_chart_set', { sheetId: sheet.id, title: 'Costs by item', source: 'A1:B4' })
  const sheetAddress = spaceHref(projectId, `/sheets/${sheet.id}`, workspace)

  // An agent puts the live chart into the plan.
  const plan = `Offsite plan ${tag}`
  const note = await op('page_create', { projectId, title: plan, body: '# What the offsite costs\n\nThree lines, agreed on Monday.\n' })
  await finch.done('page_update_blocks', {
    pageId: note.id,
    edits: [{ op: 'append', markdown: `[${budget} · Costs by item](${sheetAddress}?chart=${chart.chartId} "embed")` }],
    note: 'Adds the cost chart',
  })
  const planAddress = at(spaceHref(projectId, `/pages/${note.id}`))
  await page.goto(planAddress)
  await expect(page.getByRole('heading', { level: 1, name: plan })).toBeVisible()
  const live = page.locator('.aw-live .aw-sheet-chart--embed')
  await expect(live.getByText('Venue').first()).toBeVisible()
  await expect(live.getByText('4,200').first()).toBeVisible()
  await look(page, 'acceptance-2-plan')

  // A board refers to the same sheet, beside the workshop's notes.
  const boardTitle = `Offsite board ${tag}`
  const board = await op('whiteboard_create', {
    projectId,
    title: boardTitle,
    operations: [
      { op: 'add', type: 'frame', id: 'money', name: 'Money', x: 0, y: 0, width: 900, height: 420 },
      { op: 'add', type: 'rectangle', id: 'cap', x: 60, y: 90, width: 260, height: 120, text: 'Cap travel at 1,000', frameId: 'money' },
      { op: 'add', type: 'card', id: 'numbers', x: 400, y: 100, card: { kind: 'sheet', id: sheet.id }, frameId: 'money' },
    ],
  })
  const boardAddress = at(workspaceHref(workspace, `/whiteboards/${board.whiteboard.id}`))
  await page.goto(boardAddress)
  await expect(page.getByRole('link', { name: `Open ${budget}` })).toBeVisible()
  await look(page, 'acceptance-2-board')
  notBuilt('A card on a board names a whole sheet, not one chart of it: the chart itself is shown in a page.')
  // The sheet says where it is shown.
  const uses = await op('thing_get', { id: sheet.id, kind: 'sheet' })
  const from = (uses.links ?? []).filter((link) => link.direction === 'incoming').map((link) => link.other.kind).sort()
  expect(from).toEqual(expect.arrayContaining(['page', 'whiteboard']))

  // A what-if over the same numbers: each person's own, and nothing in the sheet changes.
  const whatIf = `Offsite what-if ${tag}`
  const tool = await finch.done('artifact_create', {
    spaceId: projectId,
    title: whatIf,
    retention: 'kept',
    template: { key: 'what_if', inputs: { heading: whatIf, intro: 'Nudge a line to see the total.', sheetId: sheet.id, range: 'A2:B4' } },
  })
  expect(tool.dependencies.map((dependency) => dependency.state)).toEqual(['ok'])
  const toolAddress = spaceHref(projectId, `/artifacts/${tool.artifact.id}`, 'smoke-org')
  await page.goto(toolAddress)
  const numbers = page.frameLocator(`iframe[title="${whatIf}"]`)
  await expect(numbers.getByText('7,010').first()).toBeVisible()
  await numbers.getByLabel('Adjust Venue').fill('150')
  await expect(numbers.getByText('+2,100 against now')).toBeVisible()
  await look(page, 'acceptance-2-what-if')
  const untouched = await op('sheet_get', { projectId, sheet: sheet.id, range: 'B2:B4' })
  expect(JSON.stringify(untouched)).toContain('4200')
  expect(withoutIds(JSON.stringify(untouched))).not.toContain('6300')
  // The teammate opens the same artifact and sees the sheet's numbers, not the owner's what-if.
  await mate.page.goto(toolAddress)
  const theirs = mate.page.frameLocator(`iframe[title="${whatIf}"]`)
  await expect(theirs.getByText('7,010').first()).toBeVisible()
  await expect(theirs.getByText('same as now')).toBeVisible()

  // One reviewed copy: the numbers as they are now, kept in a page of its own and published by link.
  const figures = `Offsite figures ${tag}`
  const published = await op('page_create', {
    projectId,
    title: figures,
    body: `# Agreed figures\n\nReviewed on Monday.\n\n[${budget}](${sheetAddress}?range=A1:B4 "embed")\n`,
  })
  await page.goto(at(spaceHref(projectId, `/pages/${published.id}`)))
  await expect(page.getByRole('heading', { level: 1, name: figures })).toBeVisible()
  const editor = page.locator('.aw-live__page')
  await expect(editor.getByRole('cell', { name: '4,200' })).toBeVisible()
  await embedMenu(page, budget, budget)
  await page.getByRole('menuitem', { name: 'Keep a copy here…' }).click()
  const ask = page.getByRole('dialog', { name: 'Keep a copy in this page?' })
  await expect(ask).toContainText('everyone who can read this page reads it, including people who can’t open the source')
  await ask.getByRole('button', { name: 'Keep a copy' }).click()
  await expect(ask).toHaveCount(0)
  await expect(editor.getByText('Copied from')).toBeVisible()
  await expect(page.getByText('Saved', { exact: true })).toBeVisible()
  await page.getByRole('button', { name: 'Share', exact: true }).click()
  const share = page.getByRole('dialog', { name: `Share “${figures}”` })
  await share.getByRole('button', { name: 'Make a link' }).click()
  await expect(share.getByText('Anyone with this link can open the page.')).toBeVisible()
  const figuresLink = (await share.locator('.aw-share__url').textContent()) ?? ''
  await look(page, 'acceptance-2-publish')
  await share.getByRole('button', { name: 'Done' }).click()
  // The sheet itself has a link too: live values, for as long as Sheets is on.
  const sheetLink = `/p/${(await op('thing_link_create', { kind: 'sheet', id: sheet.id, public: true })).token ?? ''}`
  expect(sheetLink).toMatch(/\/p\/aw_ln_/)

  // Someone who isn't signed in reads the published copy, and the live sheet by its own link.
  const outside = await browser.newContext({ storageState: { cookies: [], origins: [] }, viewport, deviceScaleFactor: 1 })
  await outside.addInitScript(APPEARANCE)
  const visitor = await outside.newPage()
  await visitor.goto(figuresLink)
  await expect(visitor.getByRole('heading', { level: 1, name: figures })).toBeVisible()
  await expect(visitor.getByRole('cell', { name: '4,200' })).toBeVisible()
  await look(visitor, 'acceptance-2-public-copy')
  await visitor.goto(sheetLink)
  await expect(visitor.getByRole('cell', { name: '4,200' })).toBeVisible()

  // The source changes. Who may see it sees the new numbers, live and in the what-if.
  await op('sheet_update', { projectId, sheet: sheet.id, cells: [{ cell: 'B2', input: '5000' }] })
  await page.goto(planAddress)
  await expect(live.getByText('5,000').first()).toBeVisible()
  await expect(live.getByText('4,200')).toHaveCount(0)
  await mate.page.goto(planAddress)
  await expect(mate.page.locator('.aw-live .aw-sheet-chart--embed').getByText('5,000').first()).toBeVisible()
  await mate.page.goto(toolAddress)
  await expect(theirs.getByText('7,810').first()).toBeVisible()
  // The published copy stays as it was reviewed; the sheet's own link follows the sheet.
  await visitor.goto(figuresLink)
  await expect(visitor.getByRole('cell', { name: '4,200' })).toBeVisible()
  await expect(visitor.getByText('5,000')).toHaveCount(0)
  await visitor.goto(sheetLink)
  await expect(visitor.getByRole('cell', { name: '5,000' })).toBeVisible()

  // The teammate is taken out of the space: none of it is theirs to see any more.
  await op('space_member_remove', { spaceId: projectId, account: mate.actorId, expectedVersion: joined.version })
  const refused = await mate.call('sheet_get', { projectId, sheet: sheet.id })
  expect(refused.outcome).not.toBe('ok')
  for (const call of [
    mate.call('page_get', { pageId: note.id }),
    mate.call('artifact_get', { artifactId: tool.artifact.id }),
    mate.call('artifact_data_get', { artifactId: tool.artifact.id }),
    mate.call('thing_get', { id: sheet.id, kind: 'sheet' }),
  ]) {
    const answer = await call
    expect(answer.outcome, JSON.stringify(answer).slice(0, 300)).not.toBe('ok')
    expect(withoutIds(JSON.stringify(answer))).not.toContain('5000')
  }
  const searched = await mate.call('workspace_search', { query: budget })
  expect(JSON.stringify(searched)).not.toContain(sheet.id)
  await mate.page.goto(planAddress)
  await expect(mate.page.getByRole('heading', { name: 'This project isn’t available' })).toBeVisible()
  await expect(mate.page.getByText('5,000')).toHaveCount(0)
  await expect(mate.page.getByText(plan)).toHaveCount(0)
  await look(mate.page, 'acceptance-2-removed')

  // Sheets is switched off in the space. Its links end, and say so.
  const off = await op('workspace_update', { projectId, inProjectOnly: true, modules: { sheets: false } })
  expect(off.linksEnded).toBe(1)
  // The page still reads, and says its chart can't be shown; the board still opens, its card neutral.
  await page.goto(planAddress)
  await expect(page.getByRole('heading', { level: 1, name: plan })).toBeVisible()
  await expect(page.getByText('Three lines, agreed on Monday.')).toBeVisible()
  await expect(page.getByText('5,000')).toHaveCount(0)
  await expect(page.getByText(/isn’t shown while Sheets is switched off here/)).toBeVisible()
  await look(page, 'acceptance-2-sheets-off-page')
  await page.goto(boardAddress)
  await expect(page.getByRole('link', { name: `Open ${budget}` })).toHaveCount(0)
  await expect(page.getByText('Not shown while Sheets is switched off here.')).toBeVisible()
  await look(page, 'acceptance-2-sheets-off-board')
  // The what-if says why it has no numbers, and the sheet's operations are refused.
  await page.goto(toolAddress)
  await expect(page.getByText('A sheet it reads is in a space where Sheets is off, so its numbers are left out.')).toBeVisible()
  const blocked = await finch.call('sheet_get', { projectId, sheet: sheet.id })
  expect(blocked.outcome).not.toBe('ok')
  // The published copy is the page's own words: still there. The sheet's link opens nothing.
  await visitor.goto(figuresLink)
  await expect(visitor.getByRole('cell', { name: '4,200' })).toBeVisible()
  await visitor.goto(sheetLink)
  await expect(visitor.getByRole('heading', { level: 1, name: 'This link doesn’t work' })).toBeVisible()

  // Sheets comes back: the live chart is where it was, with today's numbers, and nothing is public again by itself.
  const on = await op('workspace_update', { projectId, inProjectOnly: true, modules: { sheets: true } })
  expect(on.linksEnded).toBe(0)
  await page.goto(planAddress)
  await expect(live.getByText('5,000').first()).toBeVisible()
  await page.goto(boardAddress)
  await expect(page.getByRole('link', { name: `Open ${budget}` })).toBeVisible()
  await page.goto(toolAddress)
  await expect(numbers.getByText('5,000').first()).toBeVisible()
  await visitor.goto(sheetLink)
  await expect(visitor.getByRole('heading', { level: 1, name: 'This link doesn’t work' })).toBeVisible()
  await look(visitor, 'acceptance-2-link-stays-ended')
  await visitor.goto(figuresLink)
  await expect(visitor.getByRole('cell', { name: '4,200' })).toBeVisible()

  await outside.close()
  await mate.context.close()
  await bare.dispose()
  expect(errors).toEqual([])
})
