import { randomUUID } from 'node:crypto'

import { expect, type APIRequestContext, type Page } from '@playwright/test'

import { spaceHref, workspaceHref } from '../src/app/href'
import { agentIn } from './support/acceptance'
import { checkLayout, claim, live, test, type Peer } from './support/live-replies'
import { freshSpace } from './support/review'

/** Pick a real mention from the composer so the server sees a recipient. */
async function mention(page: Page, peer: Peer, text: string) {
  const box = page.getByRole('combobox', { name: /^Message/ })
  await box.fill(`@${peer.name}`)
  await page.getByRole('listbox', { name: 'People and agents' }).getByRole('option', { name: new RegExp(peer.name) }).click()
  await box.press('End')
  await page.keyboard.insertText(` ${text}`)
  await page.getByRole('button', { name: 'Send message', exact: true }).click()
  const message = page.locator('.aw-msg:not(.is-pending)').filter({ hasText: text })
  await expect(message).toBeVisible()
  return message
}

test.describe('on a phone', () => {
  test.use({ viewport: { width: 390, height: 844 }, hasTouch: true, isMobile: true })

  test('only the named group member is asked and only the addressee can answer its question', async ({ page, bare }) => {
    const { op, projectId } = await freshSpace(page, 'Survey review')
    const finch = await agentIn(page, bare, projectId, 'Goldfinch')
    const swift = await agentIn(page, bare, projectId, 'Swift')
    const { conversation } = await op('conversation_start', { name: 'Survey review', people: [finch.actorId, swift.actorId] })
    expect(conversation.kind).toBe('group')
    const group = conversation.id
    await page.goto(workspaceHref('smoke-org', `/messages/${group}`))
    const sent = await mention(page, finch, 'Which surveys can we include?')
    const { request, recentMessages } = await claim(finch)
    expect(request.mentioned).toBe(true)
    const owner = recentMessages.find((message) => message.id === request.messageId)!.authorId
    const { requestId, generation } = request
    expect((await swift.done('inbox_list', {})).requests).toEqual([])
    const row = live(page, finch)
    await finch.done('reply_progress_report', { requestId, generation, status: 'Checking all responses for missing consent forms' })
    await expect(row.locator('[data-part="live-status"]')).toHaveCount(1)
    await expect(sent.getByRole('list', { name: 'Replies' })).toHaveCount(0)
    await finch.done('reply_stream', { requestId, generation, text: 'There are 12 signed forms.' })
    await expect(row).toContainText('There are 12 signed forms.')
    const question = await finch.done('request_create', {
      conversationId: group, title: 'Include anonymous responses?', kind: 'question', audience: { accounts: [owner] },
      options: [{ id: 'signed', label: 'Signed only' }, { id: 'all', label: 'All responses' }],
    })
    await expect(row).toContainText('Needs your answer')
    expect(question.addressedAccounts).toEqual([owner])
    expect((await swift.done('request_get', { requestId: question.id })).mayAnswer).toBe(false)
    expect(await swift.call('request_respond', { requestId: question.id, optionId: 'all' })).toMatchObject({ outcome: 'invalid_request', field: 'requestId' })
    const pick = page.getByRole('button', { name: 'Signed only' })
    await expect(pick).toBeInViewport({ ratio: 1 })
    await expect(page.getByRole('button', { name: 'Send message', exact: true })).toBeInViewport({ ratio: 1 })
    await checkLayout(page, 'reply-group-question')
    await page.setViewportSize({ width: 320, height: 640 })
    await expect(row.getByRole('button', { name: `Stop ${finch.name}` })).toBeInViewport({ ratio: 1 })
    await expect(pick).toBeInViewport({ ratio: 1 })
    await expect(page.getByText('Stop and send', { exact: true })).toBeInViewport({ ratio: 1 })
    await checkLayout(page, 'reply-group-question')
    const doing = row.locator('.aw-live__doing')
    await expect(doing).toHaveText('Needs your answer')
    await expect.poll(() => doing.evaluate((element) => element.scrollWidth - element.clientWidth)).toBe(0)
    await page.setViewportSize({ width: 390, height: 844 })
    await pick.tap()
    await expect(row).not.toContainText('Needs your answer')
    const answer = (await finch.done('request_get', { requestId: question.id })).request
    expect(answer).toMatchObject({ answeredBy: owner, answer: { optionId: 'signed' } })
    const text = 'The report includes the 12 signed responses.'
    const result = await finch.done('reply_send', { requestId, generation, text, review: { changes: ['Excluded anonymous responses'] } })
    await expect(row).toHaveCount(0)
    await expect(page.getByText(text, { exact: true })).toHaveCount(1)
    const card = page.getByRole('region', { name: 'Ready for you to check' })
    await expect(card).toContainText('Excluded anonymous responses')
    await expect(card.getByRole('button', { name: 'Approve' })).toBeInViewport({ ratio: 1 })
    await checkLayout(page, 'reply-group-result')
    await card.getByRole('button', { name: 'Approve' }).tap()
    await expect(card).toHaveCount(0)
    expect((await finch.done('request_get', { requestId: result.reviewRequestId! })).request.answeredBy).toBe(owner)
    expect((await finch.done('inbox_list', {})).requests).toEqual([])
    expect((await swift.done('inbox_list', {})).requests).toEqual([])
  })
})

async function readers(page: Page, bare: APIRequestContext, projectId: string) {
  const peer = await agentIn(page, bare, projectId, 'Robin')
  const other = await agentIn(page, bare, projectId, 'Wren')
  return { peer, other }
}

test('a channel quote carries its file and mention, and a short answer quotes it in place', async ({ page, bare }) => {
  const { op, projectId } = await freshSpace(page, 'Site reports')
  const channel = await op('channel_create', { projectId, name: 'surveys' })
  const original = await op('message_send', { conversationId: channel.id, text: 'Survey deadline is Friday.' })
  const { peer, other } = await readers(page, bare, projectId)
  await page.goto(spaceHref(projectId, `/channels/${channel.id}`, 'smoke-org'))
  const origin = page.locator(`#message-${original.messageId}`)
  await origin.hover()
  await origin.getByRole('button', { name: 'Reply', exact: true }).click()
  const file = { name: 'forms.csv', mimeType: 'text/csv', buffer: Buffer.from('site,count\nNorth,8\nEast,4\n') }
  await page.locator('.aw-composer input[type="file"]').setInputFiles(file)
  await expect(page.getByRole('list', { name: 'Attached files' }).locator('.aw-upload.is-done')).toHaveCount(1)
  const message = await mention(page, peer, 'How many forms arrived on time?')
  await expect(message.locator('.aw-replyquote')).toContainText(original.text)
  const first = await claim(peer)
  const { requestId, generation } = first.request
  const asked = first.recentMessages.find((entry) => entry.id === first.request.messageId)
  expect(asked).toMatchObject({ replyToMessageId: original.messageId, attachments: [{ name: file.name, size: file.buffer.length }] })
  const source = await peer.done('file_get', { fileId: asked!.attachments![0].fileId })
  expect(source.text).toBe(file.buffer.toString())
  expect((await other.done('inbox_list', {})).requests).toEqual([])
  const row = live(page, peer)
  await peer.done('reply_stream', { requestId, generation, text: 'I counted 12 forms' })
  await expect(row).toContainText('I counted 12 forms')
  const uploaded = await peer.done('file_upload', { conversationId: channel.id, name: 'totals.txt', text: '12 forms\n' })
  const short = await peer.done('reply_send', { requestId, generation, place: 'channel', text: 'All 12 forms arrived on time.', attachmentIds: [uploaded.fileId] })
  const answer = page.locator(`#message-${short.messageId}`)
  await expect(answer.locator('.aw-replyquote')).toContainText('How many forms arrived on time?')
  await expect(row).toHaveCount(0)
  const href = await answer.getByRole('link', { name: 'Download totals.txt' }).getAttribute('href')
  expect(await (await page.request.get(href!)).text()).toBe('12 forms\n')
  const { messages } = await op('conversation_get', { conversationId: channel.id })
  expect(messages.filter((entry) => entry.authorId === peer.actorId).map((entry) => entry.id)).toEqual([short.messageId])
  await checkLayout(page, 'reply-channel-quote')
})

test('a longer channel answer moves into its thread with one status, steering and a separate queue', async ({ page, bare }) => {
  const { op, projectId } = await freshSpace(page, 'Site totals')
  const channel = await op('channel_create', { projectId, name: 'surveys' })
  const { peer, other } = await readers(page, bare, projectId)
  // Unnamed thread messages also invite agents set to join in. A member
  // who only speaks when asked should hear none of Robin's follow-ups.
  const { version } = await op('agent_settings_get', { agent: other.actorId })
  await op('agent_settings_set', { agent: other.actorId, expectedVersion: version, speaksUp: 'when_asked' })
  await page.goto(spaceHref(projectId, `/channels/${channel.id}`, 'smoke-org'))
  const message = await mention(page, peer, 'Break out the 12 forms by site and double-check them.')
  const { request } = await claim(peer)
  const thread = request.threadId!
  expect(thread).toBeTruthy()
  await expect(message).toHaveAttribute('id', `message-${request.messageId}`)
  const row = live(page, peer)
  const next = { requestId: request.requestId, generation: request.generation }
  await peer.done('reply_progress_report', { ...next, status: 'Comparing sites' })
  await expect(row).toContainText('Comparing sites')
  await peer.done('reply_send', { ...next, final: false, text: 'I found two sites.' })
  await message.hover()
  await message.getByRole('button', { name: 'Open thread', exact: true }).click()
  const panel = page.getByRole('complementary', { name: 'Thread', exact: true })
  await expect.poll(() => new URL(page.url()).searchParams.get('thread')).toBe(thread)
  await peer.done('reply_stream', { ...next, text: 'North has 8 and East has 4' })
  await expect(panel.locator('[data-part="live-answer"]')).toContainText('North has 8 and East has 4')
  await expect(row).toHaveCount(1)
  await expect(panel.locator('[data-part="live-status"]')).toHaveCount(1)
  const stop = page.getByRole('button', { name: `Stop ${peer.name}`, exact: true })
  await expect(stop).toHaveCount(1)
  await expect(message.getByRole('list', { name: 'Replies' })).toHaveCount(0)
  await expect(panel.getByText('Robin is working', { exact: true })).toHaveCount(0)
  await expect(panel.getByRole('button', { name: /Updates from Robin/ })).toHaveAttribute('aria-expanded', 'true')
  await checkLayout(page, 'reply-thread-open')
  await panel.getByRole('button', { name: 'Close thread' }).click()
  await expect(panel).toHaveCount(0)
  await expect(message.getByRole('button', { name: `Stop ${peer.name}` })).toBeVisible()
  await message.hover()
  await message.getByRole('button', { name: 'Open thread', exact: true }).click()
  await expect(panel.locator('[data-part="live-answer"]')).toContainText('North has 8 and East has 4')
  await expect(stop).toHaveCount(1)
  const editor = panel.getByRole('combobox', { name: 'Reply in thread' })
  await panel.getByText('Do next', { exact: true }).click()
  await editor.fill('Then send the total.')
  await editor.press('Enter')
  await expect(panel.locator('.aw-msg:not(.is-pending)').filter({ hasText: 'Then send the total.' })).toBeVisible()
  await expect(panel.getByRole('radio', { name: 'Tell it now' })).toBeChecked()
  await editor.fill('Show East first.')
  await editor.press('Enter')
  await expect(panel.locator('.aw-msg:not(.is-pending)').filter({ hasText: 'Show East first.' })).toBeVisible()
  const pending = (await peer.done('inbox_list', {})).requests.filter((ask) => ask.status === 'pending')
  expect(pending).toMatchObject([{ conversationId: thread, followsRequestId: next.requestId, whileWorking: 'steer' }])
  await checkLayout(page, 'reply-thread-steering')
  const reply = { ...next, text: 'East sent 4 forms and North sent 8.' }
  const receipt = randomUUID()
  const final = await peer.done('reply_send', reply, receipt)
  await expect(panel.locator(`#message-${final.messageId}`)).toContainText('East sent 4 forms and North sent 8.')
  await expect(row).toHaveCount(0)
  // A late retry for the old claim cannot eat the queued message.
  const queued = (await claim(peer)).request
  expect(queued.messageExcerpt).toContain('Then send the total.')
  expect(queued.followsRequestId).toBeFalsy()
  expect((await peer.done('reply_send', reply, receipt)).messageId).toBe(final.messageId)
  await peer.done('reply_send', { requestId: queued.requestId, generation: queued.generation, text: '12 forms total.' })
  await expect(panel.getByText('12 forms total.', { exact: true })).toHaveCount(1)
  await expect(panel.getByText(reply.text, { exact: true })).toHaveCount(1)
  expect((await peer.done('inbox_list', {})).requests).toEqual([])
  expect((await other.done('inbox_list', {})).requests).toEqual([])
  expect((await op('conversation_get', { conversationId: channel.id })).messages.map((m) => m.id)).not.toContain(final.messageId)
})
