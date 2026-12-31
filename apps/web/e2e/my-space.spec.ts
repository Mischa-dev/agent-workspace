import { expect, test } from '@playwright/test'

import { spaceHref } from '../src/app/href'
import { at } from './addresses'
import { storageStatePath } from './environment'
import { freshSpace, look, reviewWriter } from './support/review'

// AWD-340: My space. The workspace menu leads each person to their own space; it
// opens on everything in it and says nobody else can open it. What a
// personal space doesn't hold says so, and its bare address opens it. A
// draft moves out into a project and back, and each move says who can open
// it before and after. A copy leaves the draft where it is and says who can
// open the copy. A new whiteboard, and a page made from a DM's message,
// can start in My space.

test.use({ storageState: storageStatePath, deviceScaleFactor: 2 })

test.beforeEach(async ({ page }) => {
  await page.addInitScript(() => {
    window.localStorage.setItem(
      'agent-workspace:appearance:v2',
      JSON.stringify({ theme: 'system', overrides: {}, density: 'comfortable', textSize: 'default' }),
    )
  })
})

for (const width of [1440, 390] as const) {
  test(`My space is reached from the workspace menu and holds drafts at ${width}px`, async ({ page }) => {
    test.setTimeout(120_000)
    await page.setViewportSize({ width, height: width === 390 ? 844 : 900 })
    const errors: string[] = []
    page.on('pageerror', (error) => errors.push(error.message))
    await page.goto('/')
    await expect(page.getByRole('heading', { level: 1 })).toBeVisible()
    const { op, tag } = await reviewWriter(page)

    // From the workspace menu in the sidebar (a drawer on a phone).
    if (width === 390) await page.getByRole('button', { name: /open navigation/i }).first().click()
    await page.getByRole('navigation', { name: 'Sidebar' }).getByRole('button', { name: /^Workspace:/ }).click()
    await page.getByRole('menuitem', { name: 'My space' }).click()
    await expect(page).toHaveURL(/\/s\/[0-9a-f-]+\/docs$/)
    await expect(page.getByRole('heading', { level: 1, name: 'My space' })).toBeVisible()
    await expect(page.getByText('Only you can open what’s here.')).toBeVisible()
    // It comes with a Notes page; nothing here offers a choice of who can see it.
    await expect(page.getByRole('main').getByRole('link', { name: 'Notes', exact: true })).toBeVisible()
    await look(page, 'my-space')

    const mine = await op('space_personal_get', {})
    expect(page.url()).toContain(mine.id)
    await op('sheet_create', { projectId: mine.id, name: `Budget draft ${tag}`, cells: [{ cell: 'A1', input: 'Item' }, { cell: 'B1', input: '12' }] })
    await page.reload()
    await expect(page.getByRole('link', { name: `Budget draft ${tag}` })).toBeVisible()
    await page.getByRole('button', { name: `Actions for Budget draft ${tag}` }).click()
    await expect(page.getByRole('menuitem', { name: 'Move', exact: true })).toBeVisible()
    await expect(page.getByRole('menuitem', { name: 'Move to another space' })).toBeVisible()
    await expect(page.getByRole('menuitem', { name: 'Who can see it' })).toHaveCount(0)
    await page.keyboard.press('Escape')

    // In the sidebar it opens by name, with what a personal space holds.
    if (width === 1440) {
      const sidebar = page.getByRole('navigation', { name: 'Sidebar' }).getByRole('listitem').filter({ has: page.getByRole('link', { name: 'My space' }) }).last()
      await expect(sidebar.getByRole('link', { name: 'Everything' })).toHaveAttribute('aria-current', 'page')
      await expect(sidebar.getByRole('link', { name: 'Artifacts' })).toBeVisible()
      await expect(sidebar.getByRole('link', { name: 'Overview' })).toHaveCount(0)
      await expect(sidebar.getByRole('link', { name: 'My space' })).toBeVisible()
    }

    // The bare address a tool answers with opens it.
    await page.goto(spaceHref(mine.id, '', 'smoke-org'))
    await expect(page).toHaveURL(/\/docs$/)
    await expect(page.getByRole('heading', { level: 1, name: 'My space' })).toBeVisible()

    // What it doesn't hold says so, and leads back.
    await page.goto(spaceHref(mine.id, '/tasks', 'smoke-org'))
    await expect(page.getByRole('heading', { name: 'My space doesn’t hold tasks' })).toBeVisible()
    await look(page, 'my-space-no-tasks')
    await page.getByRole('link', { name: 'Open My space' }).click()
    await expect(page.getByRole('heading', { level: 1, name: 'My space' })).toBeVisible()

    expect(errors).toEqual([])
  })
}

for (const width of [1440, 390] as const) {
  test(`A draft moves from My space into a project and back at ${width}px`, async ({ page }) => {
    test.setTimeout(120_000)
    await page.setViewportSize({ width, height: width === 390 ? 844 : 900 })
    const errors: string[] = []
    page.on('pageerror', (error) => errors.push(error.message))
    await page.goto('/')
    await expect(page.getByRole('heading', { level: 1 })).toBeVisible()
    const { op, projectId, tag } = await freshSpace(page, 'Launch plan')
    const project = `Launch plan ${tag}`
    const mine = await op('space_personal_get', {})
    const name = `Costs draft ${tag}`
    const sheet = await op('sheet_create', { projectId: mine.id, name, cells: [{ cell: 'A1', input: 'Item' }, { cell: 'B1', input: '12' }] })
    // A page that shows the sheet, by the address it has before it moves.
    const note = await op('page_create', { projectId: mine.id, title: `Costs note ${tag}`, body: `[Costs](${spaceHref(mine.id, `/sheets/${sheet.id}`, 'smoke-org')}?range=A1:B1 "embed")\n` })

    // From My space: the row's menu asks where, and says who can open it now and after.
    await page.goto(spaceHref(mine.id, '/docs', 'smoke-org'))
    await page.getByRole('button', { name: `Actions for ${name}` }).click()
    await page.getByRole('menuitem', { name: 'Move to another space' }).click()
    const dialog = page.getByRole('dialog', { name: `Move “${name}”` })
    await dialog.getByLabel('Move to').selectOption({ label: project })
    await expect(dialog.getByText('Only you can open it.')).toBeVisible()
    await expect(dialog.getByText(new RegExp(`of ${project} can open it\\.`))).toBeVisible()
    await look(page, 'move-out-of-my-space')
    await dialog.getByRole('button', { name: 'Move', exact: true }).click()
    await expect(page.getByText(`Moved to ${project}`)).toBeVisible()
    await expect(page.getByRole('link', { name })).toHaveCount(0)

    // The address it had in My space leads to where it is now.
    await page.goto(spaceHref(mine.id, `/sheets/${sheet.id}`, 'smoke-org'))
    await expect(page).toHaveURL(new RegExp(`/s/${projectId}/sheets/${sheet.id}`))
    await expect(page.getByRole('heading', { level: 1, name })).toBeVisible()

    // A page that showed it before the move still shows it.
    await page.goto(spaceHref(mine.id, `/pages/${note.id}`, 'smoke-org'))
    await expect(page.getByRole('heading', { level: 1, name: `Costs note ${tag}` })).toBeVisible()
    await expect(page.getByText('Item', { exact: true })).toBeVisible()
    await expect(page.getByText('12', { exact: true })).toBeVisible()
    await look(page, 'embed-follows-a-moved-sheet')
    await page.goto(spaceHref(projectId, `/sheets/${sheet.id}`, 'smoke-org'))
    await expect(page.getByRole('heading', { level: 1, name })).toBeVisible()

    // And back, from the sheet itself: private again.
    await page.getByRole('button', { name: 'Sheet actions' }).click()
    await page.getByRole('menuitem', { name: 'Move to another space' }).click()
    const back = page.getByRole('dialog', { name: `Move “${name}”` })
    await back.getByLabel('Move to').selectOption({ label: 'My space (only you)' })
    await expect(back.getByText('After the move:')).toBeVisible()
    await expect(back.getByText('Only you can open it.')).toBeVisible()
    await look(page, 'move-into-my-space')
    await back.getByRole('button', { name: 'Move', exact: true }).click()
    await expect(page.getByText('Moved to My space')).toBeVisible()
    await expect(page).toHaveURL(new RegExp(`/s/${mine.id}/sheets/${sheet.id}`))
    await expect(page.getByRole('heading', { level: 1, name })).toBeVisible()

    expect(errors).toEqual([])
  })

  test(`A draft is copied from My space into a project and stays at ${width}px`, async ({ page }) => {
    test.setTimeout(120_000)
    await page.setViewportSize({ width, height: width === 390 ? 844 : 900 })
    const errors: string[] = []
    page.on('pageerror', (error) => errors.push(error.message))
    await page.goto('/')
    await expect(page.getByRole('heading', { level: 1 })).toBeVisible()
    const { op, projectId, tag } = await freshSpace(page, 'Launch plan')
    const project = `Launch plan ${tag}`
    const mine = await op('space_personal_get', {})
    const title = `Pitch draft ${tag}`
    const draft = await op('page_create', { projectId: mine.id, title, body: 'Why now.' })

    // From the tree: a copy beside the draft is still only mine.
    await page.goto(spaceHref(mine.id, '/docs', 'smoke-org'))
    await page.getByRole('button', { name: `Actions for ${title}` }).click()
    await page.getByRole('menuitem', { name: 'Make a copy' }).click()
    const dialog = page.getByRole('dialog', { name: `Copy “${title}”` })
    await expect(dialog.getByText('Only you can open it.')).toBeVisible()
    await expect(dialog.getByText(`It will be called “Copy of ${title}”.`)).toBeVisible()
    // Into the project: the dialog says who will open the copy there.
    await dialog.getByLabel('Copy to').selectOption({ label: project })
    await expect(dialog.getByText(new RegExp(`of ${project} can open it\\.`))).toBeVisible()
    await expect(dialog.getByText(`It will be called “${title}”.`)).toBeVisible()
    await look(page, 'copy-out-of-my-space')
    await dialog.getByRole('button', { name: 'Make a copy' }).click()
    await expect(page.getByText(`Copied to ${project}`)).toBeVisible()
    // The draft is still here, and the copy opens in the project.
    await expect(page.getByRole('link', { name: title })).toBeVisible()
    await page.getByRole('button', { name: 'Open the copy' }).click()
    await expect(page).toHaveURL(new RegExp(`/s/${projectId}/pages/`))
    await expect(page.getByRole('heading', { level: 1, name: title })).toBeVisible()
    await expect(page.getByText('Why now.')).toBeVisible()
    expect(page.url()).not.toContain(draft.id)

    // From the copy itself, one back into My space.
    await page.getByRole('button', { name: 'More page actions' }).click()
    await page.getByRole('menuitem', { name: 'Make a copy' }).click()
    const back = page.getByRole('dialog', { name: `Copy “${title}”` })
    await back.getByLabel('Copy to').selectOption({ label: 'My space (only you)' })
    await expect(back.getByText('Only you can open it.')).toBeVisible()
    await expect(back.getByText(`It will be called “${title} (2)”.`)).toBeVisible()
    await look(page, 'copy-into-my-space')
    await back.getByRole('button', { name: 'Make a copy' }).click()
    await expect(page.getByText('Copied to My space')).toBeVisible()

    expect(errors).toEqual([])
  })

  test(`A whiteboard and a page from a DM start in My space at ${width}px`, async ({ page }) => {
    test.setTimeout(120_000)
    await page.setViewportSize({ width, height: width === 390 ? 844 : 900 })
    const errors: string[] = []
    page.on('pageerror', (error) => errors.push(error.message))
    await page.goto('/')
    await expect(page.getByRole('heading', { level: 1 })).toBeVisible()
    const { op, tag } = await reviewWriter(page)
    const mine = await op('space_personal_get', {})

    // A new whiteboard asks who can see it: only me is one of the answers.
    await page.goto(at('/whiteboards'))
    await page.getByRole('button', { name: 'New whiteboard' }).first().click()
    const dialog = page.getByRole('dialog', { name: 'New whiteboard' })
    await dialog.getByLabel('Title').fill(`Private sketch ${tag}`)
    await dialog.getByLabel('Who can see it').selectOption({ label: 'Only you (My space)' })
    await look(page, 'new-board-in-my-space')
    await dialog.getByRole('button', { name: 'Create whiteboard' }).click()
    await expect(page).toHaveURL(/\/whiteboards\/[^/]+$/)
    const board = await op('thing_get', { kind: 'whiteboard', id: page.url().split('/').at(-1) ?? '' })
    expect(board.thing.spaceId).toBe(mine.id)

    // A message in a DM becomes a page, in My space unless a project is picked.
    const agent = await op('agent_create', { displayName: `Scout ${tag}`, handle: `scout-${tag}` })
    const words = `The supplier quoted 4200 (${tag}).`
    const dm = await op('conversation_start', { people: [agent.accountId], text: words })
    await page.goto(at(`/dm/${dm.conversation.id}`))
    const message = page.locator('article.aw-msg', { hasText: words })
    await expect(message).toBeVisible()
    await message.hover()
    await message.getByRole('button', { name: 'More' }).click()
    await page.getByRole('menuitem', { name: 'Make a page…' }).click()
    const make = page.getByRole('dialog', { name: 'Make a page' })
    await expect(make.getByLabel('Where')).toHaveValue(mine.id)
    await expect(make.getByRole('option', { name: 'My space (only you)' })).toBeAttached()
    await make.getByLabel('Title').fill(`Supplier quote ${tag}`)
    await look(page, 'page-from-dm-in-my-space')
    await make.getByRole('button', { name: 'Make page' }).click()
    await expect(page.getByText(`Made “Supplier quote ${tag}”`)).toBeVisible()
    await page.getByRole('button', { name: 'Open', exact: true }).click()
    await expect(page).toHaveURL(new RegExp(`/s/${mine.id}/pages/`))
    await expect(page.getByText(words)).toBeVisible()

    expect(errors).toEqual([])
  })
}
