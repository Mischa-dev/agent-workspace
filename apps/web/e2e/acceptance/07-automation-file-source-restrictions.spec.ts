import { spawn, type ChildProcess } from 'node:child_process'
import { randomUUID } from 'node:crypto'
import path from 'node:path'

import { expect, test, type APIRequestContext, type Page } from '@playwright/test'

import { spaceHref, spaceSettingsHref } from '../../src/app/href'
import { at } from '../addresses'
import { outputRoot, ports, repoRoot, storageStatePath, webOrigin } from '../environment'
import { APPEARANCE, agentIn, notBuilt } from '../support/acceptance'
import { freshSpace, look } from '../support/review'

// AWD-340, acceptance scenario 7. A submission to a form is approved, and a
// rule makes exactly one task from it however often the approval is sent;
// the task is linked to the form and the rule shows what it did. A file in
// an outside store is referred to and brought in as a copy, and the store
// then goes away: the copy stays, the reference is still a link, and
// nothing pretends to be in step with the store. Then the same work in a
// space where Sheets and Whiteboards are switched off, and with an agent
// whose connection may only read.

test.use({ storageState: storageStatePath, deviceScaleFactor: 1 })

test.beforeEach(async ({ page }) => {
  await page.addInitScript(APPEARANCE)
})

const connectorOrigin = `http://127.0.0.1:${ports.server + 3}`
let connector: ChildProcess | undefined

/** Starts the example connector against its stand-in for the store (nothing leaves this machine). */
async function startConnector() {
  const running = spawn(process.execPath, [path.join(repoRoot, 'examples/drive-file-source/test/demo.mjs')], {
    env: { PATH: process.env.PATH, WORKSPACE_URL: webOrigin, PORT: String(ports.server + 3), STATE_FILE: path.join(outputRoot, 'state', 'drive-file-source.json') },
    stdio: ['ignore', 'pipe', 'inherit'],
  })
  await new Promise<void>((resolve, reject) => {
    running.once('exit', (code) => reject(new Error(`The connector stopped (${code})`)))
    running.stdout.on('data', (chunk: Buffer) => {
      if (chunk.toString().includes('ready')) resolve()
    })
  })
  connector = running
}

async function stopConnector() {
  const running = connector
  connector = undefined
  if (!running || running.exitCode !== null) return
  running.removeAllListeners('exit')
  const gone = new Promise((resolve) => running.once('exit', resolve))
  running.kill()
  await gone
}

test.afterAll(async () => {
  await stopConnector()
})

type Caller = Awaited<ReturnType<typeof freshSpace>>

/** A form in `spaceId`, a rule that makes a task from each approved answer to it, and what both are called. */
async function intake(op: Caller['op'], spaceId: string, tag: string) {
  const title = `Supplier intake ${tag}`
  const form = await op('artifact_create', {
    spaceId,
    title,
    retention: 'kept',
    template: { key: 'form', inputs: { heading: 'Become a supplier', fields: [{ id: 'q1', label: 'What do you supply?', type: 'long_text' }] } },
  })
  const name = `Approved suppliers become tasks ${tag}`
  const rule = (await op('automation_create', {
    projectId: spaceId,
    name,
    trigger: { kind: 'response_reviewed', artifactId: form.artifact.id, decisions: ['approved'] },
    actions: [{ kind: 'run_operation', operation: 'task_create', input: { title: `Onboard supplier ${tag}`, description: 'Approved on {{artifact.title}}: {{artifact.url}}\n\nThey wrote: {{response.text}}' } }],
  } as never)) as { id?: string; rule?: { id: string } }
  const ruleId = rule.rule?.id ?? rule.id ?? ''
  if (!ruleId) throw new Error(`automation_create answered no rule id: ${JSON.stringify(rule).slice(0, 300)}`)
  return { artifactId: form.artifact.id, name, ruleId, taskTitle: `Onboard supplier ${tag}`, title }
}

/** The tasks of the space with this title. */
async function tasksCalled(op: Caller['op'], projectId: string, title: string) {
  const listed = await op('task_list', { projectId, includeDone: true, limit: 100 } as never)
  return listed.tasks.filter((task) => task.title === title)
}

/** One operation as the signed-in person, answered whole so a refusal can be read; `key` is the request id. */
async function send(request: APIRequestContext, caller: Caller, name: string, data: unknown, key: string = randomUUID()) {
  const response = await request.post(`/api/v2/w/${caller.workspace}/ops/${name}`, { headers: caller.headers(key), data })
  return (await response.json()) as { outcome: string; message?: string; details?: Record<string, unknown>; value?: Record<string, unknown> }
}

async function bringInDialog(page: Page, space: string, workspace: string) {
  await page.goto(at(spaceHref(space, '/docs', workspace)))
  await page.getByRole('button', { name: 'New', exact: true }).first().click()
  await page.getByRole('menuitem', { name: 'From a file source…' }).click()
  return page.getByRole('dialog', { name: 'Bring in a file' })
}

test('7. an approved submission makes one task; a file is referred to and copied from a store that then goes away; the same with modules off and a read-only agent', async ({ page, playwright }) => {
  test.setTimeout(360_000)
  await page.setViewportSize({ width: 1440, height: 900 })
  const errors: string[] = []
  page.on('pageerror', (error) => errors.push(error.message))
  await page.goto('/')
  await expect(page.getByRole('heading', { level: 1 })).toBeVisible()
  const caller = await freshSpace(page, 'Intake')
  const { op, projectId, tag, workspace } = caller
  const bare = await playwright.request.newContext({ baseURL: webOrigin, storageState: { cookies: [], origins: [] } })
  const finch = await agentIn(page, bare, projectId, 'Finch')
  const wren = await agentIn(page, bare, projectId, 'Wren', { scopes: ['read'] })

  // ── The rule, the submission and the approval.
  const made = await intake(op, projectId, tag)
  const words = `Paper cups and lids (${tag})`
  const sent = await finch.done('artifact_response_send', { artifactId: made.artifactId, channel: 'responses', payload: { q1: words } })
  // An agent whose connection only reads can open the form and send nothing; one that isn't a manager can't approve.
  expect((await wren.call('artifact_get', { artifactId: made.artifactId })).outcome).toBe('ok')
  const readOnly = await wren.call('artifact_response_send', { artifactId: made.artifactId, channel: 'responses', payload: { q1: 'x' } })
  expect(readOnly.outcome).toBe('permission_denied')
  expect((await finch.call('artifact_response_review', { artifactId: made.artifactId, responseId: sent.responseId, decision: 'approved' })).outcome).toBe('permission_denied')
  expect(await tasksCalled(op, projectId, made.taskTitle)).toHaveLength(0)

  // Approved on the Responses tab.
  await page.goto(at(spaceHref(projectId, `/artifacts/${made.artifactId}`, workspace)))
  await page.getByRole('radio', { name: 'Responses' }).click()
  await expect(page.getByText(words)).toBeVisible()
  await page.getByRole('button', { name: /^Approve .+ response$/ }).click()
  await expect.poll(async () => (await tasksCalled(op, projectId, made.taskTitle)).length, { timeout: 30_000 }).toBe(1)
  await look(page, 'acceptance-7-approved')
  // The approval arrives again: the same request twice (a retry), then a new one, then a decline and an approval.
  const again = randomUUID()
  for (const key of [again, again, randomUUID()]) {
    const repeat = await send(page.request, caller, 'artifact_response_review', { artifactId: made.artifactId, responseId: sent.responseId, decision: 'approved' }, key)
    expect(repeat.outcome).toBe('ok')
  }
  // Still one task, after the rule has had time to hear all of it.
  await page.waitForTimeout(4_000)
  const tasks = await tasksCalled(op, projectId, made.taskTitle)
  expect(tasks).toHaveLength(1)
  const task = tasks[0]
  // The task carries the answer and is linked to the form it came from.
  const linked = await op('thing_get', { kind: 'task', id: task.id })
  expect((linked.links ?? []).some((link) => link.other.id === made.artifactId), JSON.stringify(linked.links).slice(0, 400)).toBe(true)
  const read = await op('task_get', { taskId: task.id } as never)
  expect(JSON.stringify(read)).toContain(words)
  // The rule shows what it did.
  const history = (await op('automation_history', { projectId, ruleId: made.ruleId })) as { runs: { state: string; results: { ok: boolean }[] }[] }
  // One run made the task. The approvals that came again were heard and did nothing twice.
  expect(history.runs.filter((run) => run.state === 'succeeded' && run.results.some((result) => result.ok))).toHaveLength(1)
  await page.goto(at(spaceSettingsHref(projectId, 'automations', workspace)))
  const row = page.getByRole('listitem').filter({ hasText: made.name })
  await expect(row).toBeVisible()
  await row.getByRole('button', { name: 'History' }).click()
  const runs = page.getByRole('dialog', { name: `History of ${made.name}` })
  await expect(runs.getByText('A response was approved')).toHaveCount(1)
  await expect(runs.getByText('Ran “Create task”.')).toBeVisible()
  await look(page, 'acceptance-7-rule')
  await runs.getByRole('button', { name: 'Done' }).click()
  notBuilt('The rule’s history names the operation that ran and whether it worked; it has no link to the task it made (the task links back to the form)')
  await page.goto(at(spaceHref(projectId, `/tasks/${task.id}`, workspace)))
  await expect(page.getByText(made.taskTitle).first()).toBeVisible()
  await expect(page.getByRole('link', { name: made.title }).first()).toBeVisible()
  await look(page, 'acceptance-7-task')

  // ── A file in an outside store: a reference to it, and a copy of it.
  await startConnector()
  if ((await op('file_store_list', {})).sources.length === 0) await op('connected_module_install', { url: `${connectorOrigin}/manifest.json` })
  await expect.poll(async () => (await op('file_store_list', {})).sources.filter((source) => !source.problem && source.takesFiles).length).toBe(1)
  const [store] = (await op('file_store_list', {})).sources
  const listed = await op('file_source_list', { moduleId: store.moduleId })
  const notes = listed.items.find((item) => item.name === 'Offsite notes.md')
  if (!notes?.webUrl) throw new Error('The store did not list the notes with an address of their own')
  // The reference: a link to the file where it lives, kept with a page.
  const home = await op('page_create', { projectId, title: `Supplier files ${tag}`, body: 'What we keep outside.' })
  await op('link_attachment_add', { pageId: home.id, url: notes.webUrl, title: notes.name })
  // The copy: brought in as a page of the space.
  const copied = await op('file_source_import', { moduleId: store.moduleId, ref: notes.ref, toSpaceId: projectId })
  expect(copied.kind).toBe('page')
  // A read-only connection brings nothing in.
  expect((await wren.call('file_source_import', { moduleId: store.moduleId, ref: notes.ref, toSpaceId: projectId })).outcome).toBe('permission_denied')
  const copyAddress = at(spaceHref(projectId, `/pages/${copied.id}`, workspace))
  await page.goto(copyAddress)
  await expect(page.getByText('Ship the field app in March.')).toBeVisible()

  // The store goes away.
  await stopConnector()
  const unreachable = await send(page.request, caller, 'file_source_list', { moduleId: store.moduleId })
  expect(unreachable.outcome).not.toBe('ok')
  const dialog = await bringInDialog(page, projectId, workspace)
  await expect(dialog.getByText(/didn’t answer/)).toBeVisible({ timeout: 30_000 })
  await look(page, 'acceptance-7-store-gone')
  await page.keyboard.press('Escape')
  // The copy is the space's own page: still there, and editable.
  await page.goto(copyAddress)
  await expect(page.getByText('Ship the field app in March.')).toBeVisible()
  await finch.done('page_update_blocks', { pageId: copied.id, edits: [{ op: 'append', markdown: 'Checked after the store went away.' }], note: 'Still ours' })
  // The reference is still a link to where the file lives; nothing here claims to follow it.
  await page.goto(at(spaceHref(projectId, `/pages/${home.id}`, workspace)))
  await expect(page.getByRole('link', { name: notes.name }).first()).toHaveAttribute('href', notes.webUrl)
  await look(page, 'acceptance-7-reference')
  // Back again, the store is browsed as before.
  await startConnector()
  await expect.poll(async () => (await send(page.request, caller, 'file_source_list', { moduleId: store.moduleId })).outcome, { timeout: 30_000 }).toBe('ok')
  notBuilt('The connector was run against its stand-in for the store’s API, not against Google: no account for that is available here.')

  // ── The same work where Sheets and Whiteboards are switched off, with a read-only agent beside a full one.
  const lean = await op('space_create', { name: `Lean ${tag}`, key: `LN${tag.toUpperCase()}` })
  await op('workspace_update', { projectId: lean.id, inProjectOnly: true, modules: { sheets: false, whiteboards: false } })
  const robin = await agentIn(page, bare, lean.id, 'Robin')
  const lark = await agentIn(page, bare, lean.id, 'Lark', { scopes: ['read'] })
  // What is off is refused by name, for a person and for an agent, and isn't offered.
  for (const refused of [
    await send(page.request, caller, 'sheet_create', { projectId: lean.id, name: 'Nope' }),
    await robin.call('sheet_create', { projectId: lean.id, name: 'Nope' }),
    await robin.call('whiteboard_create', { projectId: lean.id, title: 'Nope' }),
  ]) {
    expect(refused.outcome).toBe('permission_denied')
    expect((refused as { code?: string }).code).toBe('module_off')
  }
  const budget = listed.items.find((item) => item.name === 'Offsite budget.csv')
  if (!budget) throw new Error('The store did not list the budget')
  const asSheet = await send(page.request, caller, 'file_source_import', { moduleId: store.moduleId, ref: budget.ref, toSpaceId: lean.id })
  expect(asSheet.outcome).not.toBe('ok')
  const asPage = await op('file_source_import', { moduleId: store.moduleId, ref: notes.ref, toSpaceId: lean.id })
  expect(asPage.kind).toBe('page')
  await page.goto(at(spaceHref(lean.id, '/docs', workspace)))
  await page.getByRole('button', { name: 'New', exact: true }).first().click()
  await expect(page.getByRole('menuitem', { name: 'Page', exact: true })).toBeVisible()
  await expect(page.getByRole('menuitem', { name: 'Sheet', exact: true })).toHaveCount(0)
  await expect(page.getByRole('menuitem', { name: 'Whiteboard', exact: true })).toHaveCount(0)
  await look(page, 'acceptance-7-modules-off')
  await page.keyboard.press('Escape')
  // The form, the approval and the one task work the same.
  const second = await intake(op, lean.id, `${tag}b`)
  const answer = await robin.done('artifact_response_send', { artifactId: second.artifactId, channel: 'responses', payload: { q1: `Napkins (${tag})` } })
  for (const key of ['one', 'one', 'two'].map((part) => `${tag}-${part}-${answer.responseId}`)) {
    expect((await send(page.request, caller, 'artifact_response_review', { artifactId: second.artifactId, responseId: answer.responseId, decision: 'approved' }, key)).outcome).toBe('ok')
  }
  await expect.poll(async () => (await tasksCalled(op, lean.id, second.taskTitle)).length, { timeout: 30_000 }).toBe(1)
  await page.waitForTimeout(3_000)
  expect(await tasksCalled(op, lean.id, second.taskTitle)).toHaveLength(1)
  // The read-only agent reads what the space holds and changes none of it.
  expect((await lark.call('page_get', { pageId: asPage.id })).outcome).toBe('ok')
  expect((await lark.call('task_list', { projectId: lean.id } as never)).outcome).toBe('ok')
  for (const refused of [
    await lark.call('page_update_blocks', { pageId: asPage.id, edits: [{ op: 'append', markdown: 'x' }] }),
    await lark.call('task_create', { projectId: lean.id, title: 'x' }),
    await lark.call('artifact_response_send', { artifactId: second.artifactId, channel: 'responses', payload: { q1: 'x' } }),
    await lark.call('automation_create', { projectId: lean.id, name: 'x', trigger: { kind: 'response_reviewed' }, actions: [{ kind: 'notify', recipients: 'owner', message: 'x' }] } as never),
  ]) {
    expect(refused.outcome).toBe('permission_denied')
  }

  expect(errors).toEqual([])
})
