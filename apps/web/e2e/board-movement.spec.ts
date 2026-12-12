import { expect, test, type Page } from '@playwright/test'

import { spaceHref } from '../src/app/href'
import { storageStatePath } from './environment'
import { freshSpace, look } from './support/review'

test.use({ storageState: storageStatePath, reducedMotion: 'reduce', viewport: { width: 1440, height: 900 } })

/** One task, two known columns, no earlier moves or saved filters from the other input method. */
async function resetBoard(page: Page) {
  const { op, projectId } = await freshSpace(page, 'Reconciliation')
  const title = 'Compare the ledger with the November export'
  const task = await op('task_create', { projectId, status: 'Backlog', title })
  await page.goto(spaceHref(projectId, '/work-items?view=board', 'smoke-org'))
  const board = page.getByRole('region', { name: 'Task board' })
  const column = (name: string) => board.getByRole('region', { name, exact: true })
  const card = (name: string) => column(name).getByRole('listitem', { name: title })
  const original = card('Backlog')
  const moved = card('Ready')
  await expect(original).toBeVisible()
  await expect(moved).toHaveCount(0)
  const key = task.key ?? (await original.getAttribute('aria-label'))?.split(' ')[0]
  if (!key) throw new Error('The task has no key')
  const saves: number[] = []
  page.on('response', (response) => {
    if (response.request().method() === 'POST' && new URL(response.url()).pathname.endsWith('/ops/task_update')) {
      saves.push(response.status())
    }
  })
  const verify = async () => {
    await expect(moved).toBeVisible()
    await expect(original).toHaveCount(0)
    await expect.poll(() => saves).toEqual([200])
    await page.reload()
    await expect(moved).toBeVisible()
    await expect(original).toHaveCount(0)
  }
  return { board, key, original, moved, ready: column('Ready'), saves, verify }
}

test('keyboard pickup can be canceled, then dropped with focus on the moved card', async ({ page }) => {
  const { original, moved, key, saves, verify } = await resetBoard(page)
  await original.focus()
  await look(page, 'board')
  for (const finish of ['Escape', 'Space']) {
    await page.keyboard.press('Space')
    await expect(page.getByText(`Picked up ${key}. Arrow keys move it, Space drops it, Escape puts it back.`, { exact: true })).toBeAttached()
    await page.keyboard.press('ArrowRight')
    await expect(page.getByText('Ready, position 1.', { exact: true })).toBeAttached()
    await expect(moved).toBeFocused()
    await page.keyboard.press(finish)
    if (finish === 'Escape') {
      await expect(original).toBeFocused()
      await expect(moved).toHaveCount(0)
      expect(saves).toEqual([])
    }
  }
  await expect(moved).toBeFocused()
  await verify()
})

test('pointer drag from Backlog to an empty Ready column persists independently', async ({ page }) => {
  const { original, ready, verify } = await resetBoard(page)
  await original.dragTo(ready, { steps: 12 })
  await expect(page.getByRole('dialog')).toHaveCount(0)
  await verify()
})

test('a rejected drop restores the original card and its keyboard focus', async ({ page }) => {
  const { original, moved, key, saves } = await resetBoard(page)
  await page.route('**/ops/task_update', (route) => route.fulfill({
    status: 409, json: { outcome: 'conflict', code: 'version_conflict', message: 'The task changed.' },
  }))
  await original.focus()
  await page.keyboard.press('Space')
  await page.keyboard.press('ArrowRight')
  await expect(moved).toBeFocused()
  await page.keyboard.press('Space')
  await expect(page.getByText(`${key} went back: the move didn’t save.`, { exact: true })).toBeAttached()
  await expect(original).toBeFocused()
  await expect(moved).toHaveCount(0)
  expect(saves).toEqual([409])
})

test.describe('narrow touch board', () => {
  test.use({ viewport: { width: 390, height: 844 }, isMobile: true, hasTouch: true })

  test('a long press moves a card to the next column without opening it', async ({ page }) => {
    const { board, original, ready, verify } = await resetBoard(page)
    // Playwright's touchscreen.tap cannot hold a contact. Drive Chromium's
    // touch input so a browser scroll can still cancel the pointer stream.
    const input = await page.context().newCDPSession(page)
    const start = await original.locator('.aw-tcard__key').boundingBox()
    const target = await ready.boundingBox()
    if (!start || !target) throw new Error('The card and its destination must be visible')
    const point = { x: start.x + start.width / 2, y: start.y + start.height / 2 }
    // Stay just inside the empty column, clear of the board's auto-scroll edge.
    const end = { x: target.x + 16, y: target.y + target.height / 2 }
    try {
      await input.send('Input.dispatchTouchEvent', { type: 'touchStart', touchPoints: [point] })
      await expect(board).toHaveClass(/is-dragging/)
      await input.send('Input.dispatchTouchEvent', { type: 'touchMove', touchPoints: [end] })
      await expect(ready).toHaveClass(/is-target/)
      await input.send('Input.dispatchTouchEvent', { type: 'touchEnd', touchPoints: [] })
      await expect(page.getByRole('dialog')).toHaveCount(0)
      await verify()
    } finally {
      await input.detach()
    }
  })

  test('the column chooser follows horizontal scrolling and keeps the task untouched', async ({ page }) => {
    const { board, original, ready, saves } = await resetBoard(page)
    const picker = page.getByRole('combobox', { name: 'Column', exact: true })
    await look(page, 'board')
    const before = await board.evaluate((node) => node.getBoundingClientRect().top)
    await expect(picker).toHaveCount(1)
    await expect(board.locator('[data-board-column]').first().locator('option:checked')).toHaveText('Backlog (1)')
    expect((await picker.boundingBox())?.height).toBeGreaterThanOrEqual(44)
    await picker.focus()
    await page.keyboard.press('ArrowDown')
    await expect(picker).toBeFocused()
    await expect(picker.locator('option:checked')).toHaveText('Ready (0)')
    await expect(picker).toBeInViewport({ ratio: 1 })
    await expect(ready).toBeInViewport({ ratio: 0.8 })
    expect(await board.evaluate((node) => node.getBoundingClientRect().top)).toBeCloseTo(before, 0)
    await page.keyboard.press('ArrowUp')
    await expect(picker.locator('option:checked')).toHaveText('Backlog (1)')
    await expect(picker).toBeFocused()
    await picker.selectOption({ label: 'Ready (0)' })
    await expect(ready).toBeInViewport({ ratio: 0.8 })
    await board.evaluate((node) => { node.scrollLeft = 0 })
    await expect(picker.locator('option:checked')).toHaveText('Backlog (1)')
    await expect(original).toBeInViewport({ ratio: 0.8 })
    const box = await original.getByRole('checkbox').boundingBox()
    expect(box?.width).toBeGreaterThanOrEqual(44)
    expect(box?.height).toBeGreaterThanOrEqual(44)
    // At this width two columns fit. The last one hits the scroll limit
    // before its left edge can reach the start of the board.
    await page.setViewportSize({ width: 620, height: 844 })
    const last = board.locator('[data-board-column]').last()
    const lastKey = await last.getAttribute('data-board-column')
    if (!lastKey) throw new Error('The final board column is missing')
    await picker.selectOption(lastKey)
    await expect(last).toBeInViewport({ ratio: 0.95 })
    await expect(picker).toHaveValue(lastKey)
    await board.evaluate((node) => { node.scrollLeft = 0 })
    await expect(picker.locator('option:checked')).toHaveText('Backlog (1)')
    // Rotate with the view sheet open. The same control should now have
    // focus in the toolbar, with the first three columns in reach.
    const options = page.getByRole('button', { name: 'View options' })
    await options.tap()
    const sheet = page.getByRole('dialog', { name: 'View options' })
    const lanes = page.getByRole('combobox', { name: 'Swimlanes' })
    await expect(sheet).toBeVisible()
    await lanes.focus()
    await page.setViewportSize({ width: 768, height: 1024 })
    await expect(sheet).toHaveCount(0)
    await expect(lanes).toBeFocused()
    await expect(picker).toHaveCount(0)
    const add = board.locator('[data-board-column]').nth(2).getByRole('button', { name: /Add a task to/ })
    await expect(add).toBeInViewport({ ratio: 1 })
    expect((await add.boundingBox())?.height).toBeGreaterThanOrEqual(44)
    await page.setViewportSize({ width: 390, height: 844 })
    await expect(options).toBeFocused()
    expect(saves).toEqual([])
  })
})
