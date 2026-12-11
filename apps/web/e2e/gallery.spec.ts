import { expect, test } from '@playwright/test'

import { APPEARANCE_STORAGE_KEY, DEFAULT_APPEARANCE } from '../src/theme/preferences'
import { presetSheet, THEME_PRESETS } from '../src/theme/slots'
import { screenshotDir, storageStatePath } from './environment'

test.use({ storageState: storageStatePath, reducedMotion: 'reduce' })

test('the gallery previews each shipped theme and leaves the saved appearance alone', async ({ page }) => {
  test.setTimeout(120_000)
  const errors: string[] = []
  const writes: string[] = []
  page.on('pageerror', (error) => errors.push(error.message))
  const appearance = { ...DEFAULT_APPEARANCE, theme: 'indigo', panelWidth: 560, density: 'compact', textSize: 'large' }
  await page.route('**/api/v1/account/appearance', (route) => {
    if (route.request().method() !== 'GET') writes.push(route.request().method())
    return route.fulfill({ json: { appearance, version: 1 } })
  })
  await page.addInitScript(({ key, saved }) => localStorage.setItem(key, JSON.stringify(saved)), { key: APPEARANCE_STORAGE_KEY, saved: appearance })
  await page.setViewportSize({ width: 390, height: 844 })
  await page.goto('/design-system')
  const root = page.locator('html')
  const options = page.getByRole('group', { name: 'Theme', exact: true })
  const sample = page.getByRole('region', { name: 'Review a change' })
  const decision = sample.getByRole('region', { name: 'Move the import to Ready?' })
  await expect(root).toHaveAttribute('data-theme', appearance.theme)
  await expect(decision.getByText('Needs you')).toBeVisible()
  await page.evaluate(() => document.fonts.ready)
  const saved = () => page.evaluate((key) => localStorage.getItem(key), APPEARANCE_STORAGE_KEY)
  const before = await saved()

  for (const preset of THEME_PRESETS) {
    await test.step(preset.name, async () => {
      const choose = options.getByRole('button', { name: preset.name, exact: true })
      await choose.click()
      await expect(choose).toHaveAttribute('aria-pressed', 'true')
      await expect(root).toHaveAttribute('data-theme', preset.id)
      const sheet = presetSheet(preset.id)
      if (sheet) {
        await expect.poll(() => page.locator(`link[data-theme-sheet="${sheet}"]`).evaluate((node: HTMLLinkElement) => Boolean(node.sheet?.cssRules.length))).toBe(true)
      }
      await expect(root).toHaveCSS('color-scheme', preset.scheme)
      await expect(sample.getByText('import --dry-run')).toBeVisible()
      await expect(decision.getByRole('button', { name: 'Approve' })).toBeEnabled()
      const overflow = await sample.evaluate((node) => Math.max(node.scrollWidth - node.clientWidth, node.getBoundingClientRect().right - innerWidth))
      expect(overflow, preset.name).toBeLessThanOrEqual(1)
      await sample.screenshot({ path: `${screenshotDir}/gallery/${preset.id}.png`, animations: 'disabled' })
    })
  }

  for (const [width, height, action, result] of [[320, 640, 'Decline', 'Declined'], [1440, 900, 'Approve', 'Approved']] as const) {
    await page.setViewportSize({ width, height })
    const button = decision.getByRole('button', { name: action, exact: true })
    await button.press('Enter')
    await expect(decision.getByText(result, { exact: true })).toBeVisible()
    const reset = decision.getByRole('button', { name: 'Reset example' })
    await expect(reset).toBeFocused()
    await reset.press('Enter')
    await expect(decision.getByText('Needs you')).toBeVisible()
    await expect(decision.getByRole('button', { name: 'Approve' })).toBeFocused()
  }
  await options.getByRole('button', { name: 'Your theme' }).click()
  await expect(root).toHaveAttribute('data-theme', appearance.theme)
  await expect(root).toHaveAttribute('data-density', appearance.density)
  await expect(root).toHaveAttribute('data-text-size', appearance.textSize)
  expect(await root.evaluate((node) => node.style.getPropertyValue('--panel-width'))).toBe('560px')
  expect(await saved()).toBe(before)
  expect(writes).toEqual([])
  expect(errors).toEqual([])
})
