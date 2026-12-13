import { expect, test, type Locator, type Page } from '@playwright/test'

import { storageStatePath, webOrigin } from './environment'
import { evidence, look, reason, seedReview } from './support/review'

test.use({ storageState: storageStatePath, reducedMotion: 'reduce' })

async function tabTo(page: Page, target: Locator, backwards = false) {
  for (let step = 0; step < 12 && !(await target.evaluate((node) => node === document.activeElement)); step++) {
    await page.keyboard.press(backwards ? 'Shift+Tab' : 'Tab')
  }
  await expect(target).toBeFocused()
}

/** Simulate a resizes-content keyboard. This cannot reproduce a native IME or a panning visual viewport. */
async function shrinkForTyping(page: Page, input: Locator) {
  await expect(input).toBeFocused()
  await page.setViewportSize({ width: 390, height: 482 })
  await expect(page.locator('html')).toHaveAttribute('data-keyboard', 'open')
  await expect(input).toBeInViewport({ ratio: 1 })
}

/** Jumping to a link and returning from it must leave the sender readable.
 * The touch action bar normally opens when the message itself takes focus. */
async function expectSenderInReach(link: Locator) {
  await expect.poll(() => link.evaluate((node) => {
    const button = node.closest('.aw-msg')?.querySelector('.aw-msg__author-button')
    if (!button) return false
    const rect = button.getBoundingClientRect()
    return button.contains(document.elementFromPoint(rect.left + rect.width / 2, rect.top + rect.height / 2))
  })).toBe(true)
}

for (const phone of [true, false]) {
  test.describe(phone ? 'phone' : 'desktop', () => {
    test.use({ hasTouch: phone, isMobile: phone, viewport: phone ? { width: 390, height: 844 } : { width: 1440, height: 900 } })

    test('inspect a suggested change from a long agent DM', async ({ page, playwright }) => {
      test.setTimeout(120_000)
      const bare = await playwright.request.newContext({ baseURL: webOrigin, storageState: { cookies: [], origins: [] } })
      const review = await seedReview(page, bare).finally(() => bare.dispose())
      // The server includes the key in the generic thing's title. Read it
      // independently from the task the fixture created, before opening the DM.
      const { task } = await review.readTask()
      const previewName = `${task.key} ${review.title}`
      await page.goto(review.address)
      const messages = page.getByRole('log', { name: /Messages with Finch/ })
      await expect(messages.getByText(/No further imports are queued/)).toBeVisible()
      const composer = page.getByRole('combobox', { name: 'Message Finch' })
      const draft = 'I checked both passes.'
      if (phone) await composer.tap()
      await expect(composer).toBeFocused()
      await page.keyboard.insertText(draft)
      // Both the author's words and the live preview must open this exact task.
      const preview = messages.getByRole('list', { name: 'Linked here' }).filter({ hasText: review.title })
      const link = preview.getByRole('link', { name: previewName, exact: true })
      await expect(link).toBeVisible()
      await expect(link).toHaveAttribute('href', review.href)
      const previewText = await preview.innerText()
      expect(previewText.split(task.key)).toHaveLength(2)
      expect(previewText.split(review.title)).toHaveLength(2)
      await expect(preview.getByText('Backlog', { exact: true })).toHaveCount(1)
      await expect(messages.getByRole('link', { name: 'the retry change', exact: true })).toHaveAttribute('href', review.href)
      const earlier = page.getByRole('button', { name: 'Jump to latest linked task' })
      await expect(link).not.toBeInViewport()
      await expect(earlier).toHaveText(previewName)
      await expect(earlier).toBeInViewport({ ratio: 1 })
      await look(page, 'latest')
      if (phone) {
        expect((await earlier.boundingBox())?.height).toBeGreaterThanOrEqual(44)
        await earlier.tap()
      } else {
        await page.keyboard.press('Shift+Tab')
        await expect(earlier).toBeFocused()
        await page.keyboard.press('Enter')
      }
      await expect(link).toBeFocused()
      await expect(link).toBeInViewport()
      await expect(earlier).not.toContainText(review.title)
      if (phone) {
        await expectSenderInReach(link)
        await expect(page.getByRole('link', { name: 'Back to messages' })).toBeInViewport()
      }
      await look(page, 'dm')
      const before = await link.evaluate((node) => node.getBoundingClientRect().top)
      const address = page.url()
      if (phone) await link.tap()
      else await page.keyboard.press('Enter')
      const detail = page.getByRole('dialog', { name: 'Linked task' })
      await expect(detail.getByRole('heading', { level: 1 })).toContainText(review.title)
      await expect(detail.getByText(reason, { exact: true })).toBeInViewport()
      await expect(detail.getByText(evidence, { exact: true })).toBeInViewport({ ratio: 1 })
      const accept = detail.getByRole('button', { name: 'Accept', exact: true })
      await expect(accept).toBeEnabled()
      await expect(accept).toBeInViewport({ ratio: 1 })
      if (phone) expect((await accept.boundingBox())?.height).toBeGreaterThanOrEqual(44)
      await expect(page).toHaveURL(address)
      await look(page, 'suggestion')
      // A second client posts while the conversation is inert. Reflow the
      // messages behind the sheet twice before checking the return point.
      const update = 'The archive now includes a checksum for every region.'
      await review.reply(update)
      await expect(page.locator('.aw-timeline').getByText(update, { exact: true })).toBeAttached()
      const initial = page.viewportSize()
      if (!initial) throw new Error('This flow needs a fixed viewport')
      await page.setViewportSize(phone ? { width: 768, height: 1024 } : { width: 1024, height: 768 })
      await expect(detail.getByText(reason, { exact: true })).toBeInViewport()
      await page.setViewportSize(initial)
      const jump = detail.getByRole('button', { name: 'Jump to comment box' })
      const comment = detail.getByRole('combobox', { name: 'Add a comment' })
      await expect(jump).toBeInViewport()
      if (phone) await jump.tap()
      else {
        await tabTo(page, accept)
        await tabTo(page, jump, true)
        await page.keyboard.press('Enter')
      }
      await expect(comment).toBeFocused()
      if (phone) await shrinkForTyping(page, comment)
      const note = 'I reviewed the retry log. The resumed import starts at row 29 and the ledger total matches.'
      await page.keyboard.insertText(note)
      await expect(comment).toHaveValue(note)
      if (phone) {
        const post = detail.getByRole('button', { name: 'Comment', exact: true })
        await expect(post).toBeInViewport({ ratio: 1 })
        await expect(detail.getByRole('button', { name: 'Back', exact: true })).toBeInViewport({ ratio: 1 })
        await look(page, 'comment')
        await post.tap()
        await page.setViewportSize({ width: 390, height: 844 })
      } else {
        await page.keyboard.press('Enter')
      }
      await expect(detail.getByText(note, { exact: true })).toBeVisible()
      await expect(comment).toHaveValue('')
      await expect.poll(async () => (await review.readTask()).comments?.filter(({ text }) => text === note).length).toBe(1)
      if (phone) {
        await page.goBack()
      } else {
        await expect(comment).toBeFocused()
        await page.keyboard.press('Escape')
        await expect(jump).toBeFocused()
        await tabTo(page, accept)
        await page.keyboard.press('Enter')
        const receipt = detail.getByRole('status').filter({ hasText: 'Suggestion accepted.' })
        await expect(receipt).toBeFocused()
        await expect(receipt).toBeInViewport()
        await expect(accept).toHaveCount(0)
        await expect.poll(async () => (await review.readTask()).task.status.name).toBe('Ready')
        await look(page, 'accepted')
        await page.keyboard.press('Escape')
      }
      await expect(detail).toHaveCount(0)
      await expect(link).toBeFocused()
      await expect(preview.getByText(phone ? 'Backlog' : 'Ready', { exact: true })).toHaveCount(1)
      await expect(preview.getByText(phone ? 'Ready' : 'Backlog', { exact: true })).toHaveCount(0)
      await expect.poll(() => link.evaluate((node, top) => Math.abs(node.getBoundingClientRect().top - top), before)).toBeLessThan(3)
      await expect(composer).toHaveValue(draft)
      await expect(page.getByRole('button', { name: 'New messages', exact: true })).toBeInViewport()
      await expect(earlier).not.toContainText(review.title)
      await look(page, 'return')
      if (phone) {
        await expectSenderInReach(link)
        await composer.tap()
        await shrinkForTyping(page, composer)
        const latest = page.getByRole('button', { name: 'New messages', exact: true })
        await expect(latest).toBeInViewport({ ratio: 1 })
        await expect(preview).toBeInViewport({ ratio: 0.98 })
        await expect.poll(() => latest.evaluate((button) => {
          const log = button.parentElement?.querySelector('[role="log"]')
          return log && log.getBoundingClientRect().bottom <= button.getBoundingClientRect().top + 1
        })).toBe(true)
        await expect(page.getByRole('link', { name: 'Back to messages' })).toBeInViewport()
      } else {
        await page.keyboard.press('End')
        await expect(composer).toBeFocused()
        await expect(messages.getByText(update, { exact: true })).toBeInViewport()
      }
      const reply = `${draft} Leave the schedule unchanged until the morning handoff.`
      await page.keyboard.press('End')
      await page.keyboard.insertText(reply.slice(draft.length))
      await expect(composer).toHaveValue(reply)
      if (phone) {
        const send = page.getByRole('button', { name: 'Send message', exact: true })
        await expect(send).toBeInViewport({ ratio: 1 })
        await look(page, 'typing')
        await send.tap()
        await page.setViewportSize({ width: 390, height: 844 })
      } else {
        await page.keyboard.press('Enter')
      }
      await expect(messages.getByText(reply, { exact: true })).toBeInViewport()
      await expect(composer).toHaveValue('')
      const thread = page.getByRole('log', { name: 'Thread messages' })
      if (phone) {
        await page.getByRole('link', { name: 'Back to messages' }).tap()
        await expect(page.getByRole('navigation', { name: 'Main' })).toBeInViewport()

        // A short landscape drawer keeps its utilities outside the scrolling
        // spaces. Chromium's default mobile viewport has no physical cutouts.
        const device = await page.context().newCDPSession(page)
        await page.setViewportSize({ width: 844, height: 390 })
        await device.send('Emulation.setSafeAreaInsetsOverride', { insets: { left: 44, right: 44, bottom: 21 } })
        await page.getByRole('button', { name: /Open navigation/i }).first().tap()
        const rail = page.getByRole('navigation', { name: 'Spaces', exact: true })
        const search = rail.getByRole('button', { name: 'Search and commands' })
        const account = rail.getByRole('button', { name: /^Account:/ })
        await expect(search).toBeInViewport({ ratio: 1 })
        await expect(account).toBeInViewport({ ratio: 1 })
        expect((await search.boundingBox())?.x).toBeGreaterThanOrEqual(44)
        expect(await account.evaluate((node) => node.getBoundingClientRect().bottom)).toBeLessThanOrEqual(390 - 21)
        await page.goto(await review.startThread())
        const nested = thread.getByRole('link', { name: 'the import', exact: true })
        await expect(nested).toBeVisible()
        const close = page.getByRole('button', { name: 'Close thread', exact: true })
        await expect(close).toBeFocused()
        await expect(close).toBeInViewport({ ratio: 1 })
        expect(await close.evaluate((node) => node.getBoundingClientRect().right)).toBeLessThanOrEqual(844 - 44)
        await device.send('Emulation.setSafeAreaInsetsOverride', { insets: {} })
        await device.detach()
        for (const [width, height] of [[320, 640], [768, 1024], [1024, 768]]) {
          await page.setViewportSize({ width, height })
          await expect(nested).toBeInViewport()
          await expect(page.getByRole('dialog', { name: 'Details' })).toBeVisible()
          await expect(page.locator('#main-workspace')).toHaveAttribute('inert', '')
          await expect.poll(() => thread.evaluate((node) => node.scrollWidth - node.clientWidth)).toBeLessThanOrEqual(1)
          await look(page, 'thread')
        }
        await nested.tap()
        await expect(detail.getByText(reason, { exact: true })).toBeInViewport()
        await page.goBack()
        await expect(detail).toHaveCount(0)
        await expect(nested).toBeFocused()
        await expect(thread).toBeInViewport()
        await page.setViewportSize({ width: 390, height: 844 })
        await page.getByRole('combobox', { name: 'Reply in thread' }).tap()
        await page.keyboard.press('Escape')
        await expect(close).toBeFocused()
        await expect(close).toBeInViewport({ ratio: 1 })
        expect((await close.boundingBox())?.height).toBeGreaterThanOrEqual(44)
        await expect(page.getByRole('button', { name: 'Close details', exact: true })).toHaveCount(0)
        await page.setViewportSize({ width: 1440, height: 900 })
        await expect(page.locator('#main-workspace')).not.toHaveAttribute('inert')
        await expect(thread).toBeInViewport()
        await expect(messages).toBeInViewport()
        await look(page, 'thread-docked')
        await page.setViewportSize({ width: 390, height: 844 })
        await expect(page.getByRole('dialog', { name: 'Details' })).toBeVisible()
        await expect.poll(() => page.evaluate(() => Boolean(window.history.state?.awSheet))).toBe(true)
        await page.goBack()
      } else {
        await page.goto(await review.startThread())
        const editor = page.getByRole('combobox', { name: 'Reply in thread' })
        const unfinished = 'Check the final credit before posting.'
        await editor.fill(unfinished)
        await page.keyboard.press('Escape')
        await expect(page.getByRole('button', { name: 'Close thread', exact: true })).toBeFocused()
        await page.keyboard.press('Escape')
        await expect(thread).toHaveCount(0)
        await expect(page).toHaveURL(address)
        await page.getByRole('button', { name: 'Threads', exact: true }).press('Enter')
        await page.getByRole('button', { name: /November ledger handoff/ }).press('Enter')
        await expect(editor).toHaveValue(unfinished)
        await page.goBack()
      }
      await expect(thread).toHaveCount(0)
      await expect(page).toHaveURL(address)
      await expect(messages).toBeInViewport()
    })
  })
}
