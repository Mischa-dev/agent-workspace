import { expect, test, type Page } from '@playwright/test'

import { screenshotDir, storageStatePath, webOrigin } from './environment'
import { evidence, reason, seedReview } from './support/review'

test.use({ storageState: storageStatePath, reducedMotion: 'reduce' })

/** Capture the visible area, including the bars and the point in the conversation, without scrolling the page. */
async function look(page: Page, name: string) {
  await page.evaluate(() => document.fonts.ready)
  for (const scheme of ['light', 'dark'] as const) {
    await page.emulateMedia({ colorScheme: scheme })
    await expect(page.locator('html')).toHaveAttribute('data-theme', scheme === 'dark' ? 'quiet-dark' : 'quiet')
    await page.screenshot({ path: `${screenshotDir}/review/${name}-${page.viewportSize()?.width}-${scheme}.png`, animations: 'disabled' })
  }
  await expect.poll(() => page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth)).toBeLessThanOrEqual(1)
}

for (const phone of [true, false]) {
  test.describe(phone ? 'phone' : 'desktop', () => {
    test.use({ hasTouch: phone, isMobile: phone, viewport: phone ? { width: 390, height: 844 } : { width: 1440, height: 900 } })

    test('inspect a suggested change from a long agent DM', async ({ page, playwright }) => {
      test.setTimeout(120_000)
      const bare = await playwright.request.newContext({ baseURL: webOrigin, storageState: { cookies: [], origins: [] } })
      const review = await seedReview(page, bare).finally(() => bare.dispose())
      await page.goto(review.address)
      const messages = page.getByRole('log', { name: /Messages with Finch/ })
      await expect(messages.getByText(/No further imports are queued/)).toBeVisible()
      const link = messages.getByRole('link').filter({ hasText: review.title })
      await expect(link).toBeVisible()
      await link.evaluate((node) => node.scrollIntoView({ block: 'center' }))
      await expect(link).toBeInViewport()
      if (phone) await expect(page.getByRole('link', { name: 'Back to messages' })).toBeInViewport()
      await look(page, 'dm')
      if (phone) await link.tap()
      else {
        await link.focus()
        await page.keyboard.press('Enter')
      }
      await expect(page.getByText(reason, { exact: true })).toBeVisible()
      await expect(page.getByText(evidence, { exact: true })).toBeVisible()
      await expect(page.getByRole('button', { name: 'Accept', exact: true })).toBeEnabled()
      await look(page, 'suggestion')
      await page.goBack()
      await expect(messages).toBeVisible()
      await look(page, 'return')
    })
  })
}
