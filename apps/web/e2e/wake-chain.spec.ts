import { randomUUID } from 'node:crypto'
import path from 'node:path'

import { expect, test, type Page } from '@playwright/test'

import { screenshotDir, seededValue, storageStatePath, webOrigin } from './environment'
import { asAgent, workspaceId, writer } from './support/done'

// AWD-394: a message leads back to whoever started it, and two agents that
// keep waking each other are shown, stopped and let go on.

test.use({ storageState: storageStatePath })

/** At both widths, light and dark, when a person wants to look (E2E_LOOK). */
const shoot = async (page: Page, name: string) => {
  if (!process.env.E2E_LOOK) return
  for (const [width, height] of [[1440, 900], [390, 844]] as const) {
    await page.setViewportSize({ width, height })
    for (const scheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme: scheme })
      // Buttons and the sidebar ease into the new size and colors.
      await page.waitForTimeout(600)
      await page.screenshot({ path: path.join(screenshotDir, `${name}-${width}-${scheme}.png`) })
    }
  }
  await page.setViewportSize({ width: 1440, height: 900 })
  await page.emulateMedia({ colorScheme: 'light' })
}

test('agents that keep waking each other are shown, stopped and let go on', async ({ page, context, playwright }) => {
  const space = seededValue('E2E_PROJECT_ID')
  await page.goto(`/projects/${space}/tasks`)
  const { request, headers } = await writer(context, page)
  const workspace = await workspaceId(request)
  const bare = await playwright.request.newContext({ baseURL: webOrigin, storageState: { cookies: [], origins: [] } })
  const tag = randomUUID().slice(0, 4)
  const agent = async (name: string) => {
    const handle = `${name.toLowerCase()}-${tag}`
    const made = await request.post(`/api/v1/projects/${space}/external-agents`, {
      headers: headers(),
      data: { connectionName: `${name} runner`, displayName: name, handle, role: 'member', scopes: ['read', 'write'] },
    })
    expect(made.ok(), await made.text()).toBe(true)
    const body = (await made.json()) as { oneTimeCredential: { token: string }; connection: { actorId: string } }
    return { client: asAgent(bare, body.oneTimeCredential.token), id: body.connection.actorId, handle }
  }
  type Agent = Awaited<ReturnType<typeof agent>>
  const call = async (by: Agent, operation: string, input: Record<string, unknown>) => {
    const answer = await by.client.call(operation, input, workspace)
    expect(answer.outcome, `${operation}: ${JSON.stringify(answer)}`).toBe('ok')
    return answer.value as Record<string, unknown>
  }
  const wren = await agent('Wren')
  const rook = await agent('Rook')
  for (const one of [wren, rook]) await call(one, 'agent_settings_set', { agent: one.id, expectedVersion: (await call(one, 'agent_settings_get', { agent: one.id })).version, speaksUp: 'when_asked' })
  const made = await request.post(`/api/v2/w/${workspace}/ops/channel_create`, { headers: headers(randomUUID()), data: { projectId: space, name: `build-${tag}` } })
  const channel = ((await made.json()) as { value: { id: string } }).value.id
  for (const one of [wren, rook]) await call(one, 'channel_join', { channelId: channel })

  const answers = async (by: Agent, text: string) => {
    let requestId = ''
    await expect(async () => {
      requestId = ((await call(by, 'inbox_list', {})).requests as Array<{ requestId: string }>)[0]?.requestId ?? ''
      expect(requestId).not.toBe('')
    }).toPass()
    await call(by, 'reply_claim', { requestId })
    await call(by, 'reply_send', { requestId, text })
  }

  const asked = await request.post(`/api/v2/w/${workspace}/ops/message_send`, {
    headers: headers(randomUUID()),
    data: { conversationId: channel, content: { version: 1, nodes: [{ type: 'mention', actorId: wren.id }, { type: 'text', text: ' can you look at why the nightly build is slow?' }] } },
  })
  expect(asked.ok(), await asked.text()).toBe(true)
  await answers(wren, `The cache is cold every night. @${rook.handle} does the cleanup job clear it?`)
  await answers(rook, `It does, at 2 AM. @${wren.handle} should it run after the build instead?`)

  // An ordinary exchange says nothing about itself, and a message leads back.
  await page.goto(`/projects/${space}/channels/${channel}`)
  const message = page.getByRole('article').filter({ hasText: 'It does, at 2 AM.' })
  await expect(message).toBeVisible()
  await expect(page.getByText('keep waking each other')).toHaveCount(0)
  await message.hover()
  await message.getByRole('button', { name: 'More', exact: true }).click()
  await page.getByRole('menuitem', { name: 'What led to this' }).click()
  const dialog = page.getByRole('dialog', { name: 'What led to this' })
  const steps = dialog.getByRole('list').getByRole('listitem')
  await expect(steps).toHaveCount(3)
  await expect(steps.nth(0)).toContainText('Wren woke.')
  await expect(steps.nth(1)).toContainText('Rook woke. Wren named it.')
  await expect(steps.nth(2)).toContainText('Rook wrote this message.')
  await shoot(page, 'wake-chain-message')
  await dialog.getByRole('button', { name: 'Close' }).last().click()

  // They go on; the page says so as it happens.
  await answers(wren, `Yes, moving it. @${rook.handle} can you check the schedule?`)
  await answers(rook, `Checked. @${wren.handle} looks right to me, does it to you?`)
  await answers(wren, `It does. @${rook.handle} anything else?`)
  await answers(rook, `Nothing else. @${wren.handle} are you happy with it?`)
  await expect(page.getByText('Wren and Rook keep waking each other.')).toBeVisible()
  await shoot(page, 'wake-chain-circles')
  await page.getByRole('button', { name: 'See why' }).click()
  await expect(page.getByRole('dialog', { name: 'Who woke whom' }).getByRole('listitem')).toHaveCount(7)
  await shoot(page, 'wake-chain-all')
  await page.getByRole('dialog').getByRole('button', { name: 'Close' }).last().click()

  await page.getByRole('button', { name: 'Stop them' }).click()
  await expect(page.getByText(/stopped Wren and Rook\./)).toBeVisible()
  await shoot(page, 'wake-chain-stopped')
  expect((await call(wren, 'inbox_list', {})).requests).toEqual([])
  await page.getByRole('button', { name: 'Let them go on' }).click()
  await expect(page.getByText(/stopped Wren and Rook\./)).toHaveCount(0)
  await expect(async () => {
    expect((await call(wren, 'inbox_list', {})).requests).toHaveLength(1)
  }).toPass()

  // The agent's own page lists what woke it.
  await page.goto(`/messages/agents/${wren.id}`)
  const woke = page.getByRole('region', { name: 'What woke it' })
  await expect(woke.getByText('Rook named it.').first()).toBeVisible()
  await expect(woke.getByText('hasn’t answered yet')).toHaveCount(1)
  await woke.scrollIntoViewIfNeeded()
  await shoot(page, 'wake-chain-agent')
})
