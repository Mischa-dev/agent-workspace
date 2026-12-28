import { expect, test } from '@playwright/test'

import { seededValue, storageStatePath } from './environment'
import { reviewWriter } from './support/review'

test.use({ storageState: storageStatePath })

test('look: a task edit with no connection', async ({ page }) => {
  test.setTimeout(15 * 60_000)
  const projectId = seededValue('E2E_PROJECT_ID')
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
  await page.goto('/')
  await expect(page.getByRole('heading', { level: 1 })).toBeVisible()
  const { op } = await reviewWriter(page)
  const cdp = await page.context().newCDPSession(page)
  const slow = Number(process.env.SLOW ?? 1)
  for (let round = 0; round < 60; round += 1) {
    const before = `Edited on the train ${round}-${slow}`
    const after = `Kept on the device ${round}-${slow}`
    await page.goto(`/projects/${projectId}/work-items`)
    const made = (await op('task_create', { projectId, title: before })) as unknown as { workItemId: string }
    if (slow > 1) await cdp.send('Emulation.setCPUThrottlingRate', { rate: slow })
    await page.goto(`/projects/${projectId}/work-items/${made.workItemId}`)
    const title = page.getByRole('textbox', { name: 'Title' })
    await expect(title).toHaveValue(before)
    const refuse = (url: URL) => url.pathname.startsWith('/api/')
    await page.route(refuse, (route) => route.abort('internetdisconnected'))
    await page.evaluate(() => (window as unknown as { __log: string[] }).__log.push(`${Math.round(performance.now())} -- connection goes`))
    let ok = true
    try {
      await title.fill(after, { timeout: 10_000 })
      await title.blur({ timeout: 5_000 })
      await expect(page.getByText('Saved offline, sends when you’re back')).toBeVisible({ timeout: 5_000 })
      // Still there a little later, when what the page reads by itself has failed.
      await page.waitForTimeout(2_500)
      await expect(page.getByText('Saved offline, sends when you’re back')).toBeVisible({ timeout: 100 })
    } catch (error) {
      ok = false
      const seen = await page.evaluate(() => ({
        text: document.querySelector('main')?.textContent?.slice(0, 400),
        title: (document.querySelector('.aw-task__title') as HTMLTextAreaElement | null)?.value,
        saving: document.querySelector('.aw-task__saving')?.textContent,
        focus: document.activeElement?.tagName,
        url: location.pathname,
        log: (window as unknown as { __log: string[] }).__log.slice(-60),
      }))
      console.log(`LOOK-DETAIL ${String(error).split('\n')[0]}\n${JSON.stringify(seen, null, 1)}`)
    }
    console.log(`LOOK offline slow=${slow} round=${round} ok=${ok}`)
    await page.unroute(refuse)
    if (slow > 1) await cdp.send('Emulation.setCPUThrottlingRate', { rate: 1 })
    await page.evaluate(() => window.dispatchEvent(new Event('online')))
    await page.waitForTimeout(300)
  }
})
