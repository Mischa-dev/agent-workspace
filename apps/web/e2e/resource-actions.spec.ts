import { expect, test, type Page } from '@playwright/test'

import { at } from './addresses'
import { storageStatePath } from './environment'
import { freshSpace, look } from './support/review'

// AWD-340: one set of actions on anything kept in a space. A page, a sheet
// and a whiteboard each offer Copy link, Make a copy and Move to another
// space in the same words, and the copied link is the thing's permanent
// address: it still opens the sheet after the sheet moves to another space.

test.use({ storageState: storageStatePath, deviceScaleFactor: 2 })

test.beforeEach(async ({ page }) => {
  await page.addInitScript(() => {
    if (window.top !== window) return
    window.localStorage.setItem(
      'agent-workspace:appearance:v2',
      JSON.stringify({ theme: 'system', overrides: {}, density: 'comfortable', textSize: 'default' }),
    )
    // What "Copy link" writes, kept where the walk can read it without asking the browser for its clipboard.
    Object.defineProperty(navigator, 'clipboard', {
      configurable: true,
      value: {
        writeText: (text: string) => {
          window.sessionStorage.setItem('walk:copied', text)
          return Promise.resolve()
        },
      },
    })
  })
})

async function copiedLink(page: Page, menu: string, kind: string, id: string) {
  await page.getByRole('button', { name: menu }).click()
  for (const action of ['Copy link', 'Make a copy', 'Move to another space']) {
    await expect(page.getByRole('menuitem', { name: action, exact: true })).toBeVisible()
  }
  await look(page, `actions-${kind}`)
  await page.getByRole('menuitem', { name: 'Copy link', exact: true }).click()
  await expect(page.getByText('Link copied')).toBeVisible()
  const copied = await page.evaluate(() => window.sessionStorage.getItem('walk:copied'))
  expect(copied).toMatch(new RegExp(`/t/${kind}/${id}$`))
  return copied as string
}

for (const width of [1440, 390] as const) {
  test(`A page, a sheet and a whiteboard share their actions, and a copied link survives a move at ${width}px`, async ({ page }) => {
    test.setTimeout(120_000)
    await page.setViewportSize({ width, height: width === 390 ? 844 : 900 })
    const errors: string[] = []
    page.on('pageerror', (error) => errors.push(error.message))
    await page.goto('/')
    await expect(page.getByRole('heading', { level: 1 })).toBeVisible()
    const { op, projectId, tag } = await freshSpace(page, 'Shared actions')
    const elsewhere = await op('space_create', { name: `Elsewhere ${tag}`, key: `EL${tag.toUpperCase()}` })

    const note = await op('page_create', { projectId, title: `Plan ${tag}`, body: 'Step one.' })
    const sheet = await op('sheet_create', { projectId, name: `Budget ${tag}`, cells: [{ cell: 'A1', input: 'Item' }, { cell: 'B1', input: '12' }] })
    const made = await op('whiteboard_create', { projectId, title: `Sketch ${tag}` })

    await page.goto(at(`/projects/${projectId}/pages/${note.id}`))
    await expect(page.getByRole('heading', { level: 1, name: `Plan ${tag}` })).toBeVisible()
    await copiedLink(page, 'More page actions', 'page', note.id)

    await page.goto(at(`/whiteboards/${made.whiteboard.id}`))
    await expect(page.getByRole('button', { name: 'Whiteboard actions' })).toBeVisible()
    await copiedLink(page, 'Whiteboard actions', 'whiteboard', made.whiteboard.id)

    await page.goto(at(`/projects/${projectId}/sheets/${sheet.id}`))
    await expect(page.getByRole('heading', { level: 1, name: `Budget ${tag}` })).toBeVisible()
    const link = await copiedLink(page, 'Sheet actions', 'sheet', sheet.id)

    // The sheet moves; the link copied before the move opens it where it is now.
    await op('doc_move', { id: sheet.id, toSpaceId: elsewhere.id })
    await page.goto(link)
    await expect(page.getByRole('heading', { level: 1, name: `Budget ${tag}` })).toBeVisible()
    await expect(page).toHaveURL(new RegExp(`/s/${elsewhere.id}/sheets/${sheet.id}`))

    expect(errors).toEqual([])
  })
}
