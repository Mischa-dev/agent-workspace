import { expect, test } from '@playwright/test'

import { at } from './addresses'
import { storageStatePath } from './environment'
import { freshSpace } from './support/review'

test.use({ storageState: storageStatePath })

// Presses "Move up" a set time after the quote's id arrives from the server, from inside the page.
test('look: move up as the save lands', async ({ page }) => {
  test.setTimeout(15 * 60_000)
  await page.setViewportSize({ width: 1440, height: 900 })
  await page.goto('/')
  await expect(page.getByRole('heading', { level: 1 })).toBeVisible()
  const { op, projectId, tag } = await freshSpace(page, 'Writing')
  const cdp = await page.context().newCDPSession(page)
  const slow = Number(process.env.SLOW ?? 1)
  const waits = [-1, 0, 1, 2, 4, 8, 16, 32]
  for (let round = 0; round < waits.length * 3; round += 1) {
    const wait = waits[round % waits.length]
    const body = ['# Plan', 'Intro.', '## Goals', 'Ship.', '## Risks', 'Two vendors are late.', '## Costs', 'The budget holds.', 'More.'].join('\n\n')
    const made = await op('page_create', { projectId, title: `Look ${tag} ${round}`, body })
    await page.goto(at(`/projects/${projectId}/pages/${made.id}`))
    const doc = page.locator('.aw-live__doc[contenteditable="true"]')
    await expect(doc.getByRole('heading', { name: 'Goals' })).toBeVisible()
    if (slow > 1) await cdp.send('Emulation.setCPUThrottlingRate', { rate: slow })
    await doc.getByText('Two vendors are late.').click()
    await page.getByRole('button', { name: 'Block actions', exact: true }).click()
    const block = page.getByRole('menu', { name: 'Block' })
    await page.evaluate((wait) => {
      const w = window as unknown as { __done: string | null }
      w.__done = null
      const { editor } = document.querySelector('.aw-live__doc') as unknown as { editor: { on: (event: string, f: () => void) => void; state: { doc: { forEach: (f: (n: { type: { name: string }; attrs: { id?: string } }) => void) => void } } } }
      editor.on('transaction', () => {
        if (w.__done) return
        let named = false
        editor.state.doc.forEach((node) => {
          if (node.type.name === 'blockquote' && node.attrs.id) named = true
        })
        if (!named) return
        const press = () => {
          const item = [...document.querySelectorAll<HTMLElement>('[role="menuitem"]')].find((entry) => entry.textContent?.startsWith('Move up'))
          item?.click()
        }
        w.__done = document.querySelector('[role="menuitem"]') ? 'menu open' : 'menu shut'
        if (wait < 0) press()
        else window.setTimeout(press, wait)
      })
    }, wait)
    await block.getByRole('menuitemcheckbox', { name: 'Quote' }).click()
    await expect(doc.locator('blockquote', { hasText: 'Two vendors are late.' })).toBeVisible()
    await page.getByRole('button', { name: 'Block actions', exact: true }).click()
    await expect.poll(() => page.evaluate(() => (window as unknown as { __done: string | null }).__done), { timeout: 10_000 }).not.toBeNull()
    await page.waitForTimeout(500)
    const next = await doc.locator('blockquote + h2').first().textContent()
    const toast = await page.getByText('That part changed while its menu was open').count()
    const how = await page.evaluate(() => (window as unknown as { __done: string | null }).__done)
    console.log(`LOOK editor slow=${slow} wait=${wait} ${how} next=${next} toast=${toast}`)
    if (slow > 1) await cdp.send('Emulation.setCPUThrottlingRate', { rate: 1 })
    await expect(page.locator('.aw-live__save')).toHaveText('Saved', { timeout: 20_000 })
  }
})
