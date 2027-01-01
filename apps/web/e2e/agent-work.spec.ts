import { randomUUID } from 'node:crypto'
import path from 'node:path'

import { expect, test } from '@playwright/test'

import { screenshotDir, seededValue, storageStatePath, webOrigin } from './environment'
import { asAgent, workspaceId, writer } from './support/done'

// AWD-338: an agent's work on a reply folds into one box under the ask,
// open while it works and closed once the answer comes; one quiet line says
// where the ask stands, with "Why?"; and each agent has one page with its
// settings.

test.use({ storageState: storageStatePath })

const shoot = async (page: import('@playwright/test').Page, name: string) => {
  if (!process.env.E2E_LOOK) return
  for (const scheme of ['light', 'dark'] as const) {
    await page.emulateMedia({ colorScheme: scheme })
    await page.screenshot({ path: path.join(screenshotDir, `${name}-${scheme}.png`), fullPage: true })
  }
}

test('an agent’s work folds into one box, and its page holds its settings', async ({ page, context, playwright }) => {
  const space = seededValue('E2E_PROJECT_ID')
  const channel = seededValue('E2E_CHANNEL_ID')
  await page.goto(`/projects/${space}/channels/${channel}`)
  const bare = await playwright.request.newContext({ baseURL: webOrigin, storageState: { cookies: [], origins: [] } })
  const { request, headers } = await writer(context, page)
  const workspace = await workspaceId(request)
  const tag = randomUUID().slice(0, 6)
  const agent = async (name: string) => {
    const made = await request.post(`/api/v1/projects/${space}/external-agents`, {
      headers: headers(),
      data: { connectionName: `${name} runner`, displayName: name, handle: name.toLowerCase(), role: 'member', scopes: ['read', 'write'] },
    })
    expect(made.ok(), await made.text()).toBe(true)
    const body = (await made.json()) as { oneTimeCredential: { token: string }; connection: { actorId: string } }
    return { client: asAgent(bare, body.oneTimeCredential.token), id: body.connection.actorId }
  }
  const call = async (client: ReturnType<typeof asAgent>, operation: string, input: Record<string, unknown>) => {
    const answer = await client.call(operation, input, workspace)
    expect(answer.outcome, JSON.stringify(answer)).toBe('ok')
    return answer.value as Record<string, unknown>
  }
  const mara = await agent(`Mara${tag}`)
  const rook = await agent(`Rook${tag}`)

  // Mara asks Rook by name; Rook picks it up and works in the thread the tag opens.
  await call(mara.client, 'message_send', { conversationId: channel, text: `@rook${tag} can you check why the build is red ${tag}?` })
  const inbox = await call(rook.client, 'inbox_list', {})
  const asked = (inbox.requests as Array<{ requestId: string }>)[0]
  const claimed = await call(rook.client, 'reply_claim', { requestId: asked.requestId })
  const held = claimed.request as { generation: number; replyConversationId?: string | null; conversationId: string }
  const thread = held.replyConversationId ?? held.conversationId
  const step = (text: string) =>
    call(rook.client, 'reply_send', { requestId: asked.requestId, generation: held.generation, text, final: false })
  await call(rook.client, 'reply_progress_report', { requestId: asked.requestId, generation: held.generation, status: 'Running the failing job' })
  await step(`Reading the failing job ${tag}.`)
  await step(`Running the tests locally ${tag}.`)

  await page.goto(`/projects/${space}/threads/${thread}`)
  const updates = page.getByRole('button', { name: new RegExp(`Updates from Rook${tag}.*2 steps`) })
  await expect(updates).toBeVisible()
  await expect(updates).toHaveAttribute('aria-expanded', 'true')
  await expect(page.getByText(`Rook${tag} is working`, { exact: true })).toHaveCount(0)
  await expect(page.locator('[data-part="live-status"]')).toHaveCount(1)
  await expect(page.locator('[data-part="live-status"]')).toContainText('Running the failing job')
  await expect(page.getByText(`Running the tests locally ${tag}.`)).toBeVisible()
  await shoot(page, 'agent-work-open')

  await call(rook.client, 'reply_send', { requestId: asked.requestId, generation: held.generation, text: `Fixed: a missing import ${tag}.` })
  await page.reload()
  const done = page.getByRole('button', { name: new RegExp(`Rook${tag} worked.*2 steps`) })
  await expect(done).toHaveAttribute('aria-expanded', 'false')
  await expect(page.getByText(`Reading the failing job ${tag}.`)).toHaveCount(0)
  await expect(page.getByText(`Fixed: a missing import ${tag}.`)).toBeVisible()
  await shoot(page, 'agent-work-closed')
  if (process.env.E2E_LOOK) {
    await page.setViewportSize({ width: 390, height: 844 })
    await page.reload()
    await expect(page.getByText(`Fixed: a missing import ${tag}.`)).toBeVisible()
    await shoot(page, 'agent-work-phone')
    await page.setViewportSize({ width: 1440, height: 900 })
  }

  // Rook's own page: its settings in one place, saved in place.
  await page.goto(`/messages/agents/${rook.id}`)
  await expect(page.getByRole('heading', { name: `Rook${tag}` })).toBeVisible()
  await expect(page.getByRole('radio', { name: /Part of the team/ })).toBeChecked()
  await shoot(page, 'agent-page')
  await page.getByRole('radio', { name: /Only when called/ }).check()
  await page.getByRole('radio', { name: /Only people/ }).check()
  await page.getByRole('button', { name: 'Save' }).click()
  await expect(page.getByText(`Rook${tag}’s settings saved`)).toBeVisible()
  const read = await call(rook.client, 'agent_settings_get', { agent: rook.id })
  expect(read.speaksUp).toBe('only_when_tagged')
  expect(read.whoCanAsk).toBe('people')
  if (process.env.E2E_LOOK) {
    await page.setViewportSize({ width: 390, height: 844 })
    await page.reload()
    await expect(page.getByRole('radio', { name: /Only when called/ })).toBeChecked()
    await shoot(page, 'agent-page-phone')
  }
})
