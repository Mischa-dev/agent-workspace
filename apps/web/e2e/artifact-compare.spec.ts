import { expect, test, type Frame, type Page } from '@playwright/test'

import { spaceHref } from '../src/app/href'
import { ports, storageStatePath } from './environment'
import { APPEARANCE, teammate } from './support/acceptance'
import { axeFindings } from './support/accessibility'
import { freshSpace, look } from './support/review'

// Two artifacts, or two designs of one, side by side: chosen from an
// artifact, swapped, widened and changed without either frame losing its
// place; opened again from the address; and for someone who may open only
// one of them, that one and nothing about the other.

// One device pixel per pixel: the walk clicks inside artifacts' frames on
// another site (see artifacts.spec.ts).
test.use({ storageState: storageStatePath, deviceScaleFactor: 1 })

test.beforeEach(async ({ page }) => {
  await page.addInitScript(APPEARANCE)
})

/** A design with something to press, something to scroll, and an ear for anything another window sends it. */
function design(name: string, colour: string) {
  return `<!doctype html>
<html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1"><title>${name}</title>
<style>
  body { margin: 0; padding: 20px; font: 16px/1.5 system-ui, sans-serif; color: #1c1917; background: #fafaf9; }
  h1 { margin: 0 0 12px; padding: 16px; border-radius: 8px; color: #fff; background: ${colour}; font-size: 22px; }
  button { padding: 8px 14px; font: inherit; } li { padding: 10px 0; border-bottom: 1px solid #e7e5e4; }
</style></head>
<body><h1>${name}</h1><button type="button">Pressed 0 times</button>
<ol>${Array.from({ length: 40 }, (_, index) => `<li>${name}, step ${index + 1}</li>`).join('')}</ol>
<script>
  var times = 0
  document.querySelector('button').addEventListener('click', function (event) { event.target.textContent = 'Pressed ' + ++times + ' times' })
  window.heard = []
  window.addEventListener('message', function (event) { window.heard.push(String(event.data)) })
</script></body></html>`
}

const artifactFrames = (page: Page) => page.frames().filter((frame) => new URL(frame.url()).host === `localhost:${ports.server}`)
/** The one that is left after the other was closed. */
const alone = (page: Page, title: string) => page.frameLocator(`iframe[title="${title}"]`)
const inside = (page: Page, name: string) => page.frameLocator(`iframe[title^="${name}, "]`)

async function frameShowing(page: Page, heading: string): Promise<Frame> {
  for (const frame of artifactFrames(page)) if ((await frame.locator('h1').textContent()) === heading) return frame
  throw new Error(`No frame shows ${heading}`)
}
/** The sweep in accessibility.spec.ts opens only pages whose address needs no id, so this one is checked here. */
async function accessible(page: Page) {
  for (const colorScheme of ['dark', 'light'] as const) {
    await page.emulateMedia({ colorScheme })
    await expect(page.locator('html')).toHaveAttribute('data-theme', colorScheme === 'dark' ? 'quiet-dark' : 'quiet')
    expect(await axeFindings(page)).toEqual([])
  }
}
const scrolledTo = (frame: Frame) => frame.evaluate(() => Math.round(window.scrollY))
/** The left edge of a side on screen. */
const leftEdge = async (page: Page, region: RegExp) => (await page.getByRole('region', { name: region }).boundingBox())?.x ?? -1

async function seed(page: Page) {
  await page.goto('/')
  await expect(page.getByRole('heading', { level: 1 })).toBeVisible()
  const made = await freshSpace(page, 'Field app')
  const make = async (spaceId: string, title: string, colour: string) =>
    (await made.op('artifact_create', { spaceId, title, retention: 'kept', files: [{ path: 'index.html', text: design(title, colour) }] })).artifact
  const banner = await make(made.projectId, `Banner ${made.tag}`, '#b45309')
  const toast = await make(made.projectId, `Toast ${made.tag}`, '#0f766e')
  return { ...made, banner, make, toast, address: (id: string) => spaceHref(made.projectId, `/artifacts/${id}`, 'smoke-org') }
}

test('two artifacts side by side: chosen, swapped, widened, changed, reopened and closed', async ({ page }) => {
  test.setTimeout(180_000)
  await page.setViewportSize({ width: 1440, height: 900 })
  const errors: string[] = []
  page.on('pageerror', (error) => errors.push(error.message))
  const { address, banner, op, toast } = await seed(page)

  // From one artifact, another is found by name, with the keyboard.
  await page.goto(address(banner.id))
  await page.getByRole('button', { name: 'More actions' }).click()
  await page.getByRole('menuitem', { name: 'Compare with…' }).click()
  const picker = page.getByRole('dialog', { name: `Compare ${banner.title} with…` })
  const find = picker.getByRole('combobox', { name: 'Artifact or design' })
  await expect(find).toBeFocused()
  await expect(picker.getByRole('option', { name: toast.title })).toBeVisible()
  await look(page, 'compare-choose')
  await find.fill('toast')
  await find.press('Enter')
  await expect(page).toHaveURL(new RegExp(`/artifacts/${banner.id}/compare/${toast.id}$`))

  // Both run, next to each other.
  await expect(inside(page, banner.title).getByRole('heading', { name: banner.title })).toBeVisible()
  await expect(inside(page, toast.title).getByRole('heading', { name: toast.title })).toBeVisible()
  await inside(page, banner.title).getByRole('button').click()
  await inside(page, toast.title).getByRole('button').click()
  await inside(page, toast.title).getByRole('button').click()
  await look(page, 'compare-two')
  await accessible(page)

  // Each in a frame that only runs its scripts, and neither finds the other.
  for (const frame of await page.locator('iframe').all()) await expect(frame).toHaveAttribute('sandbox', 'allow-scripts')
  const left = await frameShowing(page, banner.title)
  const right = await frameShowing(page, toast.title)
  const reach = await left.evaluate(() => {
    const found = window.parent.length
    for (let index = 0; index < 5; index += 1) {
      try {
        ;(window.parent as unknown as Record<number, Window>)[index].postMessage('from next door', '*')
      } catch {
        // Nothing there to write to.
      }
    }
    let page = 'read'
    try {
      void window.parent.document.title
    } catch {
      page = 'blocked'
    }
    return { found, page }
  })
  expect(reach).toEqual({ found: 0, page: 'blocked' })
  // A message sent now arrives after any the neighbour managed to send.
  await right.evaluate(() => new Promise<void>((resolve) => {
    window.addEventListener('message', () => resolve(), { once: true })
    window.postMessage('own', '*')
  }))
  expect(await right.evaluate(() => (window as unknown as { heard: string[] }).heard.filter((data) => data === 'from next door'))).toEqual([])

  // Swapped: the sides trade places and neither loads again. What was pressed and where each was scrolled stay.
  await left.evaluate(() => window.scrollTo(0, 320))
  await page.getByRole('button', { name: 'Swap sides' }).click()
  await expect(page).toHaveURL(new RegExp(`/artifacts/${toast.id}/compare/${banner.id}$`))
  await expect(page.getByRole('status').filter({ hasText: `${toast.title} is on the left now` })).toBeAttached()
  expect(await leftEdge(page, /^Left: Toast/)).toBeLessThan(await leftEdge(page, /^Right: Banner/))
  await expect(inside(page, toast.title).getByRole('button')).toHaveText('Pressed 2 times')
  await expect(inside(page, banner.title).getByRole('button')).toHaveText('Pressed 1 times')
  expect(await scrolledTo(left)).toBe(320)

  // One made wider, with the keys and by dragging over the frames.
  const divider = page.getByRole('separator', { name: 'Width of the left one' })
  await divider.focus()
  await page.keyboard.press('Shift+ArrowRight')
  await expect(divider).toHaveAttribute('aria-valuenow', '58')
  await page.keyboard.press('Enter')
  await expect(divider).toHaveAttribute('aria-valuenow', '50')
  const line = await divider.boundingBox()
  if (!line) throw new Error('The divider is not on screen')
  await page.mouse.move(line.x + line.width / 2, line.y + 200)
  await page.mouse.down()
  await page.mouse.move(line.x - 250, line.y + 220, { steps: 8 })
  await page.mouse.up()
  expect(Number(await divider.getAttribute('aria-valuenow'))).toBeLessThan(35)
  await expect(inside(page, toast.title).getByRole('button')).toHaveText('Pressed 2 times')
  await look(page, 'compare-wider')
  await divider.dblclick()

  // The address holds both: a reload opens the same two on the same sides.
  await page.reload()
  await expect(page.getByRole('region', { name: `Left: ${toast.title}` })).toBeVisible()
  await expect(inside(page, banner.title).getByRole('heading', { name: banner.title })).toBeVisible()

  // Two designs of one artifact: the new one is followed, the first is kept beside it.
  await op('artifact_update', {
    artifactId: banner.id,
    expectedRevision: banner.revision,
    note: 'Calmer colour',
    files: [{ path: 'index.html', text: design(`${banner.title} calmer`, '#475569') }],
  })
  await expect(inside(page, banner.title).getByRole('heading', { name: `${banner.title} calmer` })).toBeVisible()
  await page.getByRole('button', { name: 'Change the left one' }).click()
  await page.getByRole('option', { name: /^Design 1 of Banner/ }).click()
  await expect(page).toHaveURL(new RegExp(`/artifacts/${banner.id}/compare/${banner.id}\\?design=1$`))
  await expect(page.getByRole('region', { name: `Left: ${banner.title}, design 1` })).toBeVisible()
  await expect(page.getByRole('region', { name: `Right: ${banner.title}, design 2` })).toBeVisible()
  await expect(page.locator(`iframe[title="${banner.title}, left"]`).contentFrame().getByRole('heading', { name: banner.title, exact: true })).toBeVisible()
  await expect(page.locator(`iframe[title="${banner.title}, right"]`).contentFrame().getByRole('heading', { name: `${banner.title} calmer` })).toBeVisible()
  await look(page, 'compare-designs')
  await accessible(page)
  // Another design is picked in place, and the list keeps the keyboard.
  const designs = page.getByRole('combobox', { name: 'Design of the right one' })
  await designs.focus()
  await designs.selectOption('1')
  await expect(page).toHaveURL(/\?design=1&otherDesign=1$/)
  await expect(designs).toBeFocused()
  await designs.selectOption('2')
  await expect(page).toHaveURL(/\?design=1$/)

  // Closing one goes on with the other, which keeps running with whatever was done in it, and another can join it.
  await page.locator(`iframe[title="${banner.title}, left"]`).contentFrame().getByRole('button').click()
  await page.getByRole('button', { name: 'Close the right one' }).click()
  await expect(page).toHaveURL(new RegExp(`/artifacts/${banner.id}/compare\\?design=1$`))
  await expect(alone(page, banner.title).getByRole('button')).toHaveText('Pressed 1 times')
  await expect(page.getByRole('region', { name: `${banner.title}, design 1`, exact: true })).toBeFocused()
  await look(page, 'compare-alone')
  await accessible(page)
  await page.getByRole('button', { name: 'Compare with…' }).click()
  await page.getByRole('option', { name: toast.title }).click()
  await expect(page).toHaveURL(new RegExp(`/artifacts/${banner.id}/compare/${toast.id}\\?design=1$`))
  await inside(page, toast.title).getByRole('button').click()
  await expect(inside(page, banner.title).getByRole('button')).toHaveText('Pressed 1 times')
  // The left one too, and with the same design on both sides.
  await page.getByRole('button', { name: 'Close the left one' }).click()
  await expect(page).toHaveURL(new RegExp(`/artifacts/${toast.id}/compare$`))
  await expect(alone(page, toast.title).getByRole('button')).toHaveText('Pressed 1 times')
  await page.goto(address(`${toast.id}/compare/${toast.id}`))
  await page.locator(`iframe[title="${toast.title}, right"]`).contentFrame().getByRole('button').click()
  await page.getByRole('button', { name: 'Close the left one' }).click()
  await expect(alone(page, toast.title).getByRole('button')).toHaveText('Pressed 1 times')
  await page.getByRole('link', { name: 'Open its page' }).click()
  await expect(page).toHaveURL(new RegExp(`/artifacts/${toast.id}$`))
  expect(errors).toEqual([])
})

test('someone who may open only one of the two sees that one and learns nothing of the other', async ({ browser, page }) => {
  test.setTimeout(180_000)
  const { make, op, projectId, tag, toast } = await seed(page)
  const closed = await op('space_create', { name: `Closed ${tag}`, key: `CL${tag.toUpperCase()}`, visibility: 'members' })
  const secret = await make(closed.id, `Layoff plan ${tag}`, '#991b1b')
  const mate = await teammate(browser, page, { width: 1440, height: 900 })
  await op('space_member_add', { spaceId: projectId, account: mate.actorId, role: 'member' })
  const answers: string[] = []
  mate.page.on('response', (response) => {
    if (response.url().includes('/api/')) void response.text().then((text) => answers.push(text), () => undefined)
  })

  // From the closed space's address too, which leads to the space they can open.
  for (const [space, path, side] of [
    [projectId, `/artifacts/${toast.id}/compare/${secret.id}`, 'Right'],
    [closed.id, `/artifacts/${secret.id}/compare/${toast.id}`, 'Left'],
  ] as const) {
    await mate.page.goto(spaceHref(space, path, 'smoke-org'))
    await expect(mate.page.getByRole('region', { name: `${side}: Not available` })).toBeVisible()
    await expect(mate.page).toHaveURL(new RegExp(`/s/${projectId}${path}$`))
    await expect(mate.page.getByRole('heading', { name: 'You can’t open this one' })).toBeVisible()
    await expect(inside(mate.page, toast.title).getByRole('heading', { name: toast.title })).toBeVisible()
    expect(artifactFrames(mate.page)).toHaveLength(1)
    await expect(mate.page.locator('html')).not.toContainText('Layoff plan')
    await expect(mate.page.locator('html')).not.toContainText(closed.name)
  }
  await look(mate.page, 'compare-one-hidden')
  // What can't be opened can't be gone on with, and choosing something else says nothing of it.
  await expect(mate.page.getByRole('button', { name: 'Close the right one' })).toHaveCount(0)
  await mate.page.getByRole('button', { name: 'Change the right one' }).click()
  await expect(mate.page.getByRole('dialog', { name: 'Compare with…' })).toBeVisible()
  await expect(mate.page.getByRole('option', { name: toast.title })).toBeVisible()
  await mate.page.keyboard.press('Escape')
  // The one that stays is gone on with.
  await mate.page.getByRole('button', { name: 'Close the left one' }).click()
  await expect(mate.page).toHaveURL(new RegExp(`/artifacts/${toast.id}/compare$`))
  expect(answers.length).toBeGreaterThan(5)
  expect(answers.filter((answer) => answer.includes('Layoff plan') || answer.includes(closed.name))).toEqual([])
  await mate.context.close()
})

test('on a phone one shows at a time, and each keeps its place', async ({ page }) => {
  test.setTimeout(120_000)
  await page.setViewportSize({ width: 390, height: 844 })
  const { address, banner, make, projectId, toast } = await seed(page)
  await page.goto(spaceHref(projectId, `/artifacts/${banner.id}/compare/${toast.id}`, 'smoke-org'))
  await expect(inside(page, banner.title).getByRole('heading', { name: banner.title })).toBeVisible()
  const first = page.getByRole('region', { name: `First: ${banner.title}` })
  const second = page.getByRole('region', { name: `Second: ${toast.title}` })
  await expect(first).toBeVisible()
  await expect(second).toBeHidden()
  await look(page, 'compare-phone-first')
  await accessible(page)

  await expect.poll(() => artifactFrames(page).length).toBe(2)
  const one = await frameShowing(page, banner.title)
  const two = await frameShowing(page, toast.title)
  await one.evaluate(() => window.scrollTo(0, 500))
  await page.getByRole('radio', { name: toast.title }).click()
  await expect(second).toBeVisible()
  await expect(first).toBeHidden()
  await inside(page, toast.title).getByRole('button').click()
  await two.evaluate(() => window.scrollTo(0, 900))
  await look(page, 'compare-phone-second')
  await page.getByRole('radio', { name: banner.title }).click()
  await expect(first).toBeVisible()
  expect(await scrolledTo(one)).toBe(500)
  await page.getByRole('radio', { name: toast.title }).click()
  expect(await scrolledTo(two)).toBe(900)
  await expect(inside(page, toast.title).getByRole('button')).toHaveText('Pressed 1 times')

  // Two with one title are told apart in the switch.
  const twin = await make(projectId, banner.title, '#475569')
  await page.goto(address(`${banner.id}/compare/${twin.id}`))
  await expect(page.getByRole('radio', { name: `First: ${banner.title}` })).toBeVisible()
  await expect(page.getByRole('radio', { name: `Second: ${banner.title}` })).toBeVisible()
})

test('the keyboard reaches another space’s artifacts, and an address follows where they are', async ({ page }) => {
  test.setTimeout(120_000)
  const { address, banner, make, op, projectId, tag } = await seed(page)
  const elsewhere = await op('space_create', { name: `Print ${tag}`, key: `PR${tag.toUpperCase()}` })
  const poster = await make(elsewhere.id, `Poster ${tag}`, '#4338ca')
  const empty = await op('space_create', { name: `Empty ${tag}`, key: `EM${tag.toUpperCase()}` })

  await page.goto(address(banner.id))
  await page.getByRole('button', { name: 'More actions' }).click()
  await page.getByRole('menuitem', { name: 'Compare with…' }).click()
  const find = page.getByRole('combobox', { name: 'Artifact or design' })
  await expect(find).toBeFocused()
  const from = page.getByRole('combobox', { name: 'Artifacts from' })
  await expect(from).toBeVisible()
  await page.keyboard.press('Tab')
  await expect(from).toBeFocused()
  await from.selectOption({ label: elsewhere.name })
  await expect(page.getByRole('option', { name: poster.title })).toBeVisible()
  await page.keyboard.press('Shift+Tab')
  await expect(find).toBeFocused()
  await page.keyboard.type('poster')
  await page.keyboard.press('Enter')
  await expect(page).toHaveURL(new RegExp(`/s/${projectId}/artifacts/${banner.id}/compare/${poster.id}$`))
  await expect(page.getByRole('dialog')).toHaveCount(0)
  await expect(inside(page, poster.title).getByRole('heading', { name: poster.title })).toBeVisible()

  // A space that holds neither leads to the one that holds the first.
  await page.goto(spaceHref(empty.id, `/artifacts/${banner.id}/compare/${poster.id}`, 'smoke-org'))
  await expect(page).toHaveURL(new RegExp(`/s/${projectId}/artifacts/${banner.id}/compare/${poster.id}$`))
  await expect(inside(page, banner.title).getByRole('heading', { name: banner.title })).toBeVisible()
})

test('losing a space takes its artifact off the screen at once, and leaves the other running', async ({ browser, page }) => {
  test.setTimeout(180_000)
  const { make, op, projectId, tag, toast } = await seed(page)
  const closing = await op('space_create', { name: `Closing ${tag}`, key: `CL${tag.toUpperCase()}`, visibility: 'members' })
  const plan = await make(closing.id, `Move plan ${tag}`, '#991b1b')
  const mate = await teammate(browser, page, { width: 1440, height: 900 })
  for (const spaceId of [projectId, closing.id]) await op('space_member_add', { spaceId, account: mate.actorId, role: 'member' })

  await mate.page.goto(spaceHref(projectId, `/artifacts/${toast.id}/compare/${plan.id}`, 'smoke-org'))
  await expect(inside(mate.page, plan.title).getByRole('heading', { name: plan.title })).toBeVisible()
  await inside(mate.page, toast.title).getByRole('button').click()
  // What was said of it is taken back too.
  await mate.page.getByRole('button', { name: 'Swap sides' }).click()
  await expect(mate.page.getByRole('status').filter({ hasText: plan.title })).toBeAttached()
  // And from an address in the space they lose.
  const there = await mate.context.newPage()
  await there.goto(spaceHref(closing.id, `/artifacts/${plan.id}/compare/${toast.id}`, 'smoke-org'))
  await expect(inside(there, plan.title).getByRole('heading', { name: plan.title })).toBeVisible()
  // Every name the side has from here on.
  await mate.page.evaluate(() => {
    const side = document.querySelector('[aria-label^="Left: "]')
    const names: string[] = []
    Object.assign(window, { names })
    if (side) new MutationObserver(() => names.push(side.getAttribute('aria-label') ?? '')).observe(side, { attributeFilter: ['aria-label'] })
  })

  await op('space_member_remove', { spaceId: closing.id, account: mate.actorId })
  await expect(mate.page.getByRole('region', { name: 'Left: Not available' })).toBeVisible()
  await expect(there.getByRole('region', { name: 'Left: Not available' })).toBeVisible()
  await expect(there).toHaveURL(new RegExp(`/s/${projectId}/artifacts/${plan.id}/compare/${toast.id}$`))
  for (const tab of [mate.page, there]) {
    await expect(tab.locator('html')).not.toContainText(plan.title)
    expect(artifactFrames(tab)).toHaveLength(1)
  }
  await expect(inside(mate.page, toast.title).getByRole('button')).toHaveText('Pressed 1 times')
  await mate.page.getByRole('button', { name: 'Change the right one' }).click()
  await expect(mate.page.getByRole('dialog', { name: 'Compare with…' })).toBeVisible()
  const names = await mate.page.evaluate(() => (window as unknown as { names: string[] }).names)
  expect(names).toContain('Left: Not available')
  expect(names.filter((name) => name.includes(plan.title))).toEqual([])
  await mate.context.close()
})

test('a design can’t take the comparison away, and opens its source in a tab of its own after a click', async ({ page }) => {
  test.setTimeout(120_000)
  const { address, op, projectId, tag, toast } = await seed(page)
  const sheet = await op('sheet_create', { projectId, name: `Numbers ${tag}`, cells: [{ cell: 'A1', input: '7' }] })
  const title = `Pushy ${tag}`
  const pushy = (
    await op('artifact_create', {
      spaceId: projectId,
      title,
      retention: 'kept',
      manifest: { bindings: [{ name: 'numbers', source: { kind: 'sheet_range', sheetId: sheet.id, range: 'A1:A1' } }] },
      files: [{
        path: 'index.html',
        text: `<!doctype html><html lang="en"><head><meta charset="utf-8"><title>${title}</title><script src="_aw/host.js"></script></head>
<body><h1>${title}</h1><button type="button">Open the numbers</button>
<script>
  function open() { return workspace.open('numbers').then(function () { return 'opened' }, function (error) { return error.code }) }
  workspace.ready().then(open).then(function (said) { console.log('unasked: ' + said) })
  document.querySelector('button').addEventListener('click', open)
</script></body></html>`,
      }],
    })
  ).artifact
  const here = address(`${pushy.id}/compare/${toast.id}`)
  // Heard from the console: looking into the page counts as a gesture to the browser.
  const unasked = page.waitForEvent('console', (message) => message.text().startsWith('unasked: '))
  await page.goto(here)
  expect((await unasked).text()).toBe('unasked: needs_click')
  expect(page.context().pages()).toHaveLength(1)
  await expect(page).toHaveURL(new RegExp(`${here}$`))
  // A click next door isn't one here.
  await inside(page, toast.title).getByRole('button').click()
  const pushing = await frameShowing(page, title)
  expect(await pushing.evaluate(() => (window as unknown as { open: () => Promise<string> }).open())).toBe('needs_click')

  const opened = page.waitForEvent('popup')
  await inside(page, title).getByRole('button').click()
  const tab = await opened
  await expect(tab).toHaveURL(new RegExp(sheet.id))
  await expect(page).toHaveURL(new RegExp(`${here}$`))
  await expect(inside(page, toast.title).getByRole('button')).toHaveText('Pressed 1 times')
})
