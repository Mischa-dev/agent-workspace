import { expect, test } from '@playwright/test'

import { spaceHref } from '../src/app/href'
import { at } from './addresses'
import { storageStatePath, webOrigin } from './environment'
import { freshSpace, look, reviewSpace } from './support/review'

test.use({ storageState: storageStatePath, reducedMotion: 'reduce' })

test('the command menu leaves composition alone and returns focus to the search field', async ({ page }) => {
  await page.goto(at('/search'))
  const search = page.locator('#search-query')
  await search.fill('handoff')
  await search.press('ControlOrMeta+k')
  const commands = page.getByRole('dialog', { name: 'Command menu' })
  const input = commands.getByRole('combobox')
  await expect(input).toBeFocused()
  await expect(commands.getByRole('option').first()).toBeInViewport()
  for (const key of ['Enter', 'Escape']) {
    await input.dispatchEvent('keydown', { key, isComposing: true })
    await expect(input).toBeFocused()
  }
  await input.press('Escape')
  await expect(commands).toHaveCount(0)
  await expect(search).toBeFocused()
  await expect(search).toHaveValue('handoff')
})

test('reach a page with the keyboard from its list and from search, then return to the query', async ({ page }) => {
  const { projectId, op, tag } = await freshSpace(page, 'Reading')
  const term = `Handoff${tag}`
  const title = `${term} for the import team`
  const created = await op('page_create', { projectId, title, body: 'Compare totals in the two exports before changing the schedule.' })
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
  // Reach the editor in one Tab, even with a long row of formatting tools.
  const bar = page.getByRole('toolbar', { name: 'Formatting' })
  const editor = page.locator('.aw-live__doc')
  const heading = bar.getByRole('button', { name: 'Heading 1' })
  await heading.focus()
  await page.keyboard.press('End')
  const last = bar.locator('button:enabled').last()
  await expect(last).toBeFocused()
  await expect(last).toBeInViewport({ ratio: 1 })
  await page.keyboard.press('Tab')
  await expect(editor).toBeFocused()
  await page.keyboard.press('Shift+Tab')
  await expect(last).toBeFocused()
  // Past the last tool, the arrow comes round to the first.
  await page.keyboard.press('ArrowRight')
  await expect(bar.locator('button:enabled').first()).toBeFocused()

  await page.goto(at('/search'))
  const search = page.locator('#search-query')
  await search.fill(term)
  await search.press('Enter')
  // Its Pages collection record can match the same words. The one result
  // should take us to the page itself, regardless of how the two ranked.
  const result = page.getByRole('list', { name: 'Results' }).getByRole('link', { name: title, exact: true })
  await expect(result).toHaveCount(1)
  await expect(result).toHaveAttribute('href', new RegExp(`/pages/${created.id}$`))
  await expect(result).toBeVisible()
  await search.press('ArrowDown')
  await expect(result).toBeFocused()
  await page.keyboard.press('Escape')
  await expect(search).toBeFocused()
  await expect(search).toHaveValue(term)
})

test.describe('search on a phone', () => {
  test.use({ hasTouch: true, isMobile: true, viewport: { width: 320, height: 640 } })

  test('filter, remove with the keyboard and recover from a long mistyped filter', async ({ page }) => {
    await page.goto(at('/search?q=ledger'))
    const query = page.locator('#search-query')
    const filter = page.getByRole('button', { name: 'Filter', exact: true })
    await filter.tap()
    await page.getByRole('menuitemcheckbox', { name: 'Has a link' }).tap()
    await expect(query).toHaveValue('ledger has:link')
    await expect(filter).toBeFocused()
    const remove = page.getByRole('button', { name: 'Remove filter: Has a link' })
    await expect(remove).toBeInViewport({ ratio: 1 })
    expect((await remove.boundingBox())?.height).toBeGreaterThanOrEqual(44)
    await remove.press('Enter')
    await expect(query).toBeFocused()
    await expect(query).toHaveValue('ledger')

    const invalid = `has:${'x'.repeat(130)}`
    await query.fill(`ledger ${invalid}`)
    await query.press('Enter')
    const correct = page.getByRole('button', { name: `Remove filter: ${invalid}` })
    await expect(correct).toBeInViewport({ ratio: 1 })
    expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(320)
    await correct.tap()
    await expect(query).toHaveValue('ledger')

    await query.fill('has:link')
    await query.press('Enter')
    await filter.press('Enter')
    await page.getByRole('menuitemcheckbox', { name: 'Has a link', checked: true }).press('Enter')
    await expect(query).toHaveValue('')
    await expect(query).toBeFocused()
    await query.fill('ledger')
    await query.press('Enter')
    await page.setViewportSize({ width: 1440, height: 900 })
    await expect(page.getByRole('button', { name: 'Has a link', exact: true })).toBeVisible()
  })
})

test('Escape first clears settings search, then closes the phone list and restores its trigger', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 })
  await page.goto('/settings/account/appearance')
  // The sample link in the miniature workspace must stay out of the tab order.
  const sample = page.locator('.aw-themepreview')
  const preview = page.locator('.aw-appearance__preview summary')
  await expect(sample).toHaveJSProperty('inert', true)
  await expect(sample).toBeHidden()
  await expect(page.getByRole('radio', { name: /^Quiet/ })).toBeInViewport()
  await page.setViewportSize({ width: 320, height: 640 })
  await preview.press('Enter')
  await expect(sample).toBeVisible()
  expect(await sample.evaluate((el) => el.scrollWidth - el.clientWidth)).toBeLessThanOrEqual(1)
  await preview.press('Enter')
  await page.setViewportSize({ width: 390, height: 844 })
  const picker = page.locator('.aw-settings__toggle')
  await picker.press('Enter')
  const search = page.getByRole('searchbox', { name: 'Search settings' })
  await search.fill('profile')
  for (const key of ['Enter', 'ArrowDown', 'Escape']) {
    await search.dispatchEvent('keydown', { key, isComposing: true })
    await expect(search).toBeFocused()
    await expect(search).toHaveValue('profile')
  }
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

  test('long channel pages scroll below their tabs and return to the same message and draft', async ({ page }) => {
    const { op, projectId } = await freshSpace(page, 'Channel pages')
    const { id } = await op('channel_create', { projectId, name: 'closing-notes', autoJoin: true })
    const body = Array.from({ length: 24 }, (_, i) => `Batch ${i + 1}. Reconcile the credits before posting the totals to the ledger.`).join('\n\n')
    for (const place of ['North', 'East', 'South', 'West']) {
      const title = `Reconciliation instructions for the ${place} distribution center`
      const doc = await op('page_create', { projectId, title, body })
      await op('conversation_tab_set', { conversationId: id, page: doc.id })
    }
    const line = (i: number) => `Shipment ${i} received. All the invoices in this batch match the delivery records.`
    for (let i = 1; i <= 18; i++) await op('message_send', { conversationId: id, text: line(i) })
    await page.setViewportSize({ width: 320, height: 640 })
    await page.goto(spaceHref(projectId, `/channels/${id}`, 'smoke-org'))
    const tabs = page.getByRole('navigation', { name: 'Tabs in #closing-notes' })
    const messages = tabs.getByRole('button', { name: 'Messages', exact: true })
    const log = page.getByRole('log', { name: /Messages in/ })
    const marker = log.getByText(line(6), { exact: true })
    const composer = page.getByRole('combobox', { name: 'Message #closing-notes' })
    const draft = 'Please check the export before closing.'
    await expect(log.getByText(line(18), { exact: true })).toBeInViewport()
    await expect(page.getByRole('heading', { name: 'closing-notes', exact: true })).toHaveCount(1)
    await composer.fill(draft)
    await marker.evaluate((node) => node.scrollIntoView({ block: 'center' }))
    await expect(marker).toBeInViewport()
    const top = () => marker.evaluate((node) => node.getBoundingClientRect().top)
    const y = await top()
    const choices = tabs.getByRole('button', { name: /^Reconciliation/ })
    await expect(choices).toHaveCount(4)
    const chosen = choices.last()
    const title = await chosen.innerText()
    await chosen.tap()
    const document = page.getByRole('region', { name: 'Channel page' })
    await expect(document.getByRole('heading', { level: 2, name: title })).toBeVisible()
    await expect(page.locator('#workspace-heading')).toHaveCount(1)
    await expect(chosen).toHaveAttribute('aria-current', 'page')
    await expect(tabs.getByRole('button', { name: 'Add a page tab' })).toBeInViewport({ ratio: 1 })
    expect((await chosen.boundingBox())?.height).toBeGreaterThanOrEqual(44)
    expect((await tabs.boundingBox())?.height).toBeLessThan(60)
    await look(page, 'channel-tabs')
    await document.press('End')
    await expect.poll(() => document.evaluate((node) => node.scrollTop)).toBeGreaterThan(0)
    for (const [width, height] of [[768, 1024], [320, 640]]) {
      await page.setViewportSize({ width, height })
      await expect(chosen).toBeInViewport({ ratio: 0.95 })
      await expect(messages).toBeInViewport({ ratio: 1 })
    }
    await messages.tap()
    await expect(composer).toHaveValue(draft)
    await expect.poll(async () => Math.abs((await top()) - y)).toBeLessThan(3)
  })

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
    const kinds = page.getByRole('button', { name: 'All kinds', exact: true })
    await kinds.press('Enter')
    const menu = page.getByRole('menu', { name: 'Notification kind' })
    await expect(menu.getByRole('menuitemcheckbox', { name: 'All', exact: true })).toBeFocused()
    await page.keyboard.press('Escape')
    await expect(menu).toBeHidden()
    await expect(kinds).toBeFocused()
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
    const send = decision.getByRole('button', { name: 'Send', exact: true })
    await decision.getByRole('button', { name: 'Add a note…' }).tap()
    await expect(box).toBeFocused()
    await page.setViewportSize({ width: 390, height: 482 })
    await box.fill(note)
    await expect(box).toBeInViewport({ ratio: 1 })
    await expect(send).toBeInViewport({ ratio: 1 })
    await box.press('Tab')
    await expect(send).toBeFocused()
    await expect(page.getByRole('navigation', { name: 'Main' })).toBeHidden()
    await expect(send).toBeInViewport({ ratio: 1 })
    await look(page, 'approval-note')
    await page.setViewportSize({ width: 390, height: 844 })
    await expect(page.getByRole('navigation', { name: 'Main' })).toBeInViewport()
    await page.keyboard.press('a')
    await expect(decision.getByText(`Answered: Approve: ${note}`)).toBeVisible()
    await expect(decision.getByRole('status')).toBeFocused()
    await expect(approve).toHaveCount(0)
    await expect.poll(async () => (await op('request_get', { requestId })).request.answer).toMatchObject({ optionId: 'approve', text: note })
  })
})

test.describe('task list with a hardware keyboard and touch controls', () => {
  test.use({ viewport: { width: 320, height: 640 }, isMobile: true, hasTouch: true })

  test('leave an inline addition without losing focus or interrupting composition', async ({ page }) => {
    const { op, projectId } = await freshSpace(page, 'Additions')
    const { workItemId } = await op('task_create', { projectId, title: 'Prepare the import' })
    await page.goto(spaceHref(projectId, `/tasks/${workItemId}`, 'smoke-org'))
    const add = page.getByRole('group', { name: 'Add to this task' })
    const trigger = add.getByRole('button', { name: 'Add a subtask' })
    await trigger.tap()
    const subtask = page.getByRole('textbox', { name: 'New subtask' })
    await expect(subtask).toBeFocused()
    await subtask.fill('Check the dates')
    await subtask.dispatchEvent('keydown', { key: 'Escape', isComposing: true })
    await expect(subtask).toHaveValue('Check the dates')
    await subtask.press('Escape')
    await expect(trigger).toBeFocused()

    const link = add.getByRole('button', { name: 'Add a link' })
    await link.press('Enter')
    const links = page.getByRole('region', { name: 'Links', exact: true })
    await expect(links.getByRole('status')).toContainText(/No .* to link\./)
    const done = links.getByRole('button', { name: 'Done' })
    await expect(done).toBeFocused()
    await done.tap()
    await expect(link).toBeFocused()
  })

  test('the last formatting tool and Save stay visible in a narrow task', async ({ page }) => {
    const { op, projectId } = await freshSpace(page, 'Description')
    const { workItemId } = await op('task_create', { projectId, title: 'Compare the exports', description: 'Keep the older export.' })
    await page.goto(spaceHref(projectId, `/tasks/${workItemId}`, 'smoke-org'))
    const edit = page.getByRole('button', { name: 'Edit description' })
    await edit.tap()
    const text = page.getByRole('textbox', { name: 'Description', exact: true })
    await expect(text).toBeFocused()
    await text.press('Tab')
    const bar = page.getByRole('toolbar', { name: 'Formatting' })
    await expect(bar.getByRole('button', { name: 'Bold' })).toBeFocused()
    await page.keyboard.press('End')
    const quote = bar.getByRole('button', { name: 'Quote' })
    await expect(quote).toBeFocused()
    await expect(quote).toBeInViewport({ ratio: 1 })
    expect((await quote.boundingBox())?.width).toBeGreaterThanOrEqual(44)
    // ResizeObserver delivery failures fire a window error even when the
    // next layout happens to leave the button in the right place.
    const errors = await page.evaluateHandle(() => {
      const messages: string[] = []
      window.addEventListener('error', (event) => messages.push(event.message))
      return messages
    })
    await page.setViewportSize({ width: 768, height: 1024 })
    await expect(quote).toBeFocused()
    await expect(bar.getByRole('button', { name: 'Bold' })).toBeInViewport({ ratio: 1 })
    await expect(quote).toBeInViewport({ ratio: 1 })
    await page.setViewportSize({ width: 320, height: 640 })
    await expect(quote).toBeFocused()
    await expect(quote).toBeInViewport({ ratio: 1 })
    await expect(page.getByRole('button', { name: 'Save', exact: true })).toBeInViewport({ ratio: 1 })
    await page.keyboard.press('Tab')
    const cancel = page.getByRole('button', { name: 'Cancel', exact: true })
    await expect(cancel).toBeFocused()
    await cancel.press('Enter')
    await expect(edit).toBeFocused()
    expect(await errors.jsonValue()).toEqual([])
  })

  test('Save stays in view when a formatting tool is tapped under a long description', async ({ page }) => {
    const { op, projectId } = await freshSpace(page, 'Tapping')
    const description = Array.from({ length: 18 }, (_, index) => `Paragraph ${index + 1}: keep the older export until both files have been compared.`).join('\n\n')
    const { workItemId } = await op('task_create', { projectId, title: 'Compare the long exports', description })
    for (const width of [320, 390]) {
      await page.setViewportSize({ width, height: 844 })
      await page.goto(spaceHref(projectId, `/tasks/${workItemId}`, 'smoke-org'))
      await page.getByRole('button', { name: 'Edit description' }).tap()
      const text = page.getByRole('textbox', { name: 'Description', exact: true })
      await expect(text).toBeFocused()
      const save = page.getByRole('button', { name: 'Save', exact: true })
      for (const tool of await page.getByRole('toolbar', { name: 'Formatting' }).getByRole('button').all()) {
        const before = await text.inputValue()
        // Only the tools are on screen, with Save still under the tab bar.
        await tool.evaluate((element) => element.scrollIntoView({ block: 'end' }))
        await tool.tap()
        await expect(text).not.toHaveValue(before)
        await expect(text).toBeFocused()
        await expect(save).toBeInViewport({ ratio: 1 })
        // In the viewport isn't enough: the tab bar must not be over it.
        expect(
          await save.evaluate((element) => {
            const { bottom, left, width } = element.getBoundingClientRect()
            return element.contains(document.elementFromPoint(left + width / 2, bottom - 2))
          }),
        ).toBe(true)
      }
      await page.getByRole('button', { name: 'Cancel', exact: true }).tap()
      await expect(text).toHaveCount(0)
    }
  })

  test('a wrapping title and checklist keep their place when editing a compact task', async ({ page }) => {
    const { op, projectId } = await freshSpace(page, 'Handoff')
    const title = 'Reconcile the credits in each regional ledger before releasing the November invoice summary to the import team'
    const first = 'Replay the November export twice'
    const second = 'Keep one row per invoice number'
    const { workItemId } = await op('task_create', { projectId, title, acceptanceCriteria: [first, second] })
    await page.setViewportSize({ width: 768, height: 1024 })
    await page.goto(spaceHref(projectId, `/tasks/${workItemId}`, 'smoke-org'))
    const heading = page.getByRole('textbox', { name: 'Title', exact: true })
    await expect(heading).toHaveValue(title)
    const height = () => heading.evaluate((node) => node.clientHeight)
    const wide = await height()
    await page.setViewportSize({ width: 320, height: 640 })
    await expect.poll(height).toBeGreaterThan(wide)
    await expect.poll(() => heading.evaluate((node) => node.scrollHeight - node.clientHeight)).toBeLessThanOrEqual(1)

    const fields = page.getByRole('group', { name: 'Task details' })
    const more = fields.getByRole('button', { name: /^More fields: .*priority/ })
    const priority = fields.getByRole('button', { name: /^Priority:/ })
    await expect(priority).toHaveCount(0)
    await expect(fields.getByRole('button', { name: /^Status:/ })).toBeVisible()
    await more.press('Enter')
    await expect(priority).toBeFocused()

    const list = page.getByRole('region', { name: /Acceptance criteria/ })
    const actions = list.getByRole('button', { name: `Actions for ${first}` })
    const menu = page.getByRole('menu', { name: 'Criterion actions' })
    await actions.tap()
    await expect(menu.getByRole('menuitem', { name: 'Move up' })).toBeDisabled()
    await menu.getByRole('menuitem', { name: 'Edit' }).tap()
    const editor = list.getByRole('textbox', { name: 'Criterion text' })
    await expect(editor).toBeFocused()
    await editor.fill('Discard this draft')
    await editor.dispatchEvent('keydown', { key: 'Escape', isComposing: true })
    await expect(editor).toBeFocused()
    await editor.press('Escape')
    await expect(actions).toBeFocused()
    await actions.press('Enter')
    await menu.getByRole('menuitem', { name: 'Move down' }).press('Enter')
    await expect(list.getByRole('listitem').first()).toContainText(second)
    await expect(actions).toBeFocused()
    await page.reload()
    await expect(list.getByRole('listitem').last()).toContainText(first)
  })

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
    // The redundant title band on a phone stays in the accessible grid.
    const header = grid.getByRole('columnheader', { name: 'Title', exact: true })
    await expect(header).toHaveCount(1)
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
    await page.setViewportSize({ width: 1440, height: 900 })
    await expect(header).toBeInViewport()
    await expect(first).toBeFocused()
  })
})
