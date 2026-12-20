import { readFile } from 'node:fs/promises'
import path from 'node:path'

import { expect, test } from '@playwright/test'

import { screenshotDir, seededValue, storageStatePath } from './environment'
import { look } from './support/review'

test.use({ storageState: storageStatePath })

// The first page to load saves this browser's appearance to the account, and
// later specs expect "follow the system", so start from that.
test.beforeEach(async ({ page }) => {
  await page.addInitScript(() => {
    window.localStorage.setItem(
      'agent-workspace:appearance:v2',
      JSON.stringify({ theme: 'system', overrides: {}, density: 'comfortable', textSize: 'default' }),
    )
  })
})

/** A 2x2 PNG, red. */
const PNG = Buffer.from(
  'iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAIAAAD91JpzAAAAEElEQVR4nGP4z8AARAwQCgAf7gP9i18U1AAAAABJRU5ErkJggg==',
  'base64',
)

// A message with a picture, a file and Markdown, sent from the composer, as
// someone on a phone and at a desk sees it.
test('sends a picture and a file with formatted text, and opens the picture', async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 })
  const errors: string[] = []
  page.on('pageerror', (error) => errors.push(error.message))
  const channel = `/projects/${seededValue('E2E_PROJECT_ID')}/channels/${seededValue('E2E_CHANNEL_ID')}`
  await page.goto(channel)
  const box = page.getByRole('combobox', { name: /Message/ })
  await expect(box).toBeVisible()

  await page.locator('.aw-composer input[type="file"]').setInputFiles([
    { name: 'red.png', mimeType: 'image/png', buffer: PNG },
    { name: 'notes.md', mimeType: 'text/markdown', buffer: Buffer.from('# Notes\n') },
  ])
  const chips = page.getByRole('list', { name: 'Attached files' })
  await expect(chips.getByText('red.png')).toBeVisible()
  await expect(chips.getByText('notes.md')).toBeVisible()
  await expect(chips.locator('.aw-upload.is-done')).toHaveCount(2)

  await box.fill('Release plan\n- ship the **files**\n- check `link previews`')
  await page.getByRole('button', { name: 'Formatting' }).click()
  const formatting = page.getByRole('toolbar', { name: 'Formatting' })
  await expect(formatting).toBeVisible()
  await box.press('Shift+Tab')
  await expect(formatting.getByRole('button', { name: 'Bold' })).toBeFocused()
  await page.keyboard.press('ArrowRight')
  await expect(formatting.getByRole('button', { name: 'Italic' })).toBeFocused()
  await page.keyboard.press('Tab')
  await expect(box).toBeFocused()
  await box.press('Enter')

  // The sent message, not its "Sending…" stand-in, which is replaced once the server answers.
  const message = page.locator('.aw-msg:not(.is-pending)', { hasText: 'Release plan' }).last()
  await expect(message.locator('li')).toHaveCount(2)
  await expect(message.locator('strong')).toHaveText('files')
  await expect(message.getByRole('link', { name: 'Download notes.md' })).toBeVisible()
  await expect(message.locator('.aw-file').getByRole('link')).toHaveCount(1)
  const thumbnail = message.getByRole('button', { name: 'Open red.png' })
  await expect(thumbnail).toBeVisible()
  await expect(thumbnail.locator('img')).toHaveJSProperty('complete', true)
  await page.screenshot({ path: path.join(screenshotDir, 'files-message.png') })
  await look(page, 'attachments')

  await thumbnail.click()
  const viewer = page.getByRole('dialog', { name: 'red.png' })
  await expect(viewer).toBeVisible()
  const close = viewer.getByRole('button', { name: 'Close', exact: true })
  await expect(close).toBeFocused()
  await page.keyboard.press('Tab')
  await expect(viewer.getByRole('link', { name: 'Download red.png' })).toBeFocused()
  await page.keyboard.press('Shift+Tab')
  await expect(close).toBeFocused()
  await page.keyboard.press('Escape')
  await expect(viewer).toBeHidden()
  await expect(thumbnail).toBeFocused()

  // The file opens for this session and downloads with its name.
  const fileLink = await message.getByRole('link', { name: 'Download notes.md' }).getAttribute('href')
  const download = await page.request.get(fileLink ?? '')
  expect(download.status()).toBe(200)
  expect(download.headers()['content-disposition']).toContain('notes.md')
  expect(errors, 'uncaught errors on the page').toEqual([])
})

test.describe('on a phone', () => {
  test.use({ viewport: { width: 390, height: 844 }, hasTouch: true, isMobile: true })

  test('attaches a picture and sends it without the page overflowing', async ({ page }) => {
    const channel = `/projects/${seededValue('E2E_PROJECT_ID')}/channels/${seededValue('E2E_CHANNEL_ID')}`
    await page.goto(channel)
    const box = page.getByRole('combobox', { name: /Message/ })
    await expect(box).toBeVisible()
    await page.locator('.aw-composer input[type="file"]').setInputFiles([
      { name: 'phone.png', mimeType: 'image/png', buffer: PNG },
      { name: 'a-report-with-a-long-name-from-the-phone.pdf', mimeType: 'application/pdf', buffer: Buffer.from('%PDF-1.4\n') },
    ])
    const chips = page.getByRole('list', { name: 'Attached files' })
    await expect(chips.locator('.aw-upload.is-done')).toHaveCount(2)
    await box.fill('From my phone')
    await page.screenshot({ path: path.join(screenshotDir, 'files-composer-phone.png') })
    const send = page.getByRole('button', { name: 'Send message', exact: true })
    // Emulate a shorter content viewport while the input is focused.
    await page.setViewportSize({ width: 390, height: 482 })
    await expect(page.locator('html')).toHaveAttribute('data-keyboard', 'open')
    await expect(box).toBeInViewport({ ratio: 1 })
    await expect(send).toBeInViewport({ ratio: 1 })
    for (const name of ['phone.png', 'a-report-with-a-long-name-from-the-phone.pdf']) {
      const remove = chips.getByRole('button', { name: `Remove ${name}` })
      await expect(remove).toBeInViewport({ ratio: 1 })
      expect((await remove.boundingBox())?.width).toBeGreaterThanOrEqual(44)
    }
    await look(page, 'attached-typing')
    // On a touch screen Enter makes a new line; the button sends.
    await send.tap()
    await page.setViewportSize({ width: 390, height: 844 })
    const message = page.locator('.aw-msg:not(.is-pending)', { hasText: 'From my phone' }).last()
    const image = message.getByRole('button', { name: 'Open phone.png' })
    await expect(image).toBeVisible()
    const download = message.getByRole('link', { name: 'Download a-report-with-a-long-name-from-the-phone.pdf' })
    expect((await download.boundingBox())?.height).toBeGreaterThanOrEqual(44)
    await message.scrollIntoViewIfNeeded()
    const overflow = await page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth)
    expect(overflow).toBeLessThanOrEqual(0)
    await page.screenshot({ path: path.join(screenshotDir, 'files-message-phone.png') })
    await look(page, 'attachments')
    const address = page.url()
    await image.tap()
    const viewer = page.getByRole('dialog', { name: 'phone.png' })
    const close = viewer.getByRole('button', { name: 'Close', exact: true })
    await expect(close).toBeFocused()
    await page.setViewportSize({ width: 320, height: 640 })
    await expect(close).toBeInViewport({ ratio: 1 })
    expect((await close.boundingBox())?.width).toBeGreaterThanOrEqual(44)
    await expect(viewer.getByRole('link', { name: 'Download phone.png' })).toBeInViewport({ ratio: 1 })
    await expect.poll(() => page.evaluate(() => Boolean(window.history.state?.awSheet))).toBe(true)
    await page.goBack()
    await expect(viewer).toHaveCount(0)
    await expect(image).toBeFocused()
    await expect(page).toHaveURL(address)
  })
})

/** One second of VP9 in an MP4 (160 by 90), which every browser engine here plays. */
const CLIP = path.join(import.meta.dirname, 'fixtures', 'clip-vp9.mp4')

// An MP4 sent in a channel plays where it was sent, at a desk and on a phone,
// seeks by byte ranges, and can still be downloaded.
for (const device of [
  { name: 'desktop', use: { viewport: { width: 1440, height: 900 } } },
  { name: 'phone', use: { viewport: { width: 390, height: 844 }, hasTouch: true, isMobile: true } },
]) {
  test.describe(`video on ${device.name}`, () => {
    test.use(device.use)

    test('plays an attached MP4 in place and keeps its download', async ({ page }) => {
      const errors: string[] = []
      page.on('pageerror', (error) => errors.push(error.message))
      const ranges: number[] = []
      page.on('response', (response) => {
        if (/\/api\/v1\/files\/[^/]+\/content$/.test(new URL(response.url()).pathname)) ranges.push(response.status())
      })
      const channel = `/projects/${seededValue('E2E_PROJECT_ID')}/channels/${seededValue('E2E_CHANNEL_ID')}`
      await page.goto(channel)
      const box = page.getByRole('combobox', { name: /Message/ })
      await expect(box).toBeVisible()
      const name = `clip-${device.name}.mp4`
      await page.locator('.aw-composer input[type="file"]').setInputFiles([
        { name, mimeType: 'video/mp4', buffer: await readFile(CLIP) },
      ])
      await expect(page.getByRole('list', { name: 'Attached files' }).locator('.aw-upload.is-done')).toHaveCount(1)
      await box.fill(`A clip from the ${device.name}`)
      if (device.name === 'phone') await page.getByRole('button', { name: 'Send message', exact: true }).tap()
      else await box.press('Enter')

      const message = page.locator('.aw-msg:not(.is-pending)', { hasText: `A clip from the ${device.name}` }).last()
      const video = message.getByLabel(name, { exact: true })
      await expect(video).toBeVisible()
      await expect(video).toHaveAttribute('controls', '')
      await expect.poll(() => video.evaluate((element: HTMLVideoElement) => element.readyState)).toBeGreaterThanOrEqual(1)
      expect(await video.evaluate((element: HTMLVideoElement) => [element.videoWidth, element.videoHeight])).toEqual([160, 90])
      await video.evaluate((element: HTMLVideoElement) => {
        element.muted = true
        return element.play()
      })
      await expect.poll(() => video.evaluate((element: HTMLVideoElement) => element.currentTime)).toBeGreaterThan(0)
      // The player asked for its bytes in ranges.
      expect(ranges).toContain(206)
      await expect(message.getByRole('link', { name: `Download ${name}` })).toHaveAttribute('href', /content\?download=1$/)
      await message.scrollIntoViewIfNeeded()
      expect(await page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth)).toBeLessThanOrEqual(0)
      await look(page, `video-${device.name}`)
      expect(errors, 'uncaught errors on the page').toEqual([])
    })
  })
}

// A task (issue) gets files when it's made, from its Files section, and on a
// comment; all of them show on the task, at a desk and on a phone.
for (const device of [
  { name: 'desktop', use: { viewport: { width: 1280, height: 800 } } },
  { name: 'phone', use: { viewport: { width: 390, height: 844 }, hasTouch: true, isMobile: true } },
]) {
  test.describe(`task files on ${device.name}`, () => {
    test.use(device.use)

    test('attaches files to a task as it is made, later, and on a comment', async ({ page }) => {
      const errors: string[] = []
      page.on('pageerror', (error) => errors.push(error.message))
      await page.goto(`/projects/${seededValue('E2E_PROJECT_ID')}/work-items`)
      await page.getByRole('button', { name: 'New task' }).first().click()
      const dialog = page.getByRole('dialog', { name: 'New task' })
      await dialog.getByLabel('Title').fill(`Files on ${device.name}`)
      await dialog.locator('input[type="file"]').setInputFiles([{ name: 'spec.png', mimeType: 'image/png', buffer: PNG }])
      await expect(dialog.getByRole('list', { name: 'Files to attach' }).getByText('spec.png')).toBeVisible()
      await page.screenshot({ path: path.join(screenshotDir, `task-files-new-${device.name}.png`) })
      await dialog.getByRole('button', { name: 'Create task' }).click()
      await expect(dialog).toBeHidden()

      const filesSection = page.locator('section.aw-tsection', { has: page.getByRole('heading', { name: 'Attachments' }) })
      const picture = filesSection.getByRole('button', { name: 'Open spec.png' })
      await expect(picture).toBeVisible()
      // Even a minimum-sized thumbnail has its own target beside Remove.
      await picture.click()
      const viewer = page.getByRole('dialog', { name: 'spec.png' })
      await expect(viewer.getByRole('button', { name: 'Close' })).toBeFocused()
      await page.keyboard.press('Escape')
      await expect(picture).toBeFocused()
      await filesSection.locator('input[type="file"]').setInputFiles([
        { name: 'later.txt', mimeType: 'text/plain', buffer: Buffer.from('added later') },
      ])
      await expect(filesSection.getByRole('link', { name: 'Download later.txt' })).toBeVisible()

      const comment = page.getByRole('combobox', { name: 'Add a comment' })
      const composer = page.locator('.aw-composer', { has: comment })
      await composer.locator('input[type="file"]').setInputFiles([
        { name: 'log.txt', mimeType: 'text/plain', buffer: Buffer.from('a log') },
      ])
      await expect(composer.locator('.aw-upload.is-done')).toHaveCount(1)
      await comment.fill('Here is the log')
      // On a touch screen Enter makes a new line; the button sends.
      if (device.name === 'phone') await composer.getByRole('button', { name: 'Comment', exact: true }).click()
      else await comment.press('Enter')
      const posted = page.locator('.aw-msg, li, article', { hasText: 'Here is the log' }).last()
      await expect(posted.getByRole('link', { name: 'Download log.txt' })).toBeVisible()
      await filesSection.scrollIntoViewIfNeeded()
      const overflow = await page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth)
      expect(overflow).toBeLessThanOrEqual(0)
      await page.screenshot({ path: path.join(screenshotDir, `task-files-${device.name}.png`), fullPage: true })
      expect(errors, 'uncaught errors on the page').toEqual([])
    })
  })
}
