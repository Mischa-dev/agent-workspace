import { randomUUID } from 'node:crypto'

import { expect, test } from '@playwright/test'

import { spaceHref } from '../src/app/href'
import { at } from './addresses'
import { screenshotDir, seededValue, storageStatePath } from './environment'
import { workspaceId, writer } from './support/done'

// AWD-271, in Chromium at phone size: an open DM always has a way out, its
// header stays when you read back, it says who you're talking to once, and a
// link preview stays a small card. What an iPhone Home Screen app draws over
// the top edge can only be checked on a real iPhone.

test.use({ storageState: storageStatePath, viewport: { width: 390, height: 844 }, hasTouch: true, isMobile: true })

const text = (value: string) => ({ content: { version: 1, nodes: [{ type: 'text', text: value }] } })

test('an open DM keeps its way out and says things once', async ({ page, context }) => {
  test.setTimeout(120_000)
  await page.goto(at('/messages'))
  const { request, headers } = await writer(context, page)
  const workspace = await workspaceId(request)
  const handle = `phone-${randomUUID().slice(0, 6)}`
  const made = await request.post(`/api/v1/projects/${seededValue('E2E_PROJECT_ID')}/external-agents`, {
    headers: headers(),
    data: { connectionName: `${handle} runner`, displayName: `Helper ${handle}`, handle, role: 'member', scopes: ['read', 'write'] },
  })
  expect(made.ok(), await made.text()).toBe(true)
  const agent = ((await made.json()) as { connection: { actorId: string } }).connection.actorId
  const op = async <T,>(name: string, data: Record<string, unknown>) => {
    const response = await request.post(`/api/v2/w/${workspace}/ops/${name}`, { headers: headers(randomUUID()), data })
    expect(response.ok(), await response.text()).toBe(true)
    const body = (await response.json()) as { value?: T } & T
    return body.value ?? body
  }
  const started = await op<{ conversation: { id: string } }>('conversation_start', { people: [agent], text: 'Hiii' })
  const conversationId = started.conversation.id
  for (let index = 1; index <= 40; index += 1) {
    await op('message_send', { conversationId, ...text(`Line ${index} of a long synthetic conversation, enough to scroll back through.`) })
  }

  // The Messages tab keeps the bar.
  await page.goto(at('/messages'))
  const bar = page.getByRole('navigation', { name: 'Main' })
  await expect(bar).toBeVisible()

  await page.goto(at(`/messages/${conversationId}`))
  const header = page.locator('.aw-convhead')
  const back = page.getByRole('link', { name: 'Back to messages' })
  await expect(page.getByText('Line 40 of a long synthetic conversation')).toBeVisible()
  // One DM opened from the list: a back arrow, and no tab bar under the composer.
  await expect(back).toBeVisible()
  await expect(bar).toHaveCount(0)
  // The header names the agent; no introduction explains how replies work, and no chip repeats the waiting line.
  await expect(page.getByText(/ask .* for a reply/)).toHaveCount(0)
  await expect(page.getByText('Needs a reply')).toHaveCount(0)
  for (const theme of ['light', 'dark'] as const) {
    await page.emulateMedia({ colorScheme: theme })
    await page.screenshot({ path: `${screenshotDir}/awd271/dm-${theme}.png` })
  }
  await page.emulateMedia({ colorScheme: 'light' })

  // Reading back through older messages leaves the header, and the way out, in place.
  const before = await header.boundingBox()
  const timeline = page.locator('.aw-timeline')
  for (let step = 0; step < 4; step += 1) {
    await timeline.evaluate((element) => element.scrollBy(0, -150))
    await page.waitForTimeout(150)
  }
  const after = await header.boundingBox()
  expect(after?.height, 'the header keeps its height after scrolling back').toBe(before?.height)
  expect(after?.y).toBe(before?.y)
  await expect(back).toBeInViewport()
  await page.screenshot({ path: `${screenshotDir}/awd271/dm-scrolled-back.png` })

  // A link preview is a small card that can be tapped. The card is drawn into
  // the timeline by hand here: the test server fetches no outside pages.
  const card = await timeline.evaluate((element) => {
    const list = document.createElement('div')
    list.className = 'aw-previews'
    list.innerHTML =
      '<div class="aw-preview"><a class="aw-preview__link" href="https://example.test/"><span class="aw-preview__site">example.test</span>' +
      '<span class="aw-preview__title">A labeled link</span><span class="aw-preview__desc">A short description of the page.</span></a></div>'
    const body = element.querySelector('.aw-msg__body:last-of-type')
    if (body) body.append(list)
    else element.append(list)
    const preview = list.querySelector<HTMLElement>('.aw-preview')
    const box = preview?.getBoundingClientRect()
    return { height: box?.height ?? 0, pointerEvents: preview ? getComputedStyle(preview).pointerEvents : '', display: preview ? getComputedStyle(preview).display : '' }
  })
  expect(card.pointerEvents, 'the card can be tapped').not.toBe('none')
  expect(card.display, 'the card is not laid out as the theme preview grid').not.toBe('grid')
  expect(card.height, 'a text-only card stays small').toBeLessThan(120)

  // Back returns to the list, with the bar.
  await back.click()
  await expect(page).toHaveURL(/\/messages$/)
  await expect(page.getByRole('navigation', { name: 'Main' })).toBeVisible()
  await page.screenshot({ path: `${screenshotDir}/awd271/messages-list.png` })
})

test('a pasted channel panel keeps one Back entry when changing tabs and docking', async ({ page }) => {
  const channel = spaceHref(seededValue('E2E_PROJECT_ID'), `/channels/${seededValue('E2E_CHANNEL_ID')}`, 'smoke-org')
  await page.goto(`${channel}?includeArchived=false&details=about`)
  const details = page.getByRole('radiogroup', { name: 'Details' })
  const pins = details.getByRole('radio', { name: 'Pins' })
  await expect(details.getByRole('radio', { name: 'About' })).toHaveAttribute('aria-checked', 'true')
  await expect.poll(() => page.evaluate(() => Boolean(window.history.state?.awSheet))).toBe(true)
  const entries = await page.evaluate(() => history.length)
  expect((await pins.boundingBox())?.height).toBeGreaterThanOrEqual(44)
  await pins.tap()
  await expect(page).toHaveURL(/[?&]details=pins/)
  await expect(pins).toHaveAttribute('aria-checked', 'true')
  await page.setViewportSize({ width: 1440, height: 900 })
  await expect(page.locator('#main-workspace')).not.toHaveAttribute('inert')
  await expect(pins).toHaveAttribute('aria-checked', 'true')
  expect(await page.evaluate(() => history.length)).toBe(entries)
  await page.getByRole('button', { name: 'Close details', exact: true }).click()
  await expect(details).toHaveCount(0)
  await expect(page).toHaveURL((url) => url.pathname === channel && url.search === '?includeArchived=false')
  await page.setViewportSize({ width: 390, height: 844 })
  await expect(page.getByRole('navigation', { name: 'Main' })).toBeInViewport()
  await page.getByRole('button', { name: 'Details', exact: true }).tap()
  await pins.tap()
  await expect(pins).toHaveAttribute('aria-checked', 'true')
  await page.goBack()
  await expect(details).toHaveCount(0)
  await expect(page).toHaveURL((url) => url.pathname === channel && url.search === '?includeArchived=false')
})

test('a channel keeps the bar and its header pinned to the top edge', async ({ page }) => {
  await page.goto(`/projects/${seededValue('E2E_PROJECT_ID')}/channels/${seededValue('E2E_CHANNEL_ID')}`)
  await expect(page.getByRole('navigation', { name: 'Main' })).toBeVisible()
  const header = await page.locator('.aw-convhead').boundingBox()
  expect(header?.y).toBe(0)
  const background = await page.locator('.aw-convhead').evaluate((element) => getComputedStyle(element).backgroundColor)
  expect(background, 'the top bar is solid').not.toMatch(/rgba\(.*, 0\)|transparent/)
  for (const theme of ['light', 'dark'] as const) {
    await page.emulateMedia({ colorScheme: theme })
    await page.screenshot({ path: `${screenshotDir}/awd271/channel-${theme}.png` })
  }
})

test('the channel and tabs share the usable height when the keyboard opens and closes', async ({ page }) => {
  await page.goto(spaceHref(seededValue('E2E_PROJECT_ID'), `/channels/${seededValue('E2E_CHANNEL_ID')}`, 'smoke-org'))
  const composer = page.getByRole('combobox', { name: /^Message #/ })
  await expect(composer).toBeVisible()
  // Simulate a cutout and home indicator. Chromium's ordinary phone
  // viewport reports zero for both native safe-area environment variables.
  await page.locator('.aw-shell').evaluate((shell) => {
    shell.style.setProperty('--inset-top', '28px')
    shell.style.setProperty('--inset-bottom', '34px')
  })
  const tabs = page.getByRole('navigation', { name: 'Main' })
  const main = page.locator('#main-workspace')
  const checkTabs = async () => {
    await expect(tabs).toBeInViewport({ ratio: 1 })
    await expect.poll(async () => {
      const frame = await main.boundingBox()
      const bar = await tabs.boundingBox()
      return frame && bar ? Math.abs(frame.y + frame.height - bar.y) : Infinity
    }).toBeLessThan(1)
    const first = await tabs.getByRole('link').first().boundingBox()
    expect(first && first.y + first.height).toBeLessThanOrEqual(844 - 34)
    await expect(composer).toBeInViewport({ ratio: 1 })
  }
  await checkTabs()
  await composer.tap()
  await page.setViewportSize({ width: 390, height: 482 })
  await expect(tabs).toBeHidden()
  await expect(composer).toBeInViewport({ ratio: 1 })
  const menu = page.getByRole('button', { name: /open navigation/i }).first()
  expect((await menu.boundingBox())?.y).toBeGreaterThanOrEqual(28)
  await page.setViewportSize({ width: 390, height: 844 })
  await checkTabs()
})
