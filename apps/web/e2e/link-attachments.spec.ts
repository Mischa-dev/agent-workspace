import { expect, test, type Page } from '@playwright/test'

import { spaceHref } from '../src/app/href'
import { at } from './addresses'
import { storageStatePath, webOrigin } from './environment'
import { look, reviewSpace } from './support/review'

// AWD-339: external links as attachments. An agent sends a message with a
// link, a person adds a link and a file from the composer's Attach menu,
// then attaches links to a task and a page, copies one and removes one, at a
// desk and on a phone, light and dark.

test.use({ storageState: storageStatePath })

const PLAN = 'https://docs.example.com/plan?view=board&q=release%20notes#goals'

test.beforeEach(async ({ page }) => {
  await page.addInitScript(() => {
    window.localStorage.setItem(
      'agent-workspace:appearance:v2',
      JSON.stringify({ theme: 'system', overrides: {}, density: 'comfortable', textSize: 'default' }),
    )
  })
})

async function addLink(page: Page, address: string, title?: string, shot?: string) {
  const dialog = page.getByRole('dialog', { name: 'Add a link' })
  await expect(dialog).toBeVisible()
  await expect(dialog.getByLabel('Address')).toBeFocused()
  await dialog.getByLabel('Address').fill(address)
  if (title) await dialog.getByLabel('Title (optional)').fill(title)
  if (shot) await look(page, shot)
  await dialog.getByRole('button', { name: 'Add link' }).click()
  await expect(dialog).toBeHidden()
}

for (const width of [1440, 390] as const) {
  test(`links travel with messages, tasks and pages at ${width}px`, async ({ page, playwright, context }) => {
    await context.grantPermissions(['clipboard-read', 'clipboard-write'], { origin: webOrigin })
    await page.setViewportSize({ width, height: width === 390 ? 844 : 900 })
    const errors: string[] = []
    page.on('pageerror', (error) => errors.push(error.message))
    const bare = await playwright.request.newContext({ baseURL: webOrigin, storageState: { cookies: [], origins: [] } })
    const { agent, op, projectId, tag, workspace } = await reviewSpace(page, bare)
    const { id: channelId } = await op('channel_create', { projectId, name: `launch-${tag}`, autoJoin: true })

    // An agent sends a link with its words, as a tool call would.
    const sent = await agent.call(
      'message_send',
      { conversationId: channelId, text: 'The release plan is ready for review.', links: [{ url: PLAN, title: 'Release plan' }] },
      workspace,
    ).finally(() => bare.dispose())
    expect(sent.outcome, sent.message).toBe('ok')

    await page.goto(spaceHref(projectId, `/channels/${channelId}`, 'smoke-org'))
    const agentMessage = page.locator('.aw-msg', { hasText: 'The release plan is ready for review.' })
    const planCard = agentMessage.getByRole('link', { name: /Release plan/ })
    await expect(planCard).toHaveAttribute('href', PLAN)
    await expect(planCard).toHaveAttribute('target', '_blank')
    await expect(agentMessage.getByText('docs.example.com', { exact: true })).toBeVisible()
    await agentMessage.getByRole('button', { name: 'Copy link to Release plan' }).click()
    await expect(page.getByText('Link copied')).toBeVisible()
    expect(await page.evaluate(() => navigator.clipboard.readText())).toBe(PLAN)

    // A person attaches a link and a file to one message from the Attach menu.
    await page.getByRole('button', { name: /^(Attach|Add to your message)$/ }).click()
    await page.getByRole('menuitem', { name: /link…$/i }).click()
    await addLink(page, 'status.example.org/incidents?since=2026-12-01', 'Status page', 'links-dialog')
    await page.locator('.aw-composer input[type="file"]').setInputFiles([
      { name: 'checklist.md', mimeType: 'text/markdown', buffer: Buffer.from('# Launch checklist\n') },
    ])
    await expect(page.getByRole('list', { name: 'Links to send' }).getByText('Status page')).toBeVisible()
    await expect(page.locator('.aw-upload.is-done')).toHaveCount(1)
    await look(page, `links-composer`)
    await page.getByRole('combobox', { name: /Message/ }).fill('Status and checklist for the launch.')
    await page.getByRole('button', { name: 'Send message', exact: true }).click()
    const mine = page.locator('.aw-msg:not(.is-pending)', { hasText: 'Status and checklist for the launch.' })
    await expect(mine.getByRole('link', { name: /Status page/ })).toHaveAttribute('href', 'https://status.example.org/incidents?since=2026-12-01')
    await expect(mine.getByRole('link', { name: 'Download checklist.md' })).toBeVisible()
    await look(page, `links-message`)

    // A task: the add row's attachment menu, then the Attachments section.
    const task = await op('task_create', { projectId, title: `Ship the launch ${tag}` })
    await page.goto(spaceHref(projectId, `/tasks/${task.workItemId}`, 'smoke-org'))
    await page.getByRole('button', { name: 'Attach a file or link' }).click()
    await page.getByRole('menuitem', { name: 'Link…' }).click()
    await addLink(page, 'https://tracker.example.com/board/7?filter=open#launch', 'Launch board')
    const attachments = page.locator('section', { has: page.locator(`[id="files-${task.workItemId}"]`) })
    await expect(attachments.getByRole('link', { name: /Launch board/ })).toBeVisible()
    await expect(attachments.getByText('tracker.example.com', { exact: true })).toBeVisible()
    await look(page, `links-task`)
    await attachments.getByRole('button', { name: 'Remove Launch board' }).click()
    const confirm = page.getByRole('dialog', { name: 'Remove Launch board?' })
    await confirm.getByRole('button', { name: 'Remove link' }).click()
    await expect(page.getByText('Link removed')).toBeVisible()
    await expect(page.getByRole('link', { name: /Launch board/ })).toHaveCount(0)

    // A page: its Links section.
    const made = await op('page_create', { projectId, title: `Runbook ${tag}`, body: 'Steps for launch day.' })
    await page.goto(spaceHref(projectId, `/pages/${made.id}`, 'smoke-org'))
    const section = page.getByRole('region', { name: 'Links' })
    await expect(section.getByText('Keep the docs, dashboards and sites this page relies on here.')).toBeVisible()
    await section.getByRole('button', { name: 'Add link' }).click()
    await addLink(page, 'grafana.example.net/d/launch?from=now-6h')
    await expect(section.getByRole('link', { name: /grafana\.example\.net\/d\/launch/ })).toBeVisible()
    await section.scrollIntoViewIfNeeded()
    await look(page, `links-page`)

    // Search finds the agent's link by its title.
    await page.goto(at(`/search?q=${encodeURIComponent('Release plan kind:link')}`))
    await expect(page.getByText('Link', { exact: true }).first()).toBeVisible()
    await look(page, `links-search`)

    expect(errors).toEqual([])
  })
}
