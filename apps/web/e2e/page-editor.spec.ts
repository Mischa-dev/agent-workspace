import { expect, test } from '@playwright/test'

import { at } from './addresses'
import { storageStatePath } from './environment'
import { freshSpace, look } from './support/review'

// AWD-340: writing a page. "/" offers what can go in the page, each block
// has a menu (and a handle to drag where a pointer hovers), the page's
// headings are an outline to jump by, a part of a page has an address, and
// another page shows that part as it is now.

test.use({ storageState: storageStatePath, deviceScaleFactor: 2 })

test.beforeEach(async ({ page }) => {
  await page.addInitScript(() => {
    window.localStorage.setItem(
      'agent-workspace:appearance:v2',
      JSON.stringify({ theme: 'system', overrides: {}, density: 'comfortable', textSize: 'default' }),
    )
    // What "Copy link to this part" writes, kept where the walk can read it.
    Object.defineProperty(navigator, 'clipboard', {
      configurable: true,
      value: {
        writeText: (text: string) => {
          window.sessionStorage.setItem('walk:copied', text)
          return Promise.resolve()
        },
      },
    })
  })
})

test.beforeEach(async ({ page }) => {
  await page.addInitScript(() => {
    const w = window as unknown as { __log: string[] }
    w.__log = []
    const say = (text: string) => w.__log.push(`${Math.round(performance.now())} ${text}`)
    const name = (node: EventTarget | null) => (node instanceof HTMLElement ? `${node.tagName}.${node.className}`.slice(0, 40) : String(node))
    for (const kind of ['focusin', 'focusout', 'input', 'change']) document.addEventListener(kind, (event) => say(`${kind} ${name(event.target)}`), true)
    const push = history.replaceState.bind(history)
    history.replaceState = (...rest: Parameters<typeof history.replaceState>) => {
      say(`replace ${String(rest[2])}`)
      return push(...rest)
    }
    const ask = window.fetch.bind(window)
    window.fetch = async (...rest: Parameters<typeof fetch>) => {
      const input = rest[0]
      const url = (typeof input === 'string' ? input : input instanceof URL ? input.href : input.url).replace(/^https?:\/\/[^/]+/, '').slice(0, 90)
      try {
        const answer = await ask(...rest)
        say(`${answer.status} ${url}`)
        return answer
      } catch (error) {
        say(`LOST ${url}`)
        throw error
      }
    }
    let title: Element | null = null
    new MutationObserver(() => {
      const now = document.querySelector('.aw-task__title')
      if (now !== title) {
        say(now ? (title ? 'title replaced' : 'title appears') : 'title gone')
        title = now
      }
    }).observe(document, { childList: true, subtree: true })
  })
})

test.afterEach(async ({ page }, info) => {
  if (info.status === info.expectedStatus) return
  const seen = await page.evaluate(() => ({
    url: location.pathname,
    focus: document.activeElement?.outerHTML.slice(0, 160),
    toasts: [...document.querySelectorAll('[class*="toast"]')].map((node) => node.textContent).slice(0, 4),
    title: (document.querySelector('.aw-task__title') as HTMLTextAreaElement | null)?.value,
    saving: document.querySelector('.aw-task__saving')?.textContent,
    blocks: [...document.querySelectorAll('.aw-live__doc > *')].slice(0, 20).map((node) => `${node.tagName} ${node.getAttribute('data-block-id')} ${node.textContent?.slice(0, 24)}`),
    main: document.querySelector('main')?.textContent?.slice(0, 300),
    log: (window as unknown as { __log?: string[] }).__log?.slice(-70),
  })).catch((error: unknown) => String(error))
  console.log(`LOOK-DETAIL ${info.title} #${info.repeatEachIndex}\n${JSON.stringify(seen, null, 1)}\nLOOK-END`)
})

const BODY = [
  '# Launch plan',
  'What we ship in spring, and what could stop it.',
  '## Goals',
  'Ship the beta to forty teams.',
  '## Risks',
  'Two vendors are late.',
  '## Costs',
  'The budget holds if hosting stays flat.',
  ...Array.from({ length: 14 }, (_, index) => `Line ${index + 1} of the detail nobody reads twice.`),
].join('\n\n')

for (const width of [1440, 390] as const) {
  test(`A page is written with a slash menu, block menus, an outline and synced excerpts at ${width}px`, async ({ page }) => {
    test.setTimeout(180_000)
    await page.setViewportSize({ width, height: width === 390 ? 844 : 900 })
    const errors: string[] = []
    page.on('pageerror', (error) => errors.push(error.message))
    await page.goto('/')
    await expect(page.getByRole('heading', { level: 1 })).toBeVisible()
    const { op, projectId, tag } = await freshSpace(page, 'Writing')
    const made = await op('page_create', { projectId, title: `Launch ${tag}`, body: BODY })

    await page.goto(at(`/projects/${projectId}/pages/${made.id}`))
    const doc = page.locator('.aw-live__doc[contenteditable="true"]')
    await expect(doc).toBeVisible()
    await expect(doc.getByRole('heading', { name: 'Goals' })).toBeVisible()

    // The outline: beside the page where there is room, folded above it on a phone.
    const outline = page.getByRole('navigation', { name: 'On this page' })
    const toggle = outline.getByRole('button', { name: 'On this page' })
    if (width === 390) {
      await expect(toggle).toHaveAttribute('aria-expanded', 'false')
      await toggle.click()
    }
    await expect(toggle).toHaveAttribute('aria-expanded', 'true')
    await expect(outline.getByRole('button', { name: 'Launch plan' })).toBeVisible()
    await look(page, 'page-outline')
    await outline.getByRole('button', { name: 'Costs' }).click()
    await expect(doc.getByRole('heading', { name: 'Costs' })).toBeInViewport()
    await expect(outline.getByRole('button', { name: 'Costs' })).toHaveAttribute('aria-current', 'location')

    // "/" at the start of a new line offers what can go there; typing narrows it.
    await doc.getByText('Ship the beta to forty teams.').click()
    await page.keyboard.press('End')
    // The editor hears of the cursor's move a moment after the key: faster than anyone types, a walk gets ahead of it.
    await expect
      .poll(() =>
        page.evaluate(() => {
          const { editor } = document.querySelector('.aw-live__doc') as unknown as { editor: { state: { selection: { $from: { parentOffset: number; parent: { content: { size: number } } } } } } }
          const { $from } = editor.state.selection
          return $from.parentOffset === $from.parent.content.size
        }),
      )
      .toBe(true)
    await page.keyboard.press('Enter')
    await page.keyboard.type('/')
    const menu = page.getByRole('listbox', { name: 'Insert' })
    await expect(menu).toBeVisible()
    await expect(menu.getByRole('option', { name: 'Text' })).toHaveAttribute('aria-selected', 'true')
    await look(page, 'page-slash-menu')
    await page.keyboard.type('check')
    await expect(menu.getByRole('option')).toHaveCount(1)
    await page.keyboard.press('Enter')
    await expect(menu).toHaveCount(0)
    await page.keyboard.type('Book the venue')
    await expect(doc.locator('li.aw-md__task', { hasText: 'Book the venue' })).toBeVisible()
    // Arrows move the choice, and Escape leaves the "/" as text.
    await page.keyboard.press('Enter')
    await page.keyboard.press('Enter')
    await page.keyboard.type('/head')
    await page.keyboard.press('ArrowDown')
    await expect(menu.getByRole('option', { name: 'Heading 2' })).toHaveAttribute('aria-selected', 'true')
    await page.keyboard.press('Enter')
    await page.keyboard.type('Timeline')
    await expect(doc.getByRole('heading', { level: 2, name: 'Timeline' })).toBeVisible()
    await expect(outline.getByRole('button', { name: 'Timeline' })).toBeVisible()
    await page.keyboard.press('Enter')
    await page.keyboard.type('See 1/2 of it, and/or /')
    await expect(menu).toBeVisible()
    await page.keyboard.press('Escape')
    await expect(menu).toHaveCount(0)
    await expect(doc.getByText('See 1/2 of it, and/or /')).toBeVisible()

    // Every tool is in reach: at a desk none sits past the toolbar's edge
    // (Undo and Redo used to), and what goes into a page is one menu.
    const tools = page.getByRole('toolbar', { name: 'Formatting' })
    if (width === 1440) {
      // Typed a moment ago, so the page is unsaved or saving: the tools keep their room then too.
      const bar = page.locator('.aw-live__bar')
      const resting = (await bar.boundingBox())?.height ?? 0
      await page.keyboard.type(' ')
      expect(await tools.evaluate((strip) => strip.scrollWidth - strip.clientWidth)).toBeLessThanOrEqual(0)
      expect((await bar.boundingBox())?.height ?? 0).toBeLessThanOrEqual(resting)
      await expect(tools.getByRole('button', { name: 'Redo' })).toBeInViewport()
      await expect(page.locator('.aw-live__save')).toHaveText('Saved')
      expect(await tools.evaluate((strip) => strip.scrollWidth - strip.clientWidth)).toBeLessThanOrEqual(0)
      expect((await bar.boundingBox())?.height ?? 0).toBe(resting)
    }
    await tools.getByRole('button', { name: 'Insert', exact: true }).click()
    const insert = page.getByRole('menu', { name: 'Insert' })
    await expect(insert.getByRole('menuitem', { name: 'Embed…', exact: true })).toBeVisible()
    await expect(insert.getByRole('menuitem', { name: 'Add a picture or file…' })).toBeVisible()
    await look(page, 'page-insert-menu')
    await insert.getByRole('menuitem', { name: 'Divider' }).click()
    await expect(doc.locator('hr')).toHaveCount(1)

    // The block the cursor is in, from the toolbar: move it, turn it into something else.
    await doc.getByText('Two vendors are late.').click()
    await page.getByRole('button', { name: 'Block actions', exact: true }).click()
    const block = page.getByRole('menu', { name: 'Block' })
    await expect(block.getByRole('menuitemcheckbox', { name: 'Text' })).toHaveAttribute('aria-checked', 'true')
    await look(page, 'page-block-menu')
    await block.getByRole('menuitemcheckbox', { name: 'Quote' }).click()
    await expect(doc.locator('blockquote', { hasText: 'Two vendors are late.' })).toBeVisible()
    await page.getByRole('button', { name: 'Block actions', exact: true }).click()
    await block.getByRole('menuitem', { name: 'Move up' }).click()
    // The quote now sits above its heading.
    await expect(doc.locator('blockquote + h2')).toHaveText('Risks')
    await page.keyboard.press('Alt+Shift+ArrowDown')
    await expect(doc.locator('h2 + blockquote')).toHaveText('Two vendors are late.')

    if (width === 1440) {
      // Where a pointer hovers, a handle beside the block does the same, and drags it.
      const line = doc.getByText('The budget holds if hosting stays flat.')
      await line.scrollIntoViewIfNeeded()
      await line.hover()
      const handle = page.getByRole('button', { name: 'Block actions. Drag to move the block.' })
      await expect(handle).toBeVisible()
      await look(page, 'page-block-handle')
      await handle.click()
      await block.getByRole('menuitem', { name: 'Duplicate' }).click()
      await expect(doc.getByText('The budget holds if hosting stays flat.')).toHaveCount(2)
      await doc.getByText('The budget holds if hosting stays flat.').first().hover()
      await handle.click()
      await block.getByRole('menuitem', { name: 'Delete' }).click()
      await expect(doc.getByText('The budget holds if hosting stays flat.')).toHaveCount(1)
      // Dragged above "Line 1", it lands there.
      await doc.getByText('Line 3 of the detail nobody reads twice.').hover()
      await handle.dragTo(doc.getByText('Line 1 of the detail nobody reads twice.'), { targetPosition: { x: 40, y: 2 } })
      await expect(doc.locator('p', { hasText: /^Line \d+ of the detail/ }).first()).toHaveText('Line 3 of the detail nobody reads twice.')
    }

    // A part of the page has an address, once it is saved.
    await expect(page.locator('.aw-live__save')).toHaveText('Saved', { timeout: 20_000 })
    await doc.getByRole('heading', { name: 'Goals' }).click()
    await page.getByRole('button', { name: 'Block actions', exact: true }).click()
    await block.getByRole('menuitem', { name: 'Copy link to this part' }).click()
    await expect(page.getByText('Link copied')).toBeVisible()
    const copied = (await page.evaluate(() => window.sessionStorage.getItem('walk:copied'))) ?? ''
    const address = new URL(copied)
    expect(address.searchParams.get('block')).toBeTruthy()

    // Another page shows that part as it is now: the heading brings what is under it.
    const quoting = await op('page_create', {
      projectId,
      title: `Update ${tag}`,
      body: `This week’s goals, as the plan has them:\n\n[Goals](${address.pathname}${address.search} "embed")\n`,
    })
    await page.goto(at(`/projects/${projectId}/pages/${quoting.id}`))
    const excerpt = page.locator('.aw-excerpt')
    await expect(excerpt.getByRole('heading', { name: 'Goals' })).toBeVisible()
    await expect(excerpt.getByText('Ship the beta to forty teams.')).toBeVisible()
    await expect(excerpt.getByText('Book the venue')).toBeVisible()
    await expect(excerpt.getByText('Two vendors are late.')).toHaveCount(0)
    await expect(excerpt.getByRole('link', { name: `Launch ${tag}` })).toBeVisible()
    await look(page, 'page-synced-excerpt')

    // The source changes; the excerpt follows without a reload.
    const blocks = await op('page_blocks_get', { pageId: made.id })
    const goal = blocks.blocks.find((entry) => entry.preview?.startsWith('Ship the beta'))
    await op('page_update_blocks', { pageId: made.id, edits: [{ op: 'replace', blockId: goal?.id, hash: goal?.hash, markdown: 'Ship the beta to sixty teams.' }] })
    await expect(excerpt.getByText('Ship the beta to sixty teams.')).toBeVisible({ timeout: 20_000 })

    // The excerpt's link opens the source on that part, marked for a moment.
    await excerpt.getByRole('link', { name: `Launch ${tag}` }).click()
    await expect(page.locator('.aw-live__doc h2.aw-live__target')).toHaveText('Goals')
    await expect(page.locator('.aw-live__doc h2', { hasText: 'Goals' })).toBeInViewport()

    // The part is taken out of the source: the excerpt says so instead of showing something else.
    const again = await op('page_blocks_get', { pageId: made.id })
    const heading = again.blocks.find((entry) => entry.type === 'heading' && entry.preview?.includes('Goals'))
    await op('page_update_blocks', { pageId: made.id, edits: [{ op: 'delete', blockId: heading?.id, hash: heading?.hash }] })
    await page.goto(at(`/projects/${projectId}/pages/${quoting.id}`))
    await expect(page.getByText('was removed there.')).toBeVisible()
    await look(page, 'page-excerpt-gone')

    expect(errors).toEqual([])
  })

  test(`An old version shows what the page gained and lost since at ${width}px`, async ({ page }) => {
    test.setTimeout(120_000)
    await page.setViewportSize({ width, height: width === 390 ? 844 : 900 })
    await page.goto('/')
    await expect(page.getByRole('heading', { level: 1 })).toBeVisible()
    const { op, projectId, tag } = await freshSpace(page, 'Reviewing')
    const first = ['## Goals', 'Ship the beta to forty teams.', '## Risks', 'Two vendors are late.', 'The venue is not booked.'].join('\n\n')
    const second = ['## Goals', 'Ship the beta to sixty teams by June.', '## Risks', 'Two vendors are late.', '## Costs', 'Hosting stays flat.'].join('\n\n')
    const made = await op('page_create', { projectId, title: `Review ${tag}`, body: first })
    await op('page_update', { pageId: made.id, body: second, expectedVersion: made.version })

    await page.goto(at(`/projects/${projectId}/pages/${made.id}`))
    const history = page.getByRole('list', { name: 'Versions' })
    await history.getByRole('button', { name: 'View' }).click()
    const viewing = page.locator('.aw-memory__viewing')
    await expect(viewing.getByText('The venue is not booked.')).toBeVisible()
    await viewing.getByRole('radio', { name: 'Changes since' }).click()
    await expect(viewing.getByText('Since version 1: 2 parts added, 1 part removed, 1 part rewritten.')).toBeVisible()
    await expect(viewing.locator('ins', { hasText: 'sixty' })).toBeVisible()
    await expect(viewing.locator('del', { hasText: 'forty' })).toBeVisible()
    await expect(viewing.locator('[data-kind="removed"]', { hasText: 'The venue is not booked.' })).toBeVisible()
    await expect(viewing.locator('[data-kind="added"]', { hasText: 'Hosting stays flat.' })).toBeVisible()
    await viewing.scrollIntoViewIfNeeded()
    await look(page, 'page-version-changes')
  })
}
