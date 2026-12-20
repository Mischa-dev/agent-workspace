import { randomUUID } from 'node:crypto'

import { expect, type APIRequestContext, type Page } from '@playwright/test'

import type { Envelope, Operations, OpName } from '../../src/api/generated/operations'
import { spaceHref } from '../../src/app/href'
import { at } from '../addresses'
import { screenshotDir } from '../environment'
import { asAgent, workspaceId, writer } from './done'

/** Preserve scroll, focus and the visible bars across both color schemes. */
export async function look(page: Page, name: string, drawn?: () => Promise<void>) {
  await page.evaluate(() => document.fonts.ready)
  for (const scheme of ['light', 'dark'] as const) {
    await page.emulateMedia({ colorScheme: scheme })
    await expect(page.locator('html')).toHaveAttribute('data-theme', scheme === 'dark' ? 'quiet-dark' : 'quiet')
    // Something drawn again for the scheme (a picture the server makes) is waited for.
    await drawn?.()
    await page.screenshot({ path: `${screenshotDir}/review/${name}-${page.viewportSize()?.width}-${scheme}.png`, animations: 'disabled' })
    await expect.poll(() => page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth)).toBeLessThanOrEqual(1)
  }
}

/** The signed-in reader can seed the workspace's own pages or a separate space. */
export async function reviewWriter(page: Page) {
  const tag = randomUUID().slice(0, 6)
  const { request, headers } = await writer(page.context(), page)
  const workspace = await workspaceId(request)
  async function op<N extends OpName>(name: N, data: Operations[N]['input']) {
    const response = await request.post(`/api/v2/w/${workspace}/ops/${name}`, { headers: headers(randomUUID()), data })
    const answer = (await response.json()) as Envelope<Operations[N]['output']>
    if (answer.outcome !== 'ok') throw new Error(`${name}: ${answer.message}`)
    return answer.value
  }
  return { headers, op, tag, workspace }
}

/** Each walk starts from its own space, so earlier edits, roles and board moves can't affect it. */
export async function freshSpace(page: Page, name: string) {
  const reader = await reviewWriter(page)
  const space = await reader.op('space_create', { name: `${name} ${reader.tag}`, key: `QA${reader.tag.toUpperCase()}` })
  return { ...reader, projectId: space.id }
}

export const evidence = 'The second pass wrote zero extra rows. All 42 invoices match the ledger.'
export const reason = 'Both dry runs matched. Move this to Ready for the morning handoff.'

export async function reviewSpace(page: Page, bare: APIRequestContext) {
  const { headers, op, projectId, tag, workspace } = await freshSpace(page, 'Ledger review')
  const made = await page.request.post(`/api/v1/projects/${projectId}/external-agents`, {
    headers: headers(),
    data: { connectionName: `Finch ${tag}`, displayName: 'Finch', handle: `finch-${tag}`, role: 'member', scopes: ['read', 'write'] },
  })
  if (!made.ok()) throw new Error(`Could not create the review agent (HTTP ${made.status()})`)
  const { connection, oneTimeCredential } = await made.json() as { connection: { actorId: string }; oneTimeCredential: { token: string } }
  const agent = asAgent(bare, oneTimeCredential.token)
  return { agent, connection, op, projectId, tag, workspace }
}

/** A real suggestion from an agent that can suggest but cannot edit the task. */
export async function seedReview(page: Page, bare: APIRequestContext) {
  const { agent, connection, op, projectId, tag, workspace } = await reviewSpace(page, bare)
  const title = 'Make invoice imports safe to retry'
  const task = await op('task_create', {
    projectId, title, description: evidence, status: 'Backlog',
    acceptanceCriteria: ['Replay the November export twice', 'Keep one row per invoice number'],
  })
  const { conversation } = await op('conversation_start', { people: [connection.actorId], text: 'Can you check the invoice import before the handoff?' })
  const conversationId = conversation.id
  const say = async (text: string, note = false) => {
    const result = await agent.call('message_send', { conversationId, text, note }, workspace)
    if (result.outcome !== 'ok') throw new Error(`Agent message: ${result.message}`)
  }
  const reply = (text: string) => op('message_send', { conversationId, text })
  for (const [batch, size] of [['North', 12], ['East', 15], ['South', 7], ['West', 8]] as const) {
    await say(`${batch} has ${size} invoices. The file includes credits and one amended invoice.`)
    await reply(`Replay the ${batch} batch with the original invoice numbers. Keep the amended total.`)
    await say(`Matched all ${size} in ${batch}. The latest total won, and no duplicates were added.`)
    await reply('Good. Keep the per-region totals for reconciliation.')
  }
  await say('Comparing the first pass with the ledger.', true)
  await say('Replaying with the same import key.', true)
  const href = spaceHref(projectId, `/tasks/${task.workItemId}`, 'smoke-org')
  await say(`All 42 invoices match, including credits. Can you review [the retry change](${href}) and move it to Ready?`)
  // Enough follow-up to put the linked message well above the bottom on both screens.
  for (const [topic, answer] of [
    ['Did we try a partial upload?', 'Yes. It stopped at row 28 and resumed at 29.'],
    ['Any rounding differences?', 'None. The ledger and import totals match to the cent.'],
    ['What if a credit arrives late?', 'The next pass picks it up by invoice number.'],
    ['And a canceled invoice?', 'It stays in the audit trail and is excluded from the balance.'],
    ['Keep the previous export for comparison.', 'Both exports are in the evidence folder.'],
    ['Which regions are still open?', 'All four are reconciled. Only the review is left.'],
    ['Please leave the live schedule alone.', 'The schedule is unchanged. No further imports are queued.'],
  ]) {
    await reply(topic)
    await say(answer)
  }

  const role = await op('role_create', {
    name: `Suggest tasks ${tag}`, baseRole: 'member',
    permissions: ['projects.view', 'tasks.view', 'tasks.suggest', 'requests.raise', 'directory.view'],
  })
  const { members } = await op('space_member_list', { projectId })
  const member = members.find(({ actorId }) => actorId === connection.actorId)
  if (!member) throw new Error('The review agent did not join the space')
  await op('space_member_update', { spaceId: projectId, account: connection.actorId, role: role.id, expectedVersion: member.version })
  const proposal = await agent.call('task_update', { taskId: task.workItemId, expectedVersion: task.version, status: 'Ready', note: reason }, workspace)
  if (proposal.outcome !== 'ok' || !(proposal.value as Operations['task_update']['output'])?.proposalId) {
    throw new Error(`The agent did not create a proposal: ${proposal.message ?? proposal.outcome}`)
  }
  const address = at(`/messages/${conversationId}`)
  const startThread = async () => {
    const thread = await op('thread_start', {
      conversationId,
      name: 'November ledger handoff and reconciliation across the four regions',
      text: `One final check of [the import](${href}) before handoff.`,
    })
    return `${address}?thread=${encodeURIComponent(thread.id)}`
  }
  const readTask = () => op('task_get', { taskId: task.workItemId })
  return { address, href, readTask, reply, startThread, title }
}
