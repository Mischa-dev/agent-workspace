import { randomUUID } from 'node:crypto'
import { createServer } from 'node:http'
import path from 'node:path'

import { expect, test } from '@playwright/test'

import { ports, screenshotDir, seededValue, storageStatePath, webOrigin } from './environment'
import { asAgent, workspaceId, writer } from './support/done'

test.use({ storageState: storageStatePath })

test('Manage wakes saves, observes quietly, invites one reply and switches back to tags', async ({
  page,
  context,
  playwright,
}) => {
  test.setTimeout(120_000)
  await page.addInitScript(() => {
    window.localStorage.setItem(
      'agent-workspace:appearance:v2',
      JSON.stringify({ theme: 'system', overrides: {}, density: 'comfortable', textSize: 'default' }),
    )
  })
  const space = seededValue('E2E_PROJECT_ID')
  const room = seededValue('E2E_CHANNEL_ID')
  const { request, headers } = await writer(context, page)
  const workspace = await workspaceId(request)
  const tag = randomUUID().slice(0, 6)
  const bare = await playwright.request.newContext({ baseURL: webOrigin, storageState: { cookies: [], origins: [] } })
  const made = await request.post(`/api/v1/projects/${space}/external-agents`, {
    headers: headers(),
    data: { connectionName: 'Studio', displayName: 'Muse', handle: `muse-${tag}`, role: 'member', scopes: ['read', 'write'] },
  })
  expect(made.ok(), `Fixture returned ${made.status()}`).toBeTruthy()
  const { connection, oneTimeCredential } = await made.json()
  const agent = asAgent(bare, oneTimeCredential.token)
  type Wake = { id: string; chatWake: { connectionId: string; replyRequired: boolean } }
  const events: Wake[] = []
  const take = async (event: Wake, key: string) => {
    const response = await bare.post(`/api/v2/w/${workspace}/ops/agent_wake_claim`, {
      headers: { authorization: `Bearer ${oneTimeCredential.token}`, 'idempotency-key': key },
      data: { space, connectionId: event.chatWake.connectionId, eventId: event.id },
    })
    return { status: response.status(), retryAfter: response.headers()['retry-after'], body: await response.json() }
  }
  // Reproduce a fast receiver. Run pickup *inside* the POST handler,
  // before returning 202, with both an optional post and a required tag.
  const early = new Map<string, { key: string; result: Awaited<ReturnType<typeof take>> }>()
  const finishEarly = async (wake: Wake) => {
    const attempt = early.get(wake.id)!
    expect(attempt.result).toMatchObject({
      status: 503,
      retryAfter: '1',
      body: {
        outcome: 'temporarily_unavailable',
        code: 'delivery_pending',
        retryCategory: 'retry',
        details: { retryAfterSeconds: 1 },
      },
    })
    expect(attempt.result.body.value).toBeUndefined()
    // Acknowledge first. The worker retries only delivery_pending, never
    // a refusal. Reuse the request key for the whole handling attempt.
    for (let retry = 0; retry < 5; retry++) {
      await new Promise((resolve) => setTimeout(resolve, 1000))
      const result = await take(wake, attempt.key)
      if (result.body.code === 'delivery_pending') continue
      expect(result.body.outcome, JSON.stringify(result.body)).toBe('ok')
      expect(result.body.replayed).not.toBe(true)
      expect((await take(wake, randomUUID())).body.outcome).toBe('not_found')
      return result.body.value as { replyRequestId: string; replyRequired: boolean }
    }
    throw new Error('No confirmed delivery after five retries')
  }
  const receiver = createServer(async (req, res) => {
    let body = ''
    for await (const chunk of req) body += chunk
    const incoming: Wake[] = JSON.parse(JSON.parse(body).text).events
    for (const wake of incoming) {
      if (events.length < 2) {
        const key = randomUUID()
        early.set(wake.id, { key, result: await take(wake, key) })
      }
      events.push(wake)
    }
    res.writeHead(202).end()
  })
  await new Promise<void>((resolve) => receiver.listen(ports.server + 3, '127.0.0.1', resolve))
  try {
    const post = async (text: string, tagAgent = false) => {
      const sent = await request.post('/api/v2/ops/message_send', {
        headers: headers(randomUUID()),
        data: tagAgent
          ? {
              conversationId: room,
              content: {
                version: 1,
                nodes: [
                  { type: 'mention', actorId: connection.actorId },
                  { type: 'text', text },
                ],
              },
            }
          : { conversationId: room, text },
      })
      expect(sent.ok(), await sent.text()).toBeTruthy()
      return (await sent.json()).value.messageId as string
    }
    const home = `/w/smoke-org/settings/spaces/${space}/agents`
    const open = async () => {
      await page.goto(home)
      await page
        .getByRole('article')
        .filter({ hasText: `muse-${tag}` })
        .getByRole('button', { name: 'Manage wakes' })
        .click()
    }
    const dialog = page.getByRole('dialog', { name: 'How Muse gets work' })
    const scope = dialog.getByLabel('Chat in this project')
    const channel = dialog.getByLabel('Wake in #general')
    const save = async () => {
      const response = page.waitForResponse((r) => r.url().endsWith('/agent_wake_set'))
      await dialog.getByRole('button', { name: 'Save wake rules' }).click()
      const saved = await response
      expect(saved.ok(), await saved.text()).toBeTruthy()
      await expect(dialog.getByRole('button', { name: 'Save wake rules' })).toBeEnabled()
    }
    const activity = async (outcome: string) => {
      await dialog.getByRole('radio', { name: 'Activity' }).click()
      await expect(async () => {
        await dialog.getByRole('button', { name: 'Refresh' }).click()
        await expect(dialog.getByText(outcome).first()).toBeVisible({ timeout: 1000 })
      }).toPass({ timeout: 20_000 })
    }
    await open()
    await dialog.getByRole('button', { name: 'Set up a start call' }).click()
    await dialog.getByLabel('Address to call').fill(`http://127.0.0.1:${ports.server + 3}/start`)
    await dialog.getByLabel('Secret', { exact: true }).fill('local-fixture-only')
    await dialog.getByLabel('Start with required replies in this project').check()
    await dialog.getByRole('button', { name: 'Save start call' }).click()
    await scope.selectOption('future')
    const ceiling = dialog.getByLabel('Who can wake Muse across workspaces')
    await ceiling.selectOption('selected')
    await expect(dialog.getByRole('button', { name: 'Save wake rules' })).toBeDisabled()
    await ceiling.selectOption('team')
    const followUps = dialog.getByLabel('Follow direct replies in active threads')
    await expect(followUps).not.toBeChecked()
    await followUps.check()
    await dialog.getByText('Account guidance', { exact: true }).click()
    await dialog.getByLabel('Default response guidance').fill('Be concise.')
    await channel.selectOption('all')
    await dialog
      .getByLabel('Response guidance (optional)')
      .fill('Answer questions about releases. Stay quiet on progress updates.')
    await save()
    await page.reload()
    await open()
    await expect(scope).toHaveValue('future')
    await expect(channel).toHaveValue('all')
    await expect(followUps).toBeChecked()
    await expect(dialog.getByLabel('Who can wake Muse across workspaces')).toHaveValue('team')
    await expect(dialog.getByLabel('Untagged posts')).toHaveValue('observe')
    if (process.env.E2E_LOOK) {
      for (const width of [1440, 390]) {
        for (const colorScheme of ['light', 'dark'] as const) {
          await page.emulateMedia({ colorScheme })
          await page.setViewportSize({ width, height: width === 390 ? 844 : 1120 })
          await expect(dialog).toBeVisible()
          expect(await dialog.evaluate((el) => el.scrollWidth <= el.clientWidth)).toBeTruthy()
          await page.screenshot({ path: path.join(screenshotDir, `wakes-${width}-${colorScheme}.png`) })
        }
      }
    }
    const channelMessages = async () => {
      const listed = await agent.call('message_list', { spaceId: space, conversationId: room }, workspace)
      expect(listed.outcome).toBe('ok')
      return (listed.value as { messages: { id: string }[] }).messages.map((m) => m.id)
    }
    // message_list intentionally waits for older transactions to settle.
    // Include the person's own post in each baseline before comparing IDs.
    const snapshotAfter = async (id: string) => {
      await expect.poll(channelMessages, { timeout: 20_000 }).toContain(id)
      return channelMessages()
    }
    const beforePreviewId = await post('A quiet update')
    const beforePreview = await snapshotAfter(beforePreviewId)
    await activity('Would observe · no call sent')
    expect(await channelMessages()).toEqual(beforePreview)
    expect(events).toHaveLength(0)
    await dialog.getByRole('radio', { name: 'Chat rules' }).click()
    await dialog.getByLabel('Untagged posts').selectOption('useful')
    await save()
    await post('When is the next release?')
    await expect.poll(() => events.length, { timeout: 20_000 }).toBe(1)
    await activity('Delivered')
    const wake = events[0]
    expect(wake.chatWake.replyRequired).toBe(false)
    const input = { space, eventId: wake.id, connectionId: wake.chatWake.connectionId }
    const taken = await finishEarly(wake)
    expect(taken).toMatchObject({
      replyRequired: false,
      ownerGuidance: 'Be concise.',
      guidance: 'Answer questions about releases. Stay quiet on progress updates.',
    })
    const requestId = taken.replyRequestId
    const claimed = await agent.call('reply_claim', { requestId }, workspace)
    expect(claimed.outcome, JSON.stringify(claimed)).toBe('ok')
    const { generation } = (claimed.value as { request: { generation: number } }).request
    const sent = await agent.call(
      'reply_send',
      { requestId, generation, text: 'The next release is Monday.', final: true },
      workspace,
    )
    expect(sent.outcome, JSON.stringify(sent)).toBe('ok')
    await activity('Replied')
    await post(' Please check the timeline.', true)
    await expect.poll(() => events.length, { timeout: 20_000 }).toBe(2)
    const takeNext = async (index: number) => {
      let requestId = ''
      await expect(async () => {
        const result = await agent.call('agent_wake_claim', { ...input, eventId: events[index].id }, workspace)
        expect(result.outcome, JSON.stringify(result)).toBe('ok')
        requestId = (result.value as { replyRequestId: string }).replyRequestId
      }).toPass({ timeout: 10_000 })
      return { requestId }
    }
    // Hold a separate explicit ask open while consuming a quiet invitation.
    const direct = await finishEarly(events[1])
    expect(direct.replyRequired).toBe(true)
    const openAsk = { requestId: direct.replyRequestId }
    expect(events[1].chatWake.replyRequired).toBe(true)
    const beforePassId = await post('Another FYI')
    await expect.poll(() => events.length, { timeout: 20_000 }).toBe(3)
    const beforePass = await snapshotAfter(beforePassId)
    const optional = await takeNext(2)
    expect(optional.requestId).not.toBe(openAsk.requestId)
    const read = await agent.call('reply_claim', optional, workspace)
    expect(read.outcome, JSON.stringify(read)).toBe('ok')
    expect((await agent.call('reply_pass', optional, workspace)).outcome).toBe('ok')
    await activity('Passed quietly')
    expect(await channelMessages()).toEqual(beforePass)
    expect((await agent.call('reply_claim', openAsk, workspace)).outcome).toBe('ok')
    expect((await agent.call('reply_release', { ...openAsk, reason: 'Timeline unavailable' }, workspace)).outcome).toBe('ok')

    // The receiver accepted this call but hasn't consumed the event.
    const beforeDisableId = await post('Hold this invitation')
    await expect.poll(() => events.length, { timeout: 20_000 }).toBe(4)
    const held = { ...input, eventId: events[3].id }
    expect(events[3].chatWake.replyRequired).toBe(false)
    await activity('No pickup recorded')
    const beforeDisable = await snapshotAfter(beforeDisableId)
    if (process.env.E2E_LOOK) await page.screenshot({ path: path.join(screenshotDir, 'wakes-activity.png') })
    await dialog.getByRole('radio', { name: 'Chat rules' }).click()
    await followUps.uncheck()
    await channel.selectOption('tags')
    await save()
    for (let i = 0; i < 2; i++) {
      const refused = await agent.call('agent_wake_claim', held, workspace)
      expect(refused.outcome).toBe('not_found')
      expect(refused.value).toBeUndefined()
    }
    await activity('No pickup recorded')
    await expect(dialog.getByText('Passed quietly')).toHaveCount(1)
    expect(await channelMessages()).toEqual(beforeDisable)
    await post('Another update')
    await page.reload()
    await open()
    await expect(channel).toHaveValue('tags')
    await expect(followUps).not.toBeChecked()
    await expect(dialog.getByLabel('Untagged posts')).toHaveCount(0)
    // A required tag behind the disabled post proves the push cursor passed it.
    await post(' Can you check the release?', true)
    await expect.poll(() => events.length, { timeout: 20_000 }).toBe(5)
    expect(events[4].chatWake.replyRequired).toBe(true)
    const required = await takeNext(4)
    expect((await agent.call('reply_pass', required, workspace)).outcome).not.toBe('ok')
    const release = await agent.call('reply_release', { ...required, reason: 'Missing release notes' }, workspace)
    expect(release.outcome, JSON.stringify(release)).toBe('ok')
    await activity('Missing release notes')
    expect(events).toHaveLength(5)
    if (process.env.E2E_LOOK) await page.screenshot({ path: path.join(screenshotDir, 'wakes-results.png') })
    // A second space has one sender who isn't in this project. Set that
    // selection through the normal operation, then edit it here in the GUI.
    const op = async (name: string, data: Record<string, unknown>) => {
      const response = await request.post(`/api/v2/w/${workspace}/ops/${name}`, { headers: headers(randomUUID()), data })
      expect(response.ok(), `Fixture ${name} returned ${response.status()}`).toBeTruthy()
      return (await response.json()).value
    }
    const other = await op('space_create', { name: 'Outside sender', key: `WA${tag.toUpperCase()}` })
    const second = await request.post(`/api/v1/projects/${other.id}/external-agents`, {
      headers: headers(),
      data: { connectionName: 'Elsewhere', displayName: 'Elsewhere', handle: `else-${tag}`, role: 'member', scopes: ['read'] },
    })
    expect(second.ok()).toBeTruthy()
    const outside = (await second.json()).connection.actorId
    const connectionId = wake.chatWake.connectionId
    const elsewhere = await op('agent_wake_get', { space: other.id, connectionId })
    await op('agent_wake_set', {
      space: other.id,
      connectionId,
      expectedVersion: elsewhere.version,
      accountVersion: elsewhere.accountVersion,
      ceiling: { mode: 'selected', senders: [outside], guidance: '' },
    })
    await page.reload()
    await open()
    await expect(dialog.getByText(/Senders selected outside/)).toBeVisible()
    await expect(dialog.getByText(/Elsewhere/)).toHaveCount(0)
    await dialog.getByText('Account guidance', { exact: true }).click()
    await dialog.getByLabel('Default response guidance').fill('Keep this selection.')
    await save()
    const me = dialog.getByRole('checkbox', { name: /Smoke Tester/ })
    await me.check()
    await save()
    await me.uncheck()
    await save()
    await page.reload()
    await open()
    await expect(me).not.toBeChecked()
    await dialog.getByText('Account guidance · set', { exact: true }).click()
    await expect(dialog.getByLabel('Default response guidance')).toHaveValue('Keep this selection.')
    const retained = await op('agent_wake_get', { space: other.id, connectionId })
    expect(retained.senders).toContainEqual(expect.objectContaining({ id: outside, selected: true }))
    await dialog.getByRole('radio', { name: 'Setup & tasks' }).click()
    await dialog.getByRole('button', { name: 'Remove', exact: true }).click()
    await page
      .getByRole('dialog', { name: 'Remove the start call for Muse?' })
      .getByRole('button', { name: 'Remove start call' })
      .click()
    await expect(dialog.getByRole('button', { name: 'Set up a start call' })).toBeVisible()
  } finally {
    receiver.close()
    await bare.dispose()
  }
})
