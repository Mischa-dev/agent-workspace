import { randomUUID } from 'node:crypto'

import { expect, type APIRequestContext, type Page } from '@playwright/test'

import { workspaceHref } from '../src/app/href'
import { parseServerFrame } from '../src/realtime/live/protocol'
import { parseRealtimeEnvelope } from '../src/realtime/realtimeModel'
import { agentIn, sql } from './support/acceptance'
import { checkLayout, claim, live, test, wire } from './support/live-replies'
import { freshSpace } from './support/review'

async function direct(page: Page, bare: APIRequestContext, name: string) {
  const { op, projectId } = await freshSpace(page, 'Field notes')
  const peer = await agentIn(page, bare, projectId, name)
  const { conversation } = await op('conversation_start', { people: [peer.actorId] })
  await page.goto(workspaceHref('smoke-org', `/messages/${conversation.id}`))
  return { peer, dm: conversation.id, op, projectId }
}

async function say(page: Page, text: string) {
  const box = page.getByRole('combobox', { name: /^Message/ })
  await box.fill(text)
  await box.press('Enter')
  await expect(page.locator('.aw-msg:not(.is-pending)').filter({ hasText: text })).toBeVisible()
}

// Requests leave the delivery feed once claimed. The durable log still
// shows every ask, including a short-lived one.
function wakeIds(dm: string) {
  return sql(
    "SELECT thing_id FROM events WHERE type IN ('reply.requested', 'reply.followup') AND payload->>'conversationId' = :'dm' ORDER BY position",
    { dm },
  ).split('\n').filter(Boolean)
}

test('progress and a failed attempt stay on one ask, and the next owner message gets one answer', async ({ page, bare }) => {
  const socket = await wire(page)
  const { peer, dm, op, projectId } = await direct(page, bare, 'Kestrel')
  const outsider = await agentIn(page, bare, projectId, 'Swift')
  const { nextCursor: start } = await peer.done('event_list', {})
  // Delivery rechecks whether a request is still pending. Replay each
  // wake before claiming, then check the durable record after it closes.
  const wakes = async () => {
    const { events } = await peer.done('event_list', { cursor: start })
    return events.filter((event) => event.type === 'reply.requested' || event.type === 'reply.followup')
  }
  const delivered = async () => {
    await expect.poll(wakes).toHaveLength(1)
    const events = await wakes()
    expect(await wakes()).toEqual(events)
    expect(JSON.stringify((await outsider.done('event_list', {})).events)).not.toContain(dm)
    return events[0]
  }
  await say(page, 'Check the totals in the survey file.')
  const firstWake = await delivered()
  const first = await claim(peer)
  expect(first).toMatchObject({ askedByManager: true, managerConversationId: dm })
  const { request } = first
  const { requestId, generation } = request
  const row = live(page, peer)
  const report = { requestId, generation, status: 'Reading the survey', steps: [{ id: 'read', title: 'Open survey.csv' }] }
  const key = randomUUID()
  await peer.done('reply_progress_report', report, key)
  await peer.done('reply_progress_report', report, key)
  await expect(row.locator('[data-part="live-status"]')).toHaveCount(1)
  await expect(row).toContainText('1 step')
  await peer.done('reply_progress_report', { requestId, generation, status: 'The file is missing', steps: [{ id: 'read', state: 'failed' }] })
  await expect(row).toContainText('The file is missing')
  expect((await outsider.call('reply_work_get', { requestId })).outcome).toBe('not_found')
  expect((await outsider.call('reply_stream', { requestId, text: 'Wrong recipient' })).outcome).toBe('not_found')
  const reason = 'There is no survey file in this conversation.'
  const releaseKey = randomUUID()
  const release = () => peer.done('reply_release', { requestId, generation, reason }, releaseKey)
  const released = await release()
  await expect(row).toHaveCount(0)
  await expect(page.getByText(reason, { exact: false })).toBeVisible()
  expect((await peer.done('inbox_list', {})).requests).toEqual([])
  expect(await wakes()).toEqual([])
  expect((await peer.call('reply_stream', { requestId, generation, text: 'Too late' })).outcome).toBe('conflict')
  await checkLayout(page, 'reply-released')

  // A real follow-up, even if it repeats the failure, is still an ask.
  await say(page, 'The file is missing. Use the 12 paper forms instead.')
  const nextWake = await delivered()
  const { request: next } = await claim(peer)
  expect(next.requestId).not.toBe(requestId)
  expect(next.messageExcerpt).toContain('12 paper forms')
  // Late retries of the first attempt must not wake or finish the next one.
  expect(await release()).toEqual(released)
  await peer.done('reply_progress_report', report, key)
  expect(await wakes()).toEqual([])
  await expect(row).toHaveCount(1)
  await checkLayout(page, 'reply-follow-up')
  await expect(page.getByText(reason, { exact: false })).toHaveCount(0)
  await expect(page.getByRole('button', { name: 'Ask again' })).toHaveCount(0)
  const final = { requestId: next.requestId, generation: next.generation, text: 'All 12 forms are accounted for.' }
  const receipt = randomUUID()
  const sent = await peer.done('reply_send', final, receipt)
  expect(sent).toMatchObject({ status: 'replied', messageId: expect.any(String) })
  expect((await peer.done('reply_send', final, receipt)).messageId).toBe(sent.messageId)
  await expect.poll(() => socket.messages.has(sent.messageId!)).toBe(true)
  await expect(page.getByText(final.text, { exact: true })).toHaveCount(1)
  await expect(row).toHaveCount(0)
  const { messages } = await op('conversation_get', { conversationId: dm })
  expect(messages.filter((message) => message.authorId === peer.actorId).map((message) => message.id)).toEqual([sent.messageId])
  expect((await peer.done('inbox_list', {})).requests).toEqual([])

  const events = [firstWake, nextWake]
  const outside = JSON.stringify((await outsider.done('event_list', {})).events)
  for (const privateValue of [dm, requestId, next.requestId, reason, final.text]) expect(outside).not.toContain(privateValue)
  expect(events).toMatchObject([request, next].map((ask) => ({
    type: 'reply.requested', recipient: { accountId: peer.actorId }, data: { conversationId: dm, replyRequestId: ask.requestId },
  })))
  expect(await wakes()).toEqual([])
  expect(wakeIds(dm)).toEqual([requestId, next.requestId])
  expect(JSON.stringify(events)).not.toContain(reason)
})

test('interim notes stay in history through a handback, Ask again and Stop and send', async ({ page, bare }) => {
  const { peer } = await direct(page, bare, 'Lark')
  await say(page, 'Is there a consent form for each survey?')
  const { request: { requestId, generation } } = await claim(peer)
  const text = 'I found the survey index.'
  await peer.done('reply_send', { requestId, generation, text, final: false })
  const notes = page.locator('[data-part="agent-work"]')
  await expect(notes.getByText(text, { exact: true })).toBeVisible()
  await expect(live(page, peer).locator('[data-part="live-status"]')).toHaveCount(1)
  await checkLayout(page, 'reply-interim-active')
  await expect(notes.getByRole('button', { name: /Updates from Lark/ })).toHaveAttribute('aria-expanded', 'true')
  const reason = 'The consent forms are missing.'
  await peer.done('reply_release', { requestId, generation, reason })
  await expect(page.getByText(reason, { exact: false })).toBeVisible()
  await expect(live(page, peer)).toHaveCount(0)
  await expect(notes.getByText('Lark is working')).toHaveCount(0)
  const history = notes.getByRole('button', { name: /Lark worked/ })
  await expect(history).toHaveAttribute('aria-expanded', 'false')
  await checkLayout(page, 'reply-interim-failure')
  await history.click()
  await expect(notes.getByText(text, { exact: true })).toBeVisible()
  expect((await peer.done('inbox_list', {})).requests).toEqual([])
  await checkLayout(page, 'reply-interim-history')

  // The person retries the same ask. The first attempt's notes stay put
  // and even a late writer cannot append to the new generation.
  await page.getByRole('button', { name: 'Ask again' }).click()
  await expect(page.getByText(reason, { exact: false })).toHaveCount(0)
  const retry = (await claim(peer)).request
  expect(retry.requestId).toBe(requestId)
  expect(retry.generation).toBeGreaterThan(generation)
  expect((await peer.call('reply_stream', { requestId, generation, text: 'A stale draft' })).outcome).toBe('conflict')
  await peer.done('reply_stream', { requestId, generation: retry.generation, text: 'Checking the other folder' })
  await expect(live(page, peer)).toContainText('Checking the other folder')
  await checkLayout(page, 'reply-interim-retry')
  await expect(history).toHaveAttribute('aria-expanded', 'true')
  await expect(notes.getByText(text, { exact: true })).toBeVisible()
  await page.getByText('Stop and send', { exact: true }).click()
  const replacement = 'Stop the search. Just count the sites in the index.'
  await say(page, replacement)
  expect((await peer.done('reply_work_get', { requestId })).status).toBe('cancelled')
  expect((await peer.call('reply_send', { requestId, generation: retry.generation, text: 'A late answer' })).outcome).toBe('conflict')
  const fresh = (await claim(peer)).request
  expect(fresh.requestId).not.toBe(requestId)
  expect(fresh.messageExcerpt).toContain(replacement)
  const final = 'The index covers two sites.'
  await peer.done('reply_send', { requestId: fresh.requestId, generation: fresh.generation, text: final })
  await expect(page.getByText(final, { exact: true })).toHaveCount(1)
  await expect(live(page, peer)).toHaveCount(0)
  expect((await peer.done('inbox_list', {})).requests).toEqual([])
})

test('a resumed chat recovers a draft even if no more words arrive, then replaces it with the missed final answer', async ({ page, bare }) => {
  const socket = await wire(page)
  const { peer, dm, op } = await direct(page, bare, 'Finch')
  await say(page, 'Which two sites have sent their surveys?')
  const { request: { requestId, generation } } = await claim(peer)
  const row = live(page, peer)
  await expect(row).toBeVisible()
  const stream = (text: string) => peer.done('reply_stream', { requestId, generation, text })
  await stream('The first site is North')
  await expect(row.locator('.aw-live__words')).toHaveText('The first site is North')
  const draft = 'North and East have both sent their surveys 📋'
  const first = await socket.miss(async () => { await stream(draft) })
  // Drafts are ephemeral. The replay cannot contain them, so this has to
  // recover before any later frame, reload or conversation change.
  expect(JSON.stringify(first.events)).not.toContain(draft)
  await expect(row.locator('.aw-live__words')).toHaveText(draft)
  await expect(row.locator('[data-part="live-status"]')).toHaveCount(1)
  await checkLayout(page, 'reply-resumed')
  const longer = `${draft}. Checking totals…`
  await stream(longer)
  await expect(row.locator('.aw-live__words')).toHaveText(longer)

  const text = 'North sent 8 forms and East sent 4.'
  const receipt = randomUUID()
  let messageId: string | null | undefined
  const second = await socket.miss(async () => {
    const input = { requestId, generation, text }
    messageId = (await peer.done('reply_send', input, receipt)).messageId
    expect((await peer.done('reply_send', input, receipt)).messageId).toBe(messageId)
    // Wait until the write is in the durable log before the resume.
    await expect.poll(() => sql(
      "SELECT count(*) FROM events WHERE type = 'message.created' AND payload->>'messageId' = :'id' AND position IS NOT NULL",
      { id: String(messageId) },
    )).toBe('1')
  })
  expect(second.after).toBeGreaterThanOrEqual(first.position)
  expect(second.position).toBeGreaterThan(second.after)
  const missed = second.events.map(parseServerFrame).filter((frame) => frame?.type === 'event')
  let previous = second.after
  for (const frame of missed) {
    expect(BigInt(frame.position)).toBeGreaterThan(previous)
    previous = BigInt(frame.position)
  }
  expect(previous).toBeLessThanOrEqual(second.position)
  const messages = missed.filter((frame) => parseRealtimeEnvelope(frame.event)?.type === 'message.created')
  expect(messages).toHaveLength(1)
  const stored = sql("SELECT id FROM events WHERE type = 'message.created' AND position = :'position'", { position: messages[0].position })
  expect(parseRealtimeEnvelope(messages[0].event)).toMatchObject({ eventId: stored, conversationId: dm, payload: { messageId } })
  expect(socket.drafts.has(requestId)).toBe(true)
  await expect(row).toHaveCount(0)
  await expect(page.getByText(text, { exact: true })).toHaveCount(1)
  await expect(page.locator(`#message-${messageId}`)).toBeVisible()
  await expect(page.getByText(draft, { exact: false })).toHaveCount(0)
  const work = await op('reply_work_get', { requestId })
  expect(work).toMatchObject({ status: 'replied', replyMessageId: messageId })
  expect(work.draft).toBeFalsy()
  await page.reload()
  await expect(page.getByText(text, { exact: true })).toHaveCount(1)
  await expect(page.locator(`#message-${messageId}`)).toBeVisible()
  await expect(row).toHaveCount(0)
  const { messages: storedMessages } = await op('conversation_get', { conversationId: dm })
  expect(storedMessages.filter((message) => message.authorId === peer.actorId).map((message) => message.id)).toEqual([messageId])
  await checkLayout(page, 'reply-final')
  // Keep only positions and ids as evidence, never the live ticket.
  await test.info().attach('reply-continuity', {
    contentType: 'application/json',
    body: JSON.stringify({
      requestId, messageId, eventId: stored, eventPosition: messages[0].position,
      resumes: [first, second].map(({ after, position }) => ({ after: String(after), position: String(position) })),
    }, null, 2),
  })
})

test('an open step catches up after reconnect even when the count and state stay the same', async ({ page, bare }) => {
  const socket = await wire(page)
  const { peer } = await direct(page, bare, 'Pipit')
  await say(page, 'Check the site counts against the survey index.')
  const { request: { requestId, generation } } = await claim(peer)
  const row = live(page, peer)
  const report = (detail: string) => peer.done('reply_progress_report', {
    requestId, generation, status: 'Checking site counts',
    steps: [{ id: 'forms', title: 'Compare with index', kind: 'read', detail }],
  })
  await report('North sent 8 forms.')
  await row.getByRole('button', { name: /Checking site counts/ }).click()
  await row.getByRole('button', { name: /Compare with index/ }).click()
  await expect(row.getByText('North sent 8 forms.', { exact: true })).toBeVisible()
  const detail = 'North sent 8 forms. East sent 4.'
  const resume = await socket.miss(async () => { await report(detail) })
  expect(JSON.stringify(resume.events)).not.toContain(detail)
  await expect(row.getByText(detail, { exact: true })).toBeVisible()
  await expect(row.getByRole('button', { name: /Compare with index/ })).toHaveAttribute('aria-expanded', 'true')
  await expect(row).toContainText('1 step')
  await checkLayout(page, 'reply-resumed-step')
  const text = 'The index matches both sites.'
  await peer.done('reply_send', { requestId, generation, text })
  await expect(row).toHaveCount(0)
  await expect(page.getByText(text, { exact: true })).toHaveCount(1)
})

test('an agent error notice creates no ask and its retry leaves identical words from the owner alone', async ({ page, bare }) => {
  const { peer, dm } = await direct(page, bare, 'Osprey')
  const text = 'Error reading survey.csv. Retry with the local copy.'
  const key = randomUUID()
  // An adapter can post a normal message as well as report progress.
  // Whether this is an ask depends on the sender, never on a text prefix.
  const notify = () => peer.done('message_send', { conversationId: dm, text }, key)
  const notice = await notify()
  await expect(page.locator(`#message-${notice.messageId}`)).toContainText(text)
  expect((await peer.done('inbox_list', {})).requests).toEqual([])
  expect(wakeIds(dm)).toEqual([])

  const box = page.getByRole('combobox', { name: /^Message/ })
  await box.fill(text)
  await box.press('Enter')
  const owner = page.locator('.aw-msg.is-mine:not(.is-pending)').filter({ hasText: text })
  await expect(owner).toBeVisible()
  // A new post by an agent can close a pending ask. Replaying its old
  // notification must leave the person's newer request pending.
  expect((await notify()).messageId).toBe(notice.messageId)
  const { request, askedByManager } = await claim(peer)
  expect(askedByManager).toBe(true)
  await expect(owner).toHaveAttribute('id', `message-${request.messageId}`)
  expect(request.messageId).not.toBe(notice.messageId)
  const answer = 'The local copy contains 12 signed forms.'
  const sent = await peer.done('reply_send', { requestId: request.requestId, generation: request.generation, text: answer })
  await expect(page.locator(`#message-${sent.messageId}`)).toContainText(answer)
  await expect(page.getByText(answer, { exact: true })).toHaveCount(1)
  await expect(page.getByText(text, { exact: true })).toHaveCount(2)
  expect(wakeIds(dm)).toEqual([request.requestId])
  expect((await peer.done('inbox_list', {})).requests).toEqual([])
  await checkLayout(page, 'reply-owner-echo')
})
