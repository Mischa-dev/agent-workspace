import { expect, test } from '@playwright/test'

import { at } from './addresses'
import { storageStatePath } from './environment'
import { freshSpace, look } from './support/review'

test.use({ storageState: storageStatePath, reducedMotion: 'reduce' })

// AWD-348: one search, with real results as you type.
test('the quick search window finds a chat, a task and a page by the start of a word, and opens the one you pick', async ({ page }) => {
  const { op, projectId, tag } = await freshSpace(page, 'Finding')
  const word = `Lantern${tag}`
  await op('channel_create', { projectId, name: `${word.toLowerCase()}-room` })
  await op('task_create', { projectId, title: `Order the ${word} parts` })
  await op('page_create', { projectId, title: 'Shipping notes', body: `The ${word} goes out on Friday.` })

  await page.goto(at('/home'))
  await expect(page.getByRole('heading', { level: 1 })).toBeVisible()
  await page.keyboard.press('ControlOrMeta+k')
  const commands = page.getByRole('dialog', { name: 'Command menu' })
  await commands.getByRole('combobox').fill(word.slice(0, -1))
  const results = commands.getByRole('group', { name: 'Results' })
  await expect(results.getByRole('option', { name: new RegExp(`${word}-room`, 'i') })).toBeVisible()
  await expect(results.getByRole('option', { name: new RegExp(`Order the ${word} parts`) })).toBeVisible()
  // Found by what it says, with the words that match.
  const notes = results.getByRole('option', { name: /Shipping notes/ })
  await expect(notes).toHaveCount(1)
  await expect(notes.locator('mark')).toHaveText(word)
  await look(page, 'quick-search')
  await notes.click()
  await expect(page.getByRole('heading', { name: 'Shipping notes', exact: true })).toBeVisible()
})

test('the search page searches as you type', async ({ page }) => {
  const { op, projectId, tag } = await freshSpace(page, 'Typing')
  await op('page_create', { projectId, title: `Harbour${tag} plan`, body: 'Cranes first.' })
  await page.goto(at('/search'))
  await page.locator('#search-query').pressSequentially(`harbour${tag}`)
  await expect(page.getByRole('list', { name: 'Results' }).getByRole('link', { name: `Harbour${tag} plan` })).toBeVisible()
  await expect(page).toHaveURL(new RegExp(`q=harbour${tag}`))
})

test('the quick search window switches the look, and gives the last one back', async ({ page }) => {
  // The account's own look stays as it is for the other tests.
  await page.route('**/api/v1/account/appearance', (route) =>
    route.fulfill({ json: route.request().method() === 'GET' ? { appearance: null, version: 0 } : { version: 1 } }),
  )
  await page.route('**/api/v1/start?*', (route) => route.abort())
  await page.goto(at('/home'))
  await expect(page.getByRole('heading', { level: 1 })).toBeVisible()
  const html = page.locator('html')
  await expect(html).toHaveAttribute('data-theme', 'quiet')
  await page.keyboard.press('ControlOrMeta+k')
  const commands = page.getByRole('dialog', { name: 'Command menu' })
  await commands.getByRole('combobox').fill('studio')
  await commands.getByRole('option', { name: /Switch to Studio/ }).click()
  await expect(html).toHaveAttribute('data-theme', 'studio')
  await page.getByRole('button', { name: 'Undo' }).click()
  await expect(html).toHaveAttribute('data-theme', 'quiet')
})
