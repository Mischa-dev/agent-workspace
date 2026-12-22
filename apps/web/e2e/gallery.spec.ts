import { createRequire } from 'node:module'

import { expect, test, type Page } from '@playwright/test'

import type { ThemeGetOutput } from '../src/api/generated/operations'
import { THEME_DOCUMENT_STORAGE_KEY, THEME_STYLE_ID } from '../src/theme/customTheme'
import { APPEARANCE_STORAGE_KEY, DEFAULT_APPEARANCE, type AppearancePreferences } from '../src/theme/preferences'
import { presetSheet, THEME_PRESETS } from '../src/theme/slots'
import { screenshotDir, storageStatePath } from './environment'

test.use({ storageState: storageStatePath, reducedMotion: 'reduce' })

async function savedAppearance(page: Page, appearance: AppearancePreferences) {
  const writes: string[] = []
  // A page's first reads come in one answer from the server, which knows nothing of the appearance pretended here.
  await page.route('**/api/v1/start?*', (route) => route.abort())
  await page.route('**/api/v1/account/appearance', (route) => {
    if (route.request().method() !== 'GET') writes.push(route.request().method())
    return route.fulfill({ json: { appearance, version: 1 } })
  })
  await page.addInitScript(({ key, saved }) => localStorage.setItem(key, JSON.stringify(saved)), { key: APPEARANCE_STORAGE_KEY, saved: appearance })
  return writes
}

test('the built-in themes take one Tab stop and browsing them keeps the saved choice', async ({ page }) => {
  const writes = await savedAppearance(page, DEFAULT_APPEARANCE)
  await page.goto('/settings/account/appearance')
  const group = page.getByRole('radiogroup', { name: 'Theme', exact: true })
  const selected = group.getByRole('radio', { name: 'Match system' })
  await expect(selected).toBeChecked()
  const before = await page.evaluate((key) => localStorage.getItem(key), APPEARANCE_STORAGE_KEY)
  await selected.press('Tab')
  await expect(page.getByRole('radiogroup', { name: 'Density' }).getByRole('radio', { checked: true })).toBeFocused()
  await page.keyboard.press('Shift+Tab')
  await expect(selected).toBeFocused()
  await selected.dispatchEvent('keydown', { key: 'End', isComposing: true })
  await expect(selected).toBeFocused()
  await page.keyboard.press('End')
  const last = group.getByRole('radio').last()
  await expect(last).toBeFocused()
  await expect(last).toBeInViewport({ ratio: 1 })
  await page.keyboard.press('ArrowRight')
  await expect(group.getByRole('radio').first()).toBeFocused()
  await expect(selected).toBeChecked()
  expect(await page.evaluate((key) => localStorage.getItem(key), APPEARANCE_STORAGE_KEY)).toBe(before)
  expect(writes).toEqual([])
})

test('the gallery previews each shipped theme and leaves the saved appearance alone', async ({ page }) => {
  test.setTimeout(120_000)
  const errors: string[] = []
  page.on('pageerror', (error) => errors.push(error.message))
  const appearance = { ...DEFAULT_APPEARANCE, theme: 'indigo', panelWidth: 560, density: 'compact', textSize: 'large' } satisfies AppearancePreferences
  const writes = await savedAppearance(page, appearance)
  await page.setViewportSize({ width: 390, height: 844 })
  await page.goto('/design-system')
  const root = page.locator('html')
  const options = page.getByRole('group', { name: 'Theme', exact: true })
  const sample = page.getByRole('region', { name: 'Review a change' })
  const decision = sample.getByRole('region', { name: 'Move the import to Ready?' })
  await expect(root).toHaveAttribute('data-theme', appearance.theme)
  await expect(decision.getByText('Needs you')).toBeVisible()
  await page.evaluate(() => document.fonts.ready)
  await page.addScriptTag({ path: createRequire(import.meta.url).resolve('axe-core/axe.min.js') })
  const saved = () => page.evaluate((key) => localStorage.getItem(key), APPEARANCE_STORAGE_KEY)
  const before = await saved()

  const own = options.getByRole('button', { name: 'Your theme' })
  await own.press('End')
  await expect(options.getByRole('button').last()).toBeFocused()
  await expect(own).toHaveAttribute('aria-pressed', 'true')
  await page.keyboard.press('Home')
  await expect(own).toBeFocused()
  await page.keyboard.press('Tab')
  await expect(sample.getByRole('link').first()).toBeFocused()
  await page.keyboard.press('Shift+Tab')
  await expect(own).toBeFocused()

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
      // A signal color can pass against the page and fail on its own tint.
      const faint = await page.evaluate(async () => {
        const axe = (window as typeof window & { axe: typeof import('axe-core') }).axe
        const result = await axe.run({ include: ['#work-example', '.aw-ds__specimen > .aw-chip'] }, { runOnly: ['color-contrast'] })
        return result.violations.flatMap((violation) => violation.nodes.map((node) => node.target))
      })
      expect(faint, `${preset.name} status contrast`).toEqual([])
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

test('a custom theme resumes in the current system mode after a gallery preview', async ({ page }) => {
  const theme = {
    id: '0193f0a0-0000-7000-8000-000000000001', name: 'Harbour', version: 1,
    ownerAccountId: '0193f0a0-0000-7000-8000-000000000002', mine: true, offered: false,
    updatedAt: '2026-01-01T12:00:00Z', lightBase: 'indigo', darkBase: 'midnight',
    document: {
      format: 1,
      light: { base: 'indigo', tokens: { accent: '#234678' } },
      dark: { base: 'midnight', tokens: { accent: '#a8ccff' } },
      css: '.aw-decision { border-inline-start-style: dashed; }',
    },
  } satisfies ThemeGetOutput
  const customTheme = { workspaceId: '0193f0a0-0000-7000-8000-000000000003', id: theme.id }
  const writes = await savedAppearance(page, { ...DEFAULT_APPEARANCE, customTheme })
  await page.route('**/ops/theme_get', (route) => route.fulfill({ json: { outcome: 'ok', value: theme } }))
  await page.addInitScript(({ themeKey, cache }) => {
    localStorage.setItem(themeKey, JSON.stringify(cache))
  }, {
    themeKey: THEME_DOCUMENT_STORAGE_KEY, cache: { ...theme, ...customTheme },
  })

  await page.emulateMedia({ colorScheme: 'light' })
  await page.setViewportSize({ width: 768, height: 1024 })
  await page.goto('/design-system')
  const root = page.locator('html')
  const sample = page.getByRole('region', { name: 'Review a change' })
  const question = sample.getByRole('region', { name: 'Move the import to Ready?' })
  const options = page.getByRole('group', { name: 'Theme', exact: true })
  const accent = () => root.evaluate((node) => node.style.getPropertyValue('--accent'))
  await expect(root).toHaveAttribute('data-theme', theme.lightBase)
  await expect(question).toHaveCSS('border-inline-start-style', 'dashed')
  expect(await accent()).toBe(theme.document.light.tokens.accent)
  await sample.screenshot({ path: `${screenshotDir}/gallery/custom-light.png` })

  await options.getByRole('button', { name: 'Quiet', exact: true }).click()
  await expect(root).toHaveAttribute('data-theme', 'quiet')
  await expect(page.locator(`#${THEME_STYLE_ID}`)).toHaveCount(0)
  expect(await accent()).toBe('')
  await page.emulateMedia({ colorScheme: 'dark' })
  await options.getByRole('button', { name: 'Your theme' }).click()
  await expect(root).toHaveAttribute('data-theme', theme.darkBase)
  await expect(question).toHaveCSS('border-inline-start-style', 'dashed')
  expect(await accent()).toBe(theme.document.dark.tokens.accent)
  await sample.screenshot({ path: `${screenshotDir}/gallery/custom-dark.png` })
  expect(writes).toEqual([])
})
