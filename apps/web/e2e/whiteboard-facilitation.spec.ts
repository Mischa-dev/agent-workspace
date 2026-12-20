import { expect, test, type Page } from '@playwright/test'

import { workspaceHref } from '../src/app/href'
import { at } from './addresses'
import { storageStatePath } from './environment'
import { freshSpace, look } from './support/review'

// AWD-340: a board for working together. Its frames are listed, linked and
// presented one after another; a page shows one frame; a vote stays private
// until it ends and then shows counts; a timer counts down; a card stands
// for a page and shows its name to someone who can open it. At a desk and
// on a phone, light and dark.

test.use({ storageState: storageStatePath, deviceScaleFactor: 2 })

test.beforeEach(async ({ page }) => {
  await page.addInitScript(() => {
    window.localStorage.setItem(
      'agent-workspace:appearance:v2',
      JSON.stringify({ theme: 'system', overrides: {}, density: 'comfortable', textSize: 'default' }),
    )
  })
})

const canvas = (page: Page) => page.locator('canvas.excalidraw__canvas.interactive')

async function seed(page: Page) {
  const space = await freshSpace(page, 'Workshop')
  const { op, projectId, tag, workspace } = space
  const plan = await op('page_create', { projectId, title: `Launch plan ${tag}`, body: 'What ships, and when.\n' })
  const made = await op('whiteboard_create', {
    projectId,
    title: `Planning ${tag}`,
    operations: [
      { op: 'add', type: 'frame', id: 'ideas', name: 'Ideas', x: 0, y: 0, width: 800, height: 420 },
      { op: 'add', type: 'rectangle', id: 'ship', x: 60, y: 90, width: 240, height: 120, text: 'Ship in March', frameId: 'ideas' },
      { op: 'add', type: 'rectangle', id: 'wait', x: 380, y: 90, width: 240, height: 120, text: 'Wait for the audit', frameId: 'ideas' },
      { op: 'add', type: 'frame', id: 'next', name: 'Next steps', x: 900, y: 0, width: 800, height: 420 },
      { op: 'add', type: 'text', id: 'owners', x: 960, y: 70, text: 'Owners and dates', frameId: 'next' },
      { op: 'add', type: 'card', id: 'plan', x: 960, y: 160, card: { kind: 'page', id: plan.id }, frameId: 'next' },
    ],
  })
  return { ...space, boardId: made.whiteboard.id, boardTitle: `Planning ${tag}`, plan, workspace }
}

test('a board’s frames, presentation, voting, timer and cards at 1440px', async ({ page }) => {
  test.setTimeout(240_000)
  await page.setViewportSize({ width: 1440, height: 900 })
  const errors: string[] = []
  page.on('pageerror', (error) => errors.push(error.message))
  await page.goto('/')
  await expect(page.getByRole('heading', { level: 1 })).toBeVisible()
  const { boardId, boardTitle, op, plan, projectId, tag, workspace } = await seed(page)

  await page.goto(at(`/whiteboards/${boardId}`))
  await expect(canvas(page)).toBeVisible()

  // Frames: listed in reading order, each to jump to, present from and link to.
  await page.getByRole('button', { name: 'Frames (2)' }).click()
  const frames = page.getByRole('complementary', { name: 'Frames' }).or(page.getByRole('dialog', { name: 'Frames' }))
  await expect(frames.getByRole('button', { name: 'Ideas', exact: true })).toBeVisible()
  await expect(frames.getByRole('button', { name: 'Next steps', exact: true })).toBeVisible()
  await look(page, 'board-frames')

  // The card shows the page's name to someone who can open it.
  await frames.getByRole('button', { name: 'Next steps', exact: true }).click()
  const open = page.getByRole('link', { name: `Open Launch plan ${tag}` })
  await expect(open).toBeInViewport()
  await look(page, 'board-card')

  // Presenting: one frame at a time, stepped with the bar or the keys.
  await frames.getByRole('button', { name: 'Present from Ideas' }).click()
  const bar = page.getByRole('toolbar', { name: 'Presentation' })
  await expect(bar).toContainText('Ideas')
  await expect(bar).toContainText('1 of 2')
  await expect(page.getByRole('button', { name: 'Frames (2)' })).toBeHidden()
  await page.keyboard.press('ArrowRight')
  await expect(bar).toContainText('Next steps')
  await expect(bar.getByRole('button', { name: 'Next frame' })).toBeDisabled()
  await look(page, 'board-presenting')
  await page.keyboard.press('Escape')
  await expect(bar).toHaveCount(0)
  await expect(page.getByRole('button', { name: 'Frames (2)' })).toBeVisible()

  // Voting: three votes each, one on an element; a vote is this person's own until it ends.
  await page.getByRole('button', { name: 'Whiteboard actions' }).click()
  await page.getByRole('menuitem', { name: 'Fit drawing' }).click()
  await page.getByRole('button', { name: 'Voting and timer' }).click()
  await page.getByRole('menuitem', { name: 'Start voting…' }).click()
  const start = page.getByRole('dialog', { name: 'Start voting' })
  await start.getByLabel('What are you voting on?').fill('What do we do first?')
  await look(page, 'board-voting-start')
  await start.getByRole('button', { name: 'Start voting' }).click()
  const strip = page.locator('.aw-wb__session')
  await expect(strip).toContainText('Voting: What do we do first?')
  await expect(strip).toContainText('You have 3 votes')
  await expect(strip).toContainText('Nobody has voted yet')

  // A vote cast elsewhere (another tab, an agent's call) shows here: it marks where "Ship in March" sits.
  await op('whiteboard_vote_set', { whiteboardId: boardId, elementId: 'ship', on: true })
  const mine = page.getByRole('button', { name: 'Take your vote back' })
  await expect(mine).toHaveCount(1)
  await expect(strip).toContainText('You have 2 votes left')
  const mark = await mine.boundingBox()
  if (!mark) throw new Error('The vote has no place')
  const zoom = Number.parseInt(await page.locator('.reset-zoom-button').innerText(), 10) / 100
  // The other option is 320 board units to the right; its words are in its middle.
  await page.mouse.click(mark.x + 8 + (320 + 120) * zoom, mark.y + mark.height / 2 + 60 * zoom)
  await page.getByRole('button', { name: 'Vote for this' }).click()
  await expect(mine).toHaveCount(2)
  await expect(strip).toContainText('You have one vote left')
  await expect(strip).toContainText('One person has voted')
  await look(page, 'board-voting')

  // Taking one back frees it. (Nothing selected: the engine's style panel is out of the way.)
  await page.mouse.click(1240, 820)
  await mine.first().click()
  await expect(mine).toHaveCount(1)
  await expect(strip).toContainText('You have 2 votes left')

  // Ending shows each element's count, on the board and in a list.
  await page.getByRole('button', { name: 'End voting' }).click()
  const results = page.getByRole('complementary', { name: /^Results/ }).or(page.getByRole('dialog', { name: /^Results/ }))
  await expect(results).toContainText('One person voted, with 3 votes each')
  await expect(results).toContainText('Nobody is shown who voted for what')
  await expect(page.locator('.aw-wb__vote.is-count')).toHaveText(['1 vote'])
  await expect(strip).toContainText('Voting ended: What do we do first?')
  await look(page, 'board-voting-results')
  await results.getByRole('button', { name: 'Close panel' }).click()

  // The timer counts down from the moment the server started it.
  await page.getByRole('button', { name: 'Voting and timer' }).click()
  await page.getByRole('menuitem', { name: 'Timer: 5 minutes' }).click()
  await expect(page.getByRole('timer')).toContainText(/4:5\d/)
  await look(page, 'board-timer')
  await page.getByRole('timer').getByRole('button', { name: 'Stop' }).click()
  await expect(page.getByRole('timer')).toHaveCount(0)

  // A card for another thing is found by searching, as the person searching.
  const sheet = await op('sheet_create', { projectId, name: `Costs ${tag}`, cells: [{ cell: 'A1', input: 'Item' }] })
  await page.getByRole('button', { name: 'Whiteboard actions' }).click()
  await page.getByRole('menuitem', { name: 'Add a card…' }).click()
  const add = page.getByRole('dialog', { name: 'Add a card' })
  await add.getByLabel('Find a page, task, sheet, whiteboard or artifact').fill(`Costs ${tag}`)
  await add.getByRole('button', { name: 'Search' }).click()
  await expect(add.getByText(`Costs ${tag}`).first()).toBeVisible()
  await look(page, 'board-add-card')
  await add.getByRole('button', { name: 'Add' }).first().click()
  await expect(page.getByRole('link', { name: `Open Costs ${tag}` })).toBeVisible()
  await expect(page.getByText('All changes saved')).toBeVisible()
  const linked = await op('thing_get', { kind: 'sheet', id: sheet.id })
  expect((linked.links ?? []).some((link) => link.kind === 'embeds' && link.other.id === boardId)).toBe(true)

  // A link to a frame opens the board there; one to a frame that is gone says so.
  await page.goto(`${at(`/whiteboards/${boardId}`)}?frame=next`)
  await expect(page.getByRole('link', { name: `Open Launch plan ${tag}` })).toBeInViewport()
  await page.goto(`${at(`/whiteboards/${boardId}`)}?frame=nowhere`)
  await expect(page.getByText('That frame isn’t on this board any more')).toBeVisible()

  // A page shows one frame as the board has it, and says when it is removed.
  const address = `${workspaceHref(workspace, `/whiteboards/${boardId}`)}?frame=ideas`
  const notes = await op('page_create', {
    projectId,
    title: `Workshop notes ${tag}`,
    body: `What we came up with:\n\n[${boardTitle} · Ideas](${address} "embed")\n\nNext: owners.\n`,
  })
  await page.goto(at(`/projects/${projectId}/pages/${notes.id}`))
  const picture = page.getByRole('img', { name: 'The frame “Ideas”' })
  await expect(picture).toBeVisible()
  await expect(page.getByText(`Ideas, from ${boardTitle}`)).toBeVisible()
  // The server draws the frame for the scheme the page is in.
  await look(page, 'page-frame-embed', () => expect(picture).toBeVisible())
  await op('whiteboard_update_elements', { whiteboardId: boardId, operations: [{ op: 'delete', ids: ['ideas'] }], confirmDelete: true })
  await page.reload()
  await expect(page.getByText('This frame was removed from')).toBeVisible()
  await look(page, 'page-frame-gone')

  expect(plan.id).toBeTruthy()
  expect(errors, 'uncaught errors on the page').toEqual([])
})

test('a board’s frames and voting on a phone at 390px', async ({ page }) => {
  test.setTimeout(180_000)
  await page.setViewportSize({ width: 390, height: 844 })
  const errors: string[] = []
  page.on('pageerror', (error) => errors.push(error.message))
  await page.goto('/')
  await expect(page.getByRole('heading', { level: 1 })).toBeVisible()
  const { boardId, op } = await seed(page)
  await op('whiteboard_voting_start', { whiteboardId: boardId, title: 'What do we do first?', votesEach: 2 })
  await op('whiteboard_vote_set', { whiteboardId: boardId, elementId: 'ship', on: true })
  await op('whiteboard_timer_set', { whiteboardId: boardId, seconds: 600 })

  await page.goto(at(`/whiteboards/${boardId}`))
  await expect(canvas(page)).toBeVisible()
  const strip = page.locator('.aw-wb__session')
  await expect(strip).toContainText('Voting: What do we do first?')
  await expect(strip).toContainText('You have one vote left')
  await expect(page.getByRole('timer')).toContainText(/9:\d\d/)
  await expect(page.getByRole('button', { name: 'Take your vote back' })).toHaveCount(1)
  await look(page, 'board-session')

  await page.getByRole('button', { name: 'Whiteboard actions' }).click()
  await look(page, 'board-menu')
  await page.getByRole('menuitem', { name: 'Frames', exact: true }).click()
  const frames = page.getByRole('dialog', { name: 'Frames' }).or(page.getByRole('complementary', { name: 'Frames' }))
  await expect(frames.getByRole('button', { name: 'Next steps', exact: true })).toBeVisible()
  await look(page, 'board-frames')
  await frames.getByRole('button', { name: 'Present from Ideas' }).click()
  const bar = page.getByRole('toolbar', { name: 'Presentation' })
  await expect(bar).toContainText('1 of 2')
  await bar.getByRole('button', { name: 'Next frame' }).click()
  await expect(bar).toContainText('Next steps')
  await look(page, 'board-presenting')
  await bar.getByRole('button', { name: /^End/ }).click()
  await expect(bar).toHaveCount(0)

  // Ending the vote from the phone's menu shows the results.
  await page.getByRole('button', { name: 'Whiteboard actions' }).click()
  await page.getByRole('menuitem', { name: 'End voting and show results' }).click()
  await expect(page.getByText('Nobody is shown who voted for what')).toBeVisible()
  await look(page, 'board-voting-results')
  expect(errors, 'uncaught errors on the page').toEqual([])
})
