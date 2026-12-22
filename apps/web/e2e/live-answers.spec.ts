import { randomUUID } from 'node:crypto'
import path from 'node:path'

import { expect, test, type BrowserContext, type Page, type PlaywrightWorkerArgs } from '@playwright/test'

import { spaceHref } from '../src/app/href'
import { screenshotDir, seededValue, storageStatePath, webOrigin } from './environment'
import { asAgent, workspaceId, writer } from './support/done'

// AWD-350: in a DM with an agent, its answer appears as it is written with
// one line saying what it is doing; what it asks is answered with a button;
// a message sent meanwhile reaches it the way that was chosen; and the
// finished answer keeps the steps behind it, folded. Work it hands in is
// approved or sent back on a card, and it can be watched from Home and from
// the task it is on.

test.use({ storageState: storageStatePath })

/** With E2E_LOOK, the page as it stands: wide and phone-sized, light and dark. */
const shoot = async (page: Page, name: string) => {
  if (!process.env.E2E_LOOK) return
  for (const [width, height] of [[1440, 900], [390, 844]] as const) {
    await page.setViewportSize({ width, height })
    for (const scheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme: scheme })
      await page.waitForTimeout(250)
      await page.screenshot({ path: path.join(screenshotDir, `${name}-${width}-${scheme}.png`) })
    }
  }
  await page.setViewportSize({ width: 1440, height: 900 })
  await page.emulateMedia({ colorScheme: 'light' })
}

/** An agent of its own in the seeded project, its DM with the person signed in, and its calls. */
async function anAgent(page: Page, context: BrowserContext, playwright: PlaywrightWorkerArgs['playwright']) {
  const space = seededValue('E2E_PROJECT_ID')
  await page.goto('/')
  const bare = await playwright.request.newContext({ baseURL: webOrigin, storageState: { cookies: [], origins: [] } })
  const { request, headers } = await writer(context, page)
  const workspace = await workspaceId(request)
  const tag = randomUUID().slice(0, 6)
  const name = `Wren${tag}`
  const made = await request.post(`/api/v1/projects/${space}/external-agents`, {
    headers: headers(),
    data: { connectionName: `${name} runner`, displayName: name, handle: name.toLowerCase(), role: 'member', scopes: ['read', 'write'] },
  })
  expect(made.ok(), await made.text()).toBe(true)
  const { oneTimeCredential, connection } = (await made.json()) as { oneTimeCredential: { token: string }; connection: { actorId: string } }
  const client = asAgent(bare, oneTimeCredential.token)
  const call = async (operation: string, input: Record<string, unknown>) => {
    const answer = await client.call(operation, input, workspace)
    expect(answer.outcome, JSON.stringify(answer)).toBe('ok')
    return answer.value as Record<string, unknown>
  }
  type Asked = { requestId: string; status: string; whileWorking?: string | null; followsRequestId?: string | null }
  const asked = async (is: (row: Asked) => boolean) => {
    let found: Asked[] = []
    await expect
      .poll(async () => {
        found = ((await call('inbox_list', {})).requests as Asked[]).filter(is)
        return found.length
      })
      .toBe(1)
    return found[0]
  }
  const claimNext = async () => {
    const { requestId } = await asked((row) => row.status === 'pending')
    const claimed = await call('reply_claim', { requestId })
    return { requestId, excerpt: (claimed.request as { messageExcerpt: string }).messageExcerpt }
  }
  const opened = await request.post('/api/v1/direct/dms', { headers: headers(), data: { actorId: connection.actorId } })
  expect(opened.ok(), await opened.text()).toBe(true)
  const dm = ((await opened.json()) as { conversation: { id: string } }).conversation.id

  return { asked, call, claimNext, dm, headers, name, request, space, workspace }
}

test('an agent answers live, asks with buttons, and hears what is sent meanwhile', async ({ page, context, playwright }) => {
  test.setTimeout(process.env.E2E_LOOK ? 90_000 : 60_000)
  page.setDefaultTimeout(10_000)
  const { asked, call, claimNext, dm, name } = await anAgent(page, context, playwright)

  await page.goto(`/messages/${dm}`)
  const box = page.getByRole('combobox', { name: /^Message/ })
  const say = async (text: string) => {
    await box.fill(text)
    await page.keyboard.press('Enter')
    await expect(page.locator('.aw-msg').filter({ hasText: text })).toBeVisible()
  }
  await say('How did the release go? Clean up the old branches too.')
  const { requestId } = await claimNext()

  // One line while it works, opened to its steps.
  await call('reply_progress_report', {
    requestId,
    status: 'Reading the release notes',
    steps: [{ id: 't1', title: 'Read docs/releases.md', kind: 'read', detail: 'docs/releases.md' }],
  })
  const row = page.getByRole('article', { name: `${name} is answering` })
  await expect(row).toBeVisible()
  await expect(row).toContainText('Reading the release notes')
  await call('reply_progress_report', {
    requestId,
    status: 'Checking the error log',
    steps: [
      { id: 't1', state: 'done' },
      { id: 't2', title: 'grep -c ERROR server.log', kind: 'run', detail: 'grep -c ERROR server.log\n0' },
    ],
  })
  await expect(row).toContainText('2 steps')
  await row.getByRole('button', { name: /Checking the error log/ }).click()
  await expect(row.getByText('Read docs/releases.md')).toBeVisible()
  await shoot(page, 'live-steps')

  // Its words as they come, without a reload.
  await call('reply_progress_report', { requestId, steps: [{ id: 't2', state: 'done' }] })
  await call('reply_stream', { requestId, text: 'The release went out at **9:40** with no errors' })
  await expect(row).toContainText('The release went out at 9:40 with no errors')
  await call('reply_stream', {
    requestId,
    text: 'The release went out at **9:40** with no errors in the first hour.\n\n- Sign-in is a little faster\n- Nobody reported a problem\n\nFor the branches, I found four that',
  })
  await expect(row).toContainText('I found four that')
  await expect(row).toContainText('Writing')
  await shoot(page, 'live-words')

  // A question, answered with a button.
  const question = await call('request_create', {
    conversationId: dm,
    kind: 'approval',
    title: 'Delete 4 merged branches?',
    detail: '```\ngit push origin --delete fix-login new-sidebar old-search try-cache\n```',
    options: [
      { id: 'once', label: 'Allow once', style: 'approve' },
      { id: 'chat', label: 'Allow for this chat' },
      { id: 'always', label: 'Always allow' },
      { id: 'deny', label: 'Deny', style: 'deny' },
    ],
    context: { replyRequestId: requestId },
  })
  await expect(row).toContainText('Needs your answer')
  await expect(page.getByRole('heading', { name: 'Delete 4 merged branches?' })).toBeVisible()
  await shoot(page, 'live-question')
  await page.getByRole('button', { name: 'Allow once' }).click()
  await expect(page.getByText(/asked “Delete 4 merged branches\?”/)).toBeVisible()
  await expect(row).not.toContainText('Needs your answer')
  expect(((await call('request_get', { requestId: question.id })).request as { answer: { optionId: string } }).answer.optionId).toBe('once')

  // Sent while it works: one waits its turn, one reaches it now.
  await page.getByRole('radio', { name: 'Do next' }).check({ force: true })
  await say('Then write the changelog')
  await say('Keep try-cache, I still need it')
  await shoot(page, 'live-while-working')
  const steer = await asked((row) => Boolean(row.followsRequestId))
  expect(steer.whileWorking).toBe('steer')

  // The finished answer takes the row's place, its steps folded.
  await call('reply_send', { requestId, text: 'The release went out at **9:40** with no errors. I deleted three branches and kept `try-cache`.' })
  await expect(page.getByText('I deleted three branches')).toBeVisible()
  await expect(row).toHaveCount(0)
  const worked = page.getByRole('button', { name: /^Worked .*2 steps/ })
  await expect(worked).toHaveAttribute('aria-expanded', 'false')
  await worked.click()
  await expect(page.getByText('grep -c ERROR server.log').first()).toBeVisible()
  await shoot(page, 'live-done')

  // The one that waited is asked now.
  expect((await claimNext()).excerpt).toContain('Then write the changelog')
  await expect(row).toBeVisible()
  await row.getByRole('button', { name: `Stop ${name}` }).click()
  await expect(row).toHaveCount(0)
})

test('work handed in is sent back with words, watched from Home and approved on its task', async ({ page, context, playwright }) => {
  test.setTimeout(process.env.E2E_LOOK ? 120_000 : 60_000)
  page.setDefaultTimeout(10_000)
  const { call, claimNext, dm, headers, name, request, space, workspace } = await anAgent(page, context, playwright)
  const say = async (text: string) => {
    const sent = await request.post(`/api/v2/w/${workspace}/ops/message_send`, { headers: headers(randomUUID()), data: { conversationId: dm, text } })
    expect(sent.ok(), await sent.text()).toBe(true)
  }

  // In the chat: the card stands under the answer that holds the work.
  await say('Write a short welcome note for new members.')
  const first = await claimNext()
  await call('reply_progress_report', { requestId: first.requestId, steps: [{ id: 't1', title: 'Read the handbook', kind: 'read' }] })
  await call('reply_send', {
    requestId: first.requestId,
    text: 'The welcome note is ready.\n\n> Welcome! Start with the handbook, then say hello in #general.',
    review: { changes: ['A welcome note in two sentences', 'A link to the handbook at the top'] },
  })
  await page.goto(`/messages/${dm}`)
  const card = page.getByRole('region', { name: 'Ready for you to check' })
  await expect(card.getByRole('list', { name: 'What changed' })).toContainText('A link to the handbook at the top')
  await shoot(page, 'result-chat')
  await card.getByRole('button', { name: 'Send back' }).click()
  const words = card.getByRole('textbox', { name: 'What should change?' })
  await expect(words).toBeFocused()
  await words.fill('Say who to ask for help')
  await shoot(page, 'result-send-back')
  await card.getByRole('button', { name: 'Send back' }).click()
  await expect(page.getByText(/sent back “/)).toBeVisible()
  await expect(page.locator('.aw-msg').filter({ hasText: 'Sent back: Say who to ask for help' })).toBeVisible()

  // The agent hears it as the next message, and is watched from Home.
  const second = await claimNext()
  expect(second.excerpt).toContain('Say who to ask for help')
  await call('reply_progress_report', {
    requestId: second.requestId,
    status: 'Adding who to ask',
    steps: [{ id: 't1', title: 'Look up who runs onboarding', kind: 'search', state: 'done' }, { id: 't2', title: 'Rewrite the note', kind: 'edit' }],
  })
  await call('reply_stream', { requestId: second.requestId, text: 'Welcome! Start with the handbook, and ask **Dana** when' })
  await page.goto('/')
  await page.getByRole('region', { name: 'Working now' }).getByRole('button', { name: new RegExp(name) }).click()
  const watched = page.getByRole('article', { name: `${name}’s answer to you` })
  await expect(watched).toContainText('ask Dana when')
  await expect(watched).toContainText('Look up who runs onboarding')
  await shoot(page, 'watch-home')
  await watched.getByRole('textbox', { name: `Tell ${name} something` }).fill('Keep it to three lines')
  await watched.getByRole('button', { name: 'Send' }).click()
  await expect(watched).toContainText(`Sent to ${name}.`)
  await call('reply_send', { requestId: second.requestId, text: 'Welcome! Start with the handbook, and ask Dana when you are stuck.' })
  await expect(watched).toContainText(`${name} answered`)
  await shoot(page, 'watch-done')

  // On its task: finished for review, then approved.
  const made = await request.post(`/api/v2/w/${workspace}/ops/task_create`, { headers: headers(randomUUID()), data: { projectId: space, title: 'Put the note on the welcome page' } })
  expect(made.ok(), await made.text()).toBe(true)
  const { value } = (await made.json()) as { value: { workItemId: string } }
  const taskId = value.workItemId
  await call('task_claim', { taskId })
  await call('task_finish', { taskId, outcome: 'review', result: 'The note is at the top of the welcome page.', changes: ['The note is at the top', 'The old banner is gone'] })
  await page.goto(spaceHref(space, `/tasks/${taskId}`, 'smoke-org'))
  const onTask = page.getByRole('region').filter({ has: page.getByRole('list', { name: 'What changed' }) }).last()
  await expect(onTask).toContainText('The old banner is gone')
  await shoot(page, 'result-task')
  await onTask.getByRole('button', { name: 'Approve' }).click()
  await expect(page.getByRole('list', { name: 'What changed' })).toHaveCount(0)
})
