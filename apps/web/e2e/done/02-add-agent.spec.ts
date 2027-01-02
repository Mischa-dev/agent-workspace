import { randomUUID } from 'node:crypto'

import { expect, test } from '@playwright/test'

import { storageStatePath, webOrigin } from '../environment'
import { asAgent, workspaceId, writer } from '../support/done'

// Test for "done", item 2: add an agent from Agents, "Add an agent":
//   - one you run yourself: name it and paste what you're given into it; it
//     is added once it has answered a hello;
//   - one on a computer you linked, which signs it in by itself. That needs
//     a running computer; awd351_connect_agents.rs drives it end to end.
//   - this server's assistant, added at once.

test.use({ storageState: storageStatePath })

test('add an agent you run, which is done when it says hello, and this server’s assistant in one click', async ({ page, context, playwright }) => {
  const tag = randomUUID().slice(0, 6)
  await page.goto('/w/smoke-org/messages/agents')
  await page.getByRole('link', { name: 'Add an agent' }).click()

  await page.getByRole('button', { name: 'Choose the app' }).click()
  await page.getByLabel('Name').fill(`Runner ${tag}`)
  await expect(page.getByLabel('Handle')).toHaveValue(`runner-${tag}`)
  await page.getByLabel('App', { exact: true }).selectOption({ label: 'I’ll connect it myself with a token' })
  await page.getByRole('button', { name: `Add Runner ${tag}` }).click()
  await expect(page.getByText('Waiting for it to sign in')).toBeVisible()

  // It signs in with what the page shows, hears the hello and answers it.
  const given = (await page.getByLabel('Its sign-in').textContent()) ?? ''
  const token = /^AGENT_WORKSPACE_TOKEN=(\S+)$/m.exec(given)?.[1] ?? ''
  expect(token).not.toBe('')
  const { request, headers } = await writer(context, page)
  const workspace = await workspaceId(request)
  const bare = await playwright.request.newContext({ baseURL: webOrigin, storageState: { cookies: [], origins: [] } })
  try {
    const agent = asAgent(bare, token)
    const inbox = (await agent.call('inbox_list', {}, workspace)) as { value?: { requests: { requestId: string }[] } }
    const requestId = inbox.value?.requests[0]?.requestId ?? ''
    const claim = (await agent.call('reply_claim', { requestId }, workspace)) as { value?: { request: { generation: number } } }
    const sent = await agent.call('reply_send', { requestId, generation: claim.value?.request.generation, text: 'Hello!' }, workspace)
    expect(sent.outcome, sent.message).toBe('ok')
  } finally {
    await bare.dispose()
  }
  await expect(page.getByText(`Runner ${tag} said hello`)).toBeVisible()
  await page.getByRole('link', { name: `Message Runner ${tag}` }).click()
  await expect(page.getByRole('combobox', { name: `Message Runner ${tag}` })).toBeVisible()

  // This server's assistant thinks with the workspace's model: give it one.
  const set = await request.post(`/api/v2/w/${workspace}/ops/setting_update`, {
    headers: headers(randomUUID()),
    data: { key: 'ai.provider', scope: 'workspace', value: 'fake' },
  })
  expect(set.ok(), await set.text()).toBe(true)
  await page.goto('/w/smoke-org/messages/agents/new')
  const offer = page.getByRole('listitem').filter({ hasText: 'This server' }).first()
  await offer.getByRole('button', { name: 'Add' }).click()
  await expect(page.getByText(/^Added /).first()).toBeVisible()
})
