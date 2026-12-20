import { expect, test } from '@playwright/test'

import { spaceHref } from '../src/app/href'
import { storageStatePath } from './environment'
import { look, reviewWriter } from './support/review'

// AWD-340: My space. The rail leads each person to their own space; it
// opens on everything in it and says nobody else can open it. What a
// personal space doesn't hold says so, and its bare address opens it.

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
  test(`My space is reached from the rail and holds drafts at ${width}px`, async ({ page }) => {
    test.setTimeout(120_000)
    await page.setViewportSize({ width, height: width === 390 ? 844 : 900 })
    const errors: string[] = []
    page.on('pageerror', (error) => errors.push(error.message))
    await page.goto('/')
    await expect(page.getByRole('heading', { level: 1 })).toBeVisible()
    const { op, tag } = await reviewWriter(page)

    // From the rail (a drawer on a phone).
    if (width === 390) await page.getByRole('button', { name: /open navigation/i }).first().click()
    await page.getByRole('navigation', { name: 'Spaces' }).getByRole('link', { name: 'My space' }).click()
    await expect(page).toHaveURL(/\/s\/[0-9a-f-]+\/docs$/)
    await expect(page.getByRole('heading', { level: 1, name: 'My space' })).toBeVisible()
    await expect(page.getByText('Only you can open what’s here.')).toBeVisible()
    // It comes with a Notes page; nothing here offers a choice of who can see it.
    await expect(page.getByRole('link', { name: 'Notes' })).toBeVisible()
    await look(page, 'my-space')

    const mine = await op('space_personal_get', {})
    expect(page.url()).toContain(mine.id)
    await op('sheet_create', { projectId: mine.id, name: `Budget draft ${tag}`, cells: [{ cell: 'A1', input: 'Item' }, { cell: 'B1', input: '12' }] })
    await page.reload()
    await expect(page.getByRole('link', { name: `Budget draft ${tag}` })).toBeVisible()
    await page.getByRole('button', { name: `Actions for Budget draft ${tag}` }).click()
    await expect(page.getByRole('menuitem', { name: 'Move' })).toBeVisible()
    await expect(page.getByRole('menuitem', { name: 'Who can see it' })).toHaveCount(0)
    await page.keyboard.press('Escape')

    // Its own sidebar: named My space, with what a personal space holds.
    if (width === 1440) {
      const sidebar = page.getByRole('complementary', { name: 'My space navigation' })
      await expect(sidebar.getByRole('link', { name: 'Everything' })).toHaveAttribute('aria-current', 'page')
      await expect(sidebar.getByRole('link', { name: 'Artifacts' })).toBeVisible()
      await expect(sidebar.getByRole('link', { name: 'Overview' })).toHaveCount(0)
      await expect(page.getByRole('navigation', { name: 'Spaces' }).getByRole('link', { name: 'My space' })).toHaveAttribute('aria-current', 'page')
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
