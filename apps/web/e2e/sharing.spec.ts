import { expect, test, type Page } from '@playwright/test'

import { spaceHref } from '../src/app/href'
import { at } from './addresses'
import { ports, storageStatePath } from './environment'
import { freshSpace, look } from './support/review'

// AWD-340: share and publish each kind. A sheet, a whiteboard, an artifact
// and a page are each opened by a link: read-only, with no app around them,
// by someone who isn't signed in. Someone signed in saves a copy to their
// own space. Turning the link off, or moving the thing to another space,
// ends it. At a desk and on a phone, light and dark.

// One device pixel per pixel: the walk looks inside an artifact's frame on
// another site (see artifacts.spec.ts).
test.use({ storageState: storageStatePath, deviceScaleFactor: 1 })

const APPEARANCE = () => {
  // This runs in the artifact's frame too, which has no storage to write.
  if (window.top !== window) return
  window.localStorage.setItem('agent-workspace:appearance:v2', JSON.stringify({ theme: 'system', overrides: {}, density: 'comfortable', textSize: 'default' }))
}

test.beforeEach(async ({ page }) => {
  await page.addInitScript(APPEARANCE)
})

/** Opens the thing's Share dialog from its menu, makes a public link and answers its address. */
async function shareFromMenu(page: Page, menu: string, title: string, noun: string, shot: string) {
  await page.getByRole('button', { name: menu }).click()
  await page.getByRole('menuitem', { name: 'Share', exact: true }).click()
  const dialog = page.getByRole('dialog', { name: `Share “${title}”` })
  await expect(dialog.getByText('No links yet.')).toBeVisible()
  // Only a page is shared with a named person.
  await expect(dialog.getByRole('heading', { name: 'People' })).toHaveCount(0)
  await expect(dialog.getByLabel('Anyone with the link, without signing in')).toBeChecked()
  await dialog.getByRole('button', { name: 'Make a link' }).click()
  await expect(dialog.getByText(`Anyone with this link can open the ${noun}.`)).toBeVisible()
  const url = (await dialog.locator('.aw-share__url').textContent()) ?? ''
  expect(url).toMatch(/\/p\/aw_ln_/)
  await look(page, shot)
  await dialog.getByRole('button', { name: 'Done' }).click()
  return url
}

for (const width of [1440, 390] as const) {
  test(`each kind is published by link, saved to My space and revoked at ${width}px`, async ({ page, browser }) => {
    test.setTimeout(240_000)
    const viewport = { width, height: width === 390 ? 844 : 900 }
    await page.setViewportSize(viewport)
    const errors: string[] = []
    page.on('pageerror', (error) => errors.push(error.message))
    await page.goto('/')
    await expect(page.getByRole('heading', { level: 1 })).toBeVisible()
    const { op, projectId, tag } = await freshSpace(page, 'Published')
    const elsewhere = await op('space_create', { name: `Elsewhere ${tag}`, key: `EL${tag.toUpperCase()}` })

    const budget = `Budget ${tag}`
    const sheet = await op('sheet_create', {
      projectId,
      name: budget,
      cells: [
        { cell: 'A1', input: 'Item' },
        { cell: 'B1', input: 'Cost' },
        { cell: 'A2', input: 'Venue' },
        { cell: 'B2', input: '4200' },
        { cell: 'A3', input: 'Catering' },
        { cell: 'B3', input: '2810' },
        { cell: 'A4', input: 'Total' },
        { cell: 'B4', input: '=SUM(B2:B3)' },
      ],
    })
    const plan = `Plan ${tag}`
    const note = await op('page_create', { projectId, title: plan, body: 'We open the doors at nine.\n\n- Venue booked\n- Catering chosen' })
    // The page shows one picture and names one file that is no picture.
    const drawing = await page.evaluate(() => {
      const canvas = document.createElement('canvas')
      canvas.width = 640
      canvas.height = 280
      const pen = canvas.getContext('2d')
      if (!pen) return ''
      pen.fillStyle = '#f4f1ea'
      pen.fillRect(0, 0, 640, 280)
      pen.fillStyle = '#3d6b5c'
      ;[120, 190, 90, 220].forEach((tall, at) => pen.fillRect(60 + at * 140, 250 - tall, 90, tall))
      return canvas.toDataURL('image/png').split(',')[1]
    })
    const seating = await op('page_file_upload', { pageId: note.id, name: 'seating.png', dataBase64: drawing })
    const costs = await op('page_file_upload', { pageId: note.id, name: 'costs.txt', text: 'Venue 4200' })
    const written = await op('page_get', { pageId: note.id })
    await op('page_update', {
      pageId: note.id,
      expectedVersion: written.version,
      body: `We open the doors at nine.\n\n- Venue booked\n- Catering chosen\n\n${seating.embed}\n\n${costs.embed}\n`,
    })
    const sketch = `Sketch ${tag}`
    const board = await op('whiteboard_create', { projectId, title: sketch, operations: [{ op: 'add', type: 'rectangle', id: 'box', text: 'Stage left' }] })
    const whatIf = `What if ${tag}`
    const tool = await op('artifact_create', {
      spaceId: projectId,
      title: whatIf,
      retention: 'kept',
      template: { key: 'what_if', inputs: { heading: whatIf, intro: 'Nudge a line to see the total.', sheetId: sheet.id, range: 'A2:B3' } },
    })

    // Someone who isn't signed in.
    const outside = await browser.newContext({ storageState: { cookies: [], origins: [] }, viewport, deviceScaleFactor: 1 })
    await outside.addInitScript(APPEARANCE)
    const visitor = await outside.newPage()
    const visitorErrors: string[] = []
    visitor.on('pageerror', (error) => visitorErrors.push(error.message))

    // The sheet: shared from its menu, read as values by the visitor.
    await page.goto(at(`/projects/${projectId}/sheets/${sheet.id}`))
    await expect(page.getByRole('heading', { level: 1, name: budget })).toBeVisible()
    const sheetLink = await shareFromMenu(page, 'Sheet actions', budget, 'sheet', 'share-sheet')
    await visitor.goto(sheetLink)
    await expect(visitor.getByRole('heading', { level: 1, name: budget })).toBeVisible()
    await expect(visitor.getByRole('cell', { name: 'Catering' })).toBeVisible()
    await expect(visitor.getByRole('cell', { name: '7,010' })).toBeVisible()
    await expect(visitor.getByText('SUM')).toHaveCount(0)
    await expect(visitor.getByRole('button', { name: 'Save to my space' })).toHaveCount(0)
    await look(visitor, 'shared-sheet')

    // Signed in, the same link offers a copy in My space.
    await page.goto(sheetLink)
    await expect(page.getByRole('heading', { level: 1, name: budget })).toBeVisible()
    await page.getByRole('button', { name: 'Save to my space' }).click()
    await expect(page.getByText('Saved to My space. Only you can open the copy.')).toBeVisible()
    await look(page, 'shared-sheet-saved')
    await page.getByRole('link', { name: 'Open your copy' }).click()
    await expect(page.getByRole('heading', { level: 1, name: budget })).toBeVisible()
    await expect(page).not.toHaveURL(new RegExp(sheet.id))
    // A phone keeps the space's sidebar behind its menu.
    if (width !== 390) await expect(page.getByRole('navigation', { name: 'Sidebar' }).getByRole('link', { name: 'My space' })).toBeVisible()

    // The whiteboard: a picture of the drawing.
    await page.goto(at(`/whiteboards/${board.whiteboard.id}`))
    await expect(page.getByRole('button', { name: 'Whiteboard actions' })).toBeVisible()
    const boardLink = await shareFromMenu(page, 'Whiteboard actions', sketch, 'whiteboard', 'share-whiteboard')
    await visitor.goto(boardLink)
    await expect(visitor.getByRole('heading', { level: 1, name: sketch })).toBeVisible()
    const picture = visitor.getByRole('img', { name: `The whiteboard “${sketch}”` })
    await expect(picture).toBeVisible()
    await expect.poll(() => picture.evaluate((image: HTMLImageElement) => image.naturalWidth)).toBeGreaterThan(0)
    await look(visitor, 'shared-whiteboard')

    // The artifact: its design in the same locked frame, without the sheet's numbers behind it.
    await page.goto(spaceHref(projectId, `/artifacts/${tool.artifact.id}`, 'smoke-org'))
    await expect(page.frameLocator(`iframe[title="${whatIf}"]`).getByText('Catering', { exact: true })).toBeVisible()
    const toolLink = await shareFromMenu(page, 'More actions', whatIf, 'artifact', 'share-artifact')
    await visitor.goto(toolLink)
    await expect(visitor.getByRole('heading', { level: 1, name: whatIf })).toBeVisible()
    const shell = visitor.locator('iframe.aw-artifact-frame__window')
    await expect(shell).toHaveAttribute('sandbox', 'allow-scripts')
    expect(new URL((await shell.getAttribute('src')) ?? '').host).toBe(`localhost:${ports.server}`)
    const design = visitor.frameLocator(`iframe[title="${whatIf}"]`)
    await expect(design.getByRole('heading', { name: whatIf })).toBeVisible()
    await expect(design.getByText('You can’t see the sheet these numbers come from.')).toBeVisible()
    await expect(design.getByText('Catering')).toHaveCount(0)
    await look(visitor, 'shared-artifact')

    // The page keeps its people and its links in one dialog.
    await page.goto(at(`/projects/${projectId}/pages/${note.id}`))
    await expect(page.getByRole('heading', { level: 1, name: plan })).toBeVisible()
    await page.getByRole('button', { name: 'Share', exact: true }).click()
    const pageDialog = page.getByRole('dialog', { name: `Share “${plan}”` })
    await expect(pageDialog.getByRole('heading', { name: 'People' })).toBeVisible()
    await pageDialog.getByRole('button', { name: 'Make a link' }).click()
    await expect(pageDialog.getByText('Anyone with this link can open the page.')).toBeVisible()
    const pageLink = (await pageDialog.locator('.aw-share__url').textContent()) ?? ''
    await pageDialog.getByRole('button', { name: 'Done' }).click()
    await visitor.goto(pageLink)
    await expect(visitor.getByRole('heading', { level: 1, name: plan })).toBeVisible()
    await expect(visitor.getByText('We open the doors at nine.')).toBeVisible()
    // The picture the page shows is drawn through the link; its other file is only named.
    const seats = visitor.getByRole('img', { name: 'seating.png' })
    await expect.poll(() => seats.evaluate((image: HTMLImageElement) => image.naturalWidth)).toBe(640)
    expect(await seats.getAttribute('src')).toContain('/api/v1/public/things/')
    await expect(visitor.getByText('costs.txt · a file kept with the original')).toBeVisible()
    await expect(visitor.getByRole('link', { name: 'costs.txt' })).toHaveCount(0)
    await look(visitor, 'shared-page')

    // A copy saved from the link holds the picture, and says what it left.
    await page.goto(pageLink)
    await expect(page.getByRole('heading', { level: 1, name: plan })).toBeVisible()
    await expect.poll(() => page.getByRole('img', { name: 'seating.png' }).evaluate((image: HTMLImageElement) => image.naturalWidth)).toBe(640)
    await page.getByRole('button', { name: 'Save to my space' }).click()
    await expect(page.getByText('It holds the page’s words and pictures. Its other files stay with the original.', { exact: false })).toBeVisible()
    await look(page, 'shared-page-saved')

    // Turned off: the visitor's link opens nothing.
    await page.goto(at(`/whiteboards/${board.whiteboard.id}`))
    await page.getByRole('button', { name: 'Whiteboard actions' }).click()
    await page.getByRole('menuitem', { name: 'Share', exact: true }).click()
    const boardDialog = page.getByRole('dialog', { name: `Share “${sketch}”` })
    await boardDialog.getByRole('button', { name: 'Turn off' }).click()
    await expect(boardDialog.getByText('No links yet.')).toBeVisible()
    await boardDialog.getByRole('button', { name: 'Done' }).click()
    await visitor.goto(boardLink)
    await expect(visitor.getByRole('heading', { level: 1, name: 'This link doesn’t work' })).toBeVisible()
    await look(visitor, 'shared-gone')

    // Moving the sheet to another space says its link stops, and it does.
    await page.goto(at(`/projects/${projectId}/sheets/${sheet.id}`))
    await page.getByRole('button', { name: 'Sheet actions' }).click()
    await page.getByRole('menuitem', { name: 'Move to another space', exact: true }).click()
    const move = page.getByRole('dialog', { name: `Move “${budget}”` })
    await move.getByLabel('Move to').selectOption(elsewhere.id)
    await expect(move.getByText('1 share link to it stops working', { exact: false })).toBeVisible()
    await look(page, 'move-ends-links')
    await move.getByRole('button', { name: 'Move', exact: true }).click()
    await expect(page).toHaveURL(new RegExp(`/s/${elsewhere.id}/sheets/${sheet.id}`))
    await visitor.goto(sheetLink)
    await expect(visitor.getByRole('heading', { level: 1, name: 'This link doesn’t work' })).toBeVisible()
    // The artifact's numbers went with the sheet; its own link still opens its design.
    await visitor.goto(toolLink)
    await expect(visitor.getByRole('heading', { level: 1, name: whatIf })).toBeVisible()

    await outside.close()
    expect(errors).toEqual([])
    expect(visitorErrors).toEqual([])
  })
}
