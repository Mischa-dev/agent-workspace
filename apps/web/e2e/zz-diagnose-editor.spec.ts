import { expect, test } from '@playwright/test'

import { at } from './addresses'
import { storageStatePath } from './environment'
import { freshSpace } from './support/review'

test.use({ storageState: storageStatePath })

test('look: quote, then move up, with the menu open for a while', async ({ page }) => {
  test.setTimeout(15 * 60_000)
  await page.setViewportSize({ width: 1440, height: 900 })
  await page.goto('/')
  await expect(page.getByRole('heading', { level: 1 })).toBeVisible()
  const { op, projectId, tag } = await freshSpace(page, 'Writing')
  const cdp = await page.context().newCDPSession(page)
  const slow = Number(process.env.SLOW ?? 1)
  const waits = [0, 0, 0, 0, 0, 100, 200, 250, 300, 325, 350, 375, 400, 425, 450, 475, 500, 525, 550, 600, 700, 900]
  for (let round = 0; round < waits.length * 2; round += 1) {
    const wait = waits[round % waits.length]
    const body = ['# Plan', 'Intro.', '## Goals', 'Ship.', '## Risks', 'Two vendors are late.', '## Costs', 'The budget holds.', 'More.'].join('\n\n')
    const made = await op('page_create', { projectId, title: `Look ${tag} ${round}`, body })
    await page.goto(at(`/projects/${projectId}/pages/${made.id}`))
    const doc = page.locator('.aw-live__doc[contenteditable="true"]')
    await expect(doc.getByRole('heading', { name: 'Goals' })).toBeVisible()
    if (slow > 1) await cdp.send('Emulation.setCPUThrottlingRate', { rate: slow })
    await page.evaluate(() => {
      const w = window as unknown as { __log: string[]; __at: number }
      w.__log = []
      w.__at = performance.now()
      const say = (text: string) => w.__log.push(`${Math.round(performance.now() - w.__at)} ${text}`)
      const { editor } = document.querySelector('.aw-live__doc') as unknown as { editor: { on: (event: string, f: (e: unknown) => void) => void; state: { doc: { forEach: (f: (n: { type: { name: string }; attrs: { id?: string } }) => void) => void }; selection: { from: number; to: number } } } }
      editor.on('transaction', () => {
        const blocks: string[] = []
        editor.state.doc.forEach((node) => blocks.push(`${node.type.name[0]}:${node.attrs.id ?? '-'}`))
        say(`tr ${editor.state.selection.from}-${editor.state.selection.to} ${blocks.slice(4, 7).join(' ')}`)
      })
      document.addEventListener('click', (event) => say(`click ${(event.target as HTMLElement).textContent?.slice(0, 20)}`), true)
    })
    await doc.getByText('Two vendors are late.').click()
    await page.getByRole('button', { name: 'Block actions', exact: true }).click()
    const block = page.getByRole('menu', { name: 'Block' })
    await block.getByRole('menuitemcheckbox', { name: 'Quote' }).click()
    await expect(doc.locator('blockquote', { hasText: 'Two vendors are late.' })).toBeVisible()
    await page.getByRole('button', { name: 'Block actions', exact: true }).click()
    if (wait) await page.waitForTimeout(wait)
    await block.getByRole('menuitem', { name: 'Move up' }).click()
    await page.waitForTimeout(400)
    const next = await doc.locator('blockquote + h2').first().textContent()
    const toast = await page.getByText('That part changed while its menu was open').count()
    const log = await page.evaluate(() => (window as unknown as { __log: string[] }).__log)
    console.log(`LOOK editor slow=${slow} wait=${wait} next=${next} toast=${toast}`)
    if (next !== 'Risks') console.log(`LOOK-DETAIL\n  ${log.join('\n  ')}`)
    if (slow > 1) await cdp.send('Emulation.setCPUThrottlingRate', { rate: 1 })
    await expect(page.locator('.aw-live__save')).toHaveText('Saved', { timeout: 20_000 })
  }
})
