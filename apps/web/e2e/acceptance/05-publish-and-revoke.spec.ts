import { expect, test } from '@playwright/test'

import { spaceHref, workspaceHref } from '../../src/app/href'
import { at } from '../addresses'
import { storageStatePath } from '../environment'
import { APPEARANCE, teammate, withoutIds } from '../support/acceptance'
import { freshSpace, look } from '../support/review'

// AWD-340, acceptance scenario 5. One of each kind that can be published (a
// page, a sheet, a whiteboard, an artifact) is opened by a public link by
// someone who isn't signed in, and then the link is ended. Around that: the
// files a link serves and the ones it doesn't, what a published page shows
// of the things embedded in it, what search and a colleague outside the
// space can find, and whether anything behind the published view (a
// formula, the sheet an artifact reads, a file) can be had through it.
// Everything is published on this test server only.

test.use({ storageState: storageStatePath, deviceScaleFactor: 1 })

test.beforeEach(async ({ page }) => {
  await page.addInitScript(APPEARANCE)
})

test('5. one of each kind is published and revoked; nothing behind the public view comes out through it', async ({ page, browser }) => {
  test.setTimeout(300_000)
  const viewport = { width: 1440, height: 900 }
  await page.setViewportSize(viewport)
  const errors: string[] = []
  page.on('pageerror', (error) => errors.push(error.message))
  await page.goto('/')
  await expect(page.getByRole('heading', { level: 1 })).toBeVisible()
  const { op, projectId, tag, workspace } = await freshSpace(page, 'Open day')
  // A colleague in the workspace who is not in this space.
  const colleague = await teammate(browser, page, viewport)

  // The sheet: a total by formula, and a margin nobody outside should work out.
  const budget = `Budget ${tag}`
  const sheet = await op('sheet_create', {
    projectId,
    name: budget,
    cells: [
      { cell: 'A1', input: 'Item' }, { cell: 'B1', input: 'Cost' },
      { cell: 'A2', input: 'Venue' }, { cell: 'B2', input: '4200' },
      { cell: 'A3', input: 'Catering' }, { cell: 'B3', input: '2810' },
      { cell: 'A4', input: 'Total' }, { cell: 'B4', input: '=SUM(B2:B3)*1.137' },
    ],
  })
  const chart = await op('sheet_chart_set', { sheetId: sheet.id, title: 'Costs', source: 'A1:B3' })
  // The board and the artifact.
  const sketch = `Floor plan ${tag}`
  const board = await op('whiteboard_create', {
    projectId,
    title: sketch,
    operations: [
      { op: 'add', type: 'frame', id: 'hall', name: 'Hall', x: 0, y: 0, width: 600, height: 300 },
      { op: 'add', type: 'rectangle', id: 'stage', x: 40, y: 60, width: 200, height: 100, text: 'Stage left', frameId: 'hall' },
    ],
  })
  const whatIf = `What if ${tag}`
  const tool = await op('artifact_create', {
    spaceId: projectId,
    title: whatIf,
    retention: 'kept',
    template: { key: 'what_if', inputs: { heading: whatIf, intro: 'Nudge a line to see the total.', sheetId: sheet.id, range: 'A2:B3' } },
  })
  // The page: its own words, a picture, a file that is no picture, and one of each kind embedded.
  const plan = `Open day plan ${tag}`
  const note = await op('page_create', { projectId, title: plan, body: 'Doors open at nine.' })
  const drawing = await page.evaluate(() => {
    const canvas = document.createElement('canvas')
    canvas.width = 320
    canvas.height = 160
    const pen = canvas.getContext('2d')
    if (!pen) return ''
    pen.fillStyle = '#3d6b5c'
    pen.fillRect(20, 20, 280, 120)
    return canvas.toDataURL('image/png').split(',')[1]
  })
  const seating = await op('page_file_upload', { pageId: note.id, name: 'seating.png', dataBase64: drawing })
  const rota = await op('page_file_upload', { pageId: note.id, name: 'rota.txt', text: `Night shift: Dana (${tag})` })
  const sheetAddress = spaceHref(projectId, `/sheets/${sheet.id}`, workspace)
  const written = await op('page_get', { pageId: note.id })
  await op('page_update', {
    pageId: note.id,
    expectedVersion: written.version,
    body: [
      'Doors open at nine.',
      seating.embed,
      rota.embed,
      `[${budget} · Costs](${sheetAddress}?chart=${chart.chartId} "embed")`,
      `[${sketch} · Hall](${workspaceHref(workspace, `/whiteboards/${board.whiteboard.id}`)}?frame=hall "embed")`,
      `[${whatIf}](${spaceHref(projectId, `/artifacts/${tool.artifact.id}`, workspace)} "embed")`,
    ].join('\n\n'),
  })

  // Each is published by a public link.
  const things = [
    { kind: 'page', id: note.id, title: plan },
    { kind: 'sheet', id: sheet.id, title: budget },
    { kind: 'whiteboard', id: board.whiteboard.id, title: sketch },
    { kind: 'artifact', id: tool.artifact.id, title: whatIf },
  ] as const
  const links = new Map<string, { link: string; token: string }>()
  for (const thing of things) {
    const made = await op('thing_link_create', { kind: thing.kind, id: thing.id, public: true })
    if (!made.token) throw new Error(`No token for the ${thing.kind}`)
    links.set(thing.kind, { link: made.id, token: made.token })
  }
  const token = (kind: string) => links.get(kind)?.token ?? ''

  // Someone who isn't signed in.
  const outside = await browser.newContext({ storageState: { cookies: [], origins: [] }, viewport, deviceScaleFactor: 1 })
  await outside.addInitScript(APPEARANCE)
  const visitor = await outside.newPage()
  const visitorErrors: string[] = []
  visitor.on('pageerror', (error) => visitorErrors.push(error.message))
  const publicJson = async (kind: string) => {
    const answer = await visitor.request.get(`/api/v1/public/things/${token(kind)}`)
    return { status: answer.status(), text: await answer.text() }
  }

  // The page: its words and its picture; the embedded things are named, never shown.
  await visitor.goto(`/p/${token('page')}`)
  await expect(visitor.getByRole('heading', { level: 1, name: plan })).toBeVisible()
  await expect(visitor.getByText('Doors open at nine.')).toBeVisible()
  const seats = visitor.getByRole('img', { name: 'seating.png' })
  await expect.poll(() => seats.evaluate((image: HTMLImageElement) => image.naturalWidth)).toBe(320)
  await expect(visitor.getByText('rota.txt · a file kept with the original')).toBeVisible()
  for (const hidden of ['4200', '4,200', '2810', 'Stage left', 'Nudge a line', 'Night shift']) await expect(visitor.getByText(hidden)).toHaveCount(0)
  await expect(visitor.locator('iframe')).toHaveCount(0)
  await look(visitor, 'acceptance-5-public-page')
  const pageOut = await publicJson('page')
  expect(pageOut.status).toBe(200)
  for (const hidden of ['4200', '2810', 'SUM', 'Stage left', 'Night shift', 'Nudge a line']) expect(withoutIds(pageOut.text)).not.toContain(hidden)

  // Files: the picture the page shows comes through the link; nothing else does, and nothing comes without the link.
  const picture = `/api/v1/public/things/${token('page')}/files/${seating.fileId}`
  expect((await visitor.request.get(picture)).status()).toBe(200)
  expect((await visitor.request.get(`/api/v1/public/things/${token('page')}/files/${rota.fileId}`)).status()).toBe(404)
  // Another thing's link doesn't serve this page's picture.
  expect((await visitor.request.get(`/api/v1/public/things/${token('sheet')}/files/${seating.fileId}`)).status()).toBe(404)
  for (const direct of [`/files/${seating.fileId}`, `/api/v1/files/${seating.fileId}`, `/api/v1/files/${seating.fileId}/content`, `/api/v1/files/${rota.fileId}/content`]) {
    const answer = await visitor.request.get(direct)
    const type = answer.headers()['content-type'] ?? ''
    // The app's own page (which asks to sign in) or a refusal: never the file.
    expect(answer.status() === 401 || answer.status() === 404 || type.includes('text/html'), `${direct} answered ${answer.status()} ${type}`).toBe(true)
    expect(await answer.text()).not.toContain('Night shift')
  }

  // The sheet: values, not the formula that made them.
  await visitor.goto(`/p/${token('sheet')}`)
  await expect(visitor.getByRole('heading', { level: 1, name: budget })).toBeVisible()
  await expect(visitor.getByRole('cell', { name: '7,970.37' })).toBeVisible()
  const sheetOut = await publicJson('sheet')
  expect(sheetOut.text).toContain('7970.37')
  for (const hidden of ['SUM', '1.137', 'formula":"=']) expect(sheetOut.text).not.toContain(hidden)

  // The whiteboard: a picture of it.
  await visitor.goto(`/p/${token('whiteboard')}`)
  const drawn = visitor.getByRole('img', { name: `The whiteboard “${sketch}”` })
  await expect.poll(() => drawn.evaluate((image: HTMLImageElement) => image.naturalWidth)).toBeGreaterThan(0)

  // The artifact: its design, in the locked frame, without the numbers of the sheet it reads.
  await visitor.goto(`/p/${token('artifact')}`)
  await expect(visitor.getByRole('heading', { level: 1, name: whatIf })).toBeVisible()
  const shell = visitor.locator('iframe.aw-artifact-frame__window')
  await expect(shell).toHaveAttribute('sandbox', 'allow-scripts')
  const design = visitor.frameLocator(`iframe[title="${whatIf}"]`)
  await expect(design.getByText('You can’t see the sheet these numbers come from.')).toBeVisible()
  await expect(design.getByText('Catering')).toHaveCount(0)
  const frameAddress = (await shell.getAttribute('src')) ?? ''
  expect((await visitor.request.get(frameAddress)).status()).toBe(200)
  const toolOut = await publicJson('artifact')
  for (const hidden of ['4200', '2810', 'Catering']) expect(withoutIds(toolOut.text)).not.toContain(hidden)
  expect(toolOut.text).not.toContain(sheet.id)
  await look(visitor, 'acceptance-5-public-artifact')

  // Publishing put none of it in search, for the visitor or for a colleague outside the space.
  const searching = await visitor.request.post(`/api/v2/w/${workspace}/ops/workspace_search`, { data: { query: budget } })
  expect(searching.status()).toBeGreaterThanOrEqual(400)
  for (const thing of things) {
    const found = await colleague.call('workspace_search', { query: thing.title })
    expect(JSON.stringify(found)).not.toContain(thing.id)
    const opened = await colleague.call('thing_get', { kind: thing.kind, id: thing.id })
    expect(opened.outcome, `${thing.kind} by its id`).not.toBe('ok')
  }
  // Signed in, the colleague opens the link like anyone, and sees what the link shows and no more.
  await colleague.page.goto(`/p/${token('page')}`)
  await expect(colleague.page.getByRole('heading', { level: 1, name: plan })).toBeVisible()
  await expect(colleague.page.getByText('4,200')).toHaveCount(0)
  await expect(colleague.page.locator('iframe')).toHaveCount(0)

  // In the space, the page still shows its embeds live to someone who may see them.
  await page.goto(at(spaceHref(projectId, `/pages/${note.id}`, workspace)))
  await expect(page.getByRole('heading', { level: 1, name: plan })).toBeVisible()
  await expect(page.getByText('4,200').first()).toBeVisible()

  // Each link is ended. The page's is turned off in its Share dialog; the others by the same operation.
  await page.getByRole('button', { name: 'Share', exact: true }).click()
  const dialog = page.getByRole('dialog', { name: `Share “${plan}”` })
  await dialog.getByRole('button', { name: 'Turn off' }).click()
  await expect(dialog.getByText('No links yet.')).toBeVisible()
  await look(page, 'acceptance-5-link-turned-off')
  await dialog.getByRole('button', { name: 'Done' }).click()
  for (const thing of things.slice(1)) await op('thing_share_remove', { kind: thing.kind, id: thing.id, link: links.get(thing.kind)?.link })

  // Signed out, each link opens nothing: not the view, not its data, not the picture, not the artifact's frame.
  for (const thing of things) {
    await visitor.goto(`/p/${token(thing.kind)}`)
    await expect(visitor.getByRole('heading', { level: 1, name: 'This link doesn’t work' })).toBeVisible()
    await expect(visitor.getByText(thing.title)).toHaveCount(0)
    expect((await publicJson(thing.kind)).status).toBe(404)
  }
  await look(visitor, 'acceptance-5-revoked')
  expect((await visitor.request.get(picture)).status()).toBe(404)
  expect((await visitor.request.get(frameAddress)).ok()).toBe(false)
  // Signed in, the old link is as dead for the colleague.
  await colleague.page.goto(`/p/${token('sheet')}`)
  await expect(colleague.page.getByRole('heading', { level: 1, name: 'This link doesn’t work' })).toBeVisible()
  // The things themselves are untouched for the people of the space.
  await page.reload()
  await expect(page.getByText('4,200').first()).toBeVisible()
  expect((await op('thing_share_list', { kind: 'sheet', id: sheet.id })).links).toEqual([])

  await outside.close()
  await colleague.context.close()
  expect(errors).toEqual([])
  expect(visitorErrors).toEqual([])
})
