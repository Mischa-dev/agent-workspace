import { expect, test } from '@playwright/test'

import { spaceHref } from '../src/app/href'
import { at } from './addresses'
import { storageStatePath } from './environment'
import { freshSpace } from './support/review'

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
