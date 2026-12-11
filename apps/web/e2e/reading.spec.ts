import { expect, test } from '@playwright/test'

import { spaceHref } from '../src/app/href'
import { at } from './addresses'
import { storageStatePath, webOrigin } from './environment'
import { freshSpace, look, reviewSpace } from './support/review'

test.use({ storageState: storageStatePath, reducedMotion: 'reduce' })

test('reach a page with the keyboard from its list and from search, then return to the query', async ({ page }) => {
  const { projectId, op, tag } = await freshSpace(page, 'Reading')
  const term = `Handoff${tag}`
  const title = `${term} for the import team`
  await op('page_create', { projectId, title, body: 'Compare totals in the two exports before changing the schedule.' })
  await page.goto(spaceHref(projectId, '/pages', 'smoke-org'))
  const list = page.getByRole('list', { name: 'Pages', exact: true })
  const documentLink = list.getByRole('link', { name: title })
  await expect(documentLink).toBeVisible()
  const rows = list.locator('.aw-row__link')
  const total = await rows.count()
  for (let step = 0; step < total; step++) {
    await page.keyboard.press('j')
    if (await documentLink.evaluate((node) => node === document.activeElement)) break
  }
  await expect(documentLink).toBeFocused()
  await page.keyboard.press('Enter')
  await expect(page.getByRole('heading', { name: title, exact: true })).toBeVisible()

  await page.goto(at('/search'))
  const search = page.locator('#search-query')
  await search.fill(term)
  await search.press('Enter')
  const result = page.getByRole('list', { name: 'Results' }).getByRole('link', { name: title })
  await expect(result).toBeVisible()
  await search.press('ArrowDown')
  await expect(result).toBeFocused()
  await page.keyboard.press('Escape')
  await expect(search).toBeFocused()
  await expect(search).toHaveValue(term)
})

test('Escape first clears settings search, then closes the phone list and restores its trigger', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 })
  await page.goto('/settings/account/appearance')
  const picker = page.locator('.aw-settings__toggle')
  await picker.press('Enter')
  const search = page.getByRole('searchbox', { name: 'Search settings' })
  await search.fill('profile')
  await search.press('ArrowDown')
  await expect(page.getByRole('list', { name: 'Matching settings' }).getByRole('link').first()).toBeFocused()
  await page.keyboard.press('Escape')
  await expect(search).toBeFocused()
  await expect(search).toHaveValue('')
  await page.keyboard.press('Escape')
  await expect(picker).toBeFocused()
  await expect(picker).toHaveAttribute('aria-expanded', 'false')
})

test.describe('phone preview', () => {
  test.use({ viewport: { width: 390, height: 844 }, isMobile: true, hasTouch: true })

  test('a hidden approval opens for review first and the visible action sends the note', async ({ page, playwright }) => {
    const bare = await playwright.request.newContext({ baseURL: webOrigin, storageState: { cookies: [], origins: [] } })
    const { agent, op, projectId, tag, workspace } = await reviewSpace(page, bare)
    const me = ((await (await page.request.get('/api/v1/auth/session')).json()) as { user: { actorId: string } }).user.actorId
    const title = `Accept ledger totals ${tag}?`
    const raised = await agent.call('request_create', {
      spaceId: projectId, title, kind: 'approval', detail: 'All four regions match.',
      audience: { accounts: [me] },
      options: [{ id: 'approve', label: 'Approve', style: 'approve' }, { id: 'deny', label: 'Decline', style: 'deny' }],
      allowText: true,
    }, workspace).finally(() => bare.dispose())
    expect(raised.outcome, raised.message).toBe('ok')
    const requestId = (raised.value as { id: string }).id
    await page.goto(at('/inbox'))
    const row = page.locator('.aw-inbox__row-main').filter({ hasText: title })
    await expect(row).toHaveAccessibleName(/Unread:/)
    await row.tap()
    const preview = page.getByRole('complementary', { name: 'Preview' })
    const decision = preview.getByRole('region', { name: title })
    const approve = decision.getByRole('button', { name: 'Approve' })
    await expect(approve).toBeEnabled()
    await expect(decision.getByText('All four regions match.')).toBeVisible()
    await expect(preview.getByText(title, { exact: true })).toHaveCount(1)
    await look(page, 'inbox-approval')
    await preview.getByRole('button', { name: 'Inbox', exact: true }).tap()
    await expect(row).toBeFocused()
    await expect(row).not.toHaveAccessibleName(/Unread:/)
    await page.keyboard.press('a')
    await expect(approve).toBeVisible()
    expect((await op('request_get', { requestId })).request.status).toBe('open')
    const note = 'Keep both exports for the handoff.'
    const box = decision.getByRole('textbox', { name: 'Or answer in your own words' })
    await box.fill(note)
    await box.press('Tab')
    await page.keyboard.press('a')
    await expect(decision.getByText(`Answered: Approve: ${note}`)).toBeVisible()
    await expect(approve).toHaveCount(0)
    await expect.poll(async () => (await op('request_get', { requestId })).request.answer).toMatchObject({ optionId: 'approve', text: note })
  })
})

test.describe('task list with a hardware keyboard and touch controls', () => {
  test.use({ viewport: { width: 320, height: 640 }, isMobile: true, hasTouch: true })

  test('End and Home reach the loaded edges beyond the visible rows and sticky headers', async ({ page }) => {
    const { op, projectId } = await freshSpace(page, 'Rollover')
    const tasks = Array.from({ length: 40 }, (_, index) => ({
      title: `Reconcile invoice batch ${index + 1} against the corresponding ledger export`,
      status: 'Backlog',
    }))
    await op('task_create_many', { projectId, tasks })
    await page.goto(spaceHref(projectId, '/work-items?view=list', 'smoke-org'))
    const grid = page.getByRole('grid', { name: 'Tasks' })
    await expect(grid).toHaveAttribute('aria-rowcount', String(tasks.length + 1))
    const first = grid.locator('[data-row-key][aria-rowindex="2"]')
    const last = grid.locator(`[data-row-key][aria-rowindex="${tasks.length + 1}"]`)
    await expect(last).toHaveCount(0)
    await expect(first.getByRole('button', { name: /Priority of/ })).toHaveCount(0)
    await expect(first.getByRole('button', { name: /Status of/ })).toBeVisible()
    await look(page, 'tasks')
    await first.focus()
    for (const [key, target] of [['End', last], ['Home', first]] as const) {
      await page.keyboard.press(key)
      await expect(target).toBeFocused()
      await expect(target).toBeInViewport({ ratio: 0.98 })
      await expect.poll(() => target.evaluate((node) => {
        const box = node.getBoundingClientRect()
        return [box.top + 2, box.bottom - 2].every((y) => node.contains(document.elementFromPoint(box.left + box.width / 2, y)))
      })).toBe(true)
      await expect(page.getByRole('dialog')).toHaveCount(0)
    }
    await page.setViewportSize({ width: 390, height: 844 })
    await expect(first.getByRole('button', { name: /Priority of/ })).toBeVisible()
    await expect(first).toBeFocused()
    await look(page, 'tasks')
  })
})
