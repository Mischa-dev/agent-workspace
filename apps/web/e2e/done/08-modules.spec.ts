import { expect, test } from '@playwright/test'

import { spaceHref, workspaceHref } from '../../src/app/href'
import { seeded, seededValue, storageStatePath } from '../environment'
import { setModules } from '../support/done'
import { freshSpace, reviewWriter } from '../support/review'

// Test for "done", item 8: switch off everything except chat, or everything
// except pages, and have the app still feel whole. Owner: M1.

test.use({ storageState: storageStatePath })

test('everything off but chat: the project opens on its channels, with nothing else in its sidebar', async ({ page, context }) => {
  const channel = `/projects/${seededValue('E2E_PROJECT_ID')}/channels/${seededValue('E2E_CHANNEL_ID')}`
  const { op, projectId } = await freshSpace(page, 'Dispatch')
  const { id } = await op('channel_create', { projectId, name: 'receiving', autoJoin: true })
  const { workItemId } = await op('task_create', { projectId, title: 'Verify the shipping manifest' })
  const path = spaceHref(projectId, `/channels/${id}`, 'smoke-org')
  const href = spaceHref(projectId, `/tasks/${workItemId}`, 'smoke-org')
  await op('message_send', { conversationId: id, text: `Review [the manifest](${href}) before unloading.` })
  await page.goto(path)
  const log = page.getByRole('log', { name: /Messages in/ })
  const preview = log.getByRole('link', { name: /Verify the shipping manifest/ })
  await expect(preview).toBeVisible()
  await expect(page.getByRole('button', { name: 'Jump to latest linked task' })).toBeAttached()
  await page.goto(channel)
  const modules = await setModules(context, page)
  try {
    await modules.only(['messages', 'projects', 'channels', 'agents', 'inbox'])
    await page.goto(channel)
    // On a phone the sidebar sits in a closed drawer: it's there, not shown,
    // so the links are looked for hidden ones included.
    const sidebar = page.locator('#project-sidebar')
    await expect(sidebar.getByRole('link', { name: seeded.channelName, includeHidden: true })).toBeAttached()
    for (const row of ['Tasks', 'Pages', 'Decisions', 'Collections', 'Sheets', 'Runs']) {
      await expect(sidebar.getByRole('link', { name: row, exact: true, includeHidden: true })).toHaveCount(0)
    }
    const reads: string[] = []
    page.on('request', (request) => {
      if (new URL(request.url()).pathname.endsWith(`/things/task/${workItemId}`)) reads.push(request.method())
    })
    await page.goto(path)
    await expect(log.getByRole('link', { name: 'the manifest', exact: true })).toHaveAttribute('href', href)
    await expect(sidebar.getByRole('link', { name: 'receiving', includeHidden: true }).first()).toBeAttached()
    await expect(sidebar.getByRole('link', { name: 'Tasks', exact: true, includeHidden: true })).toHaveCount(0)
    await expect(preview).toHaveCount(0)
    await expect(page.locator('.aw-taskjump')).toHaveCount(0)
    expect(reads).toEqual([])
  } finally {
    await modules.restore()
  }
})

test('everything off but pages: pages open and nothing asks for chat', async ({ page, context }) => {
  const { workspace, op, tag } = await reviewWriter(page)
  const space = await page.request.get(`/api/v1/organizations/${workspace}/pages-space`)
  expect(space.ok(), await space.text()).toBe(true)
  const { projectId } = (await space.json()) as { projectId: string }
  const title = `Release checklist ${tag}`
  const body = `Verify the regional ledger before release ${tag}.`
  await op('page_create', { projectId, title, body })
  const modules = await setModules(context, page)
  try {
    await modules.only(['pages'])
    const chat: string[] = []
    page.on('request', (request) => {
      const path = new URL(request.url()).pathname
      if (!path.startsWith('/api/')) return
      if (/\/(conversation-sidebar|conversations|channels|messages|direct|threads|timeline)(\/|$)|\/ops\/(message|conversation|channel|thread)_/.test(path)) chat.push(path)
    })
    await page.goto(workspaceHref('smoke-org', '/pages'))
    const list = page.getByRole('list', { name: 'Pages', exact: true })
    await list.getByRole('link', { name: title }).press('Enter')
    await expect(page.getByRole('heading', { name: title, exact: true })).toBeVisible()
    await expect(page.getByText(body, { exact: true })).toBeVisible()
    const sidebar = page.locator('#project-sidebar')
    await expect(sidebar.getByRole('link', { name: 'All docs', exact: true, includeHidden: true })).toBeAttached()
    for (const row of ['Channels', 'Tasks', 'Runs']) {
      await expect(sidebar.getByRole('link', { name: row, exact: true, includeHidden: true })).toHaveCount(0)
    }
    expect(chat).toEqual([])
  } finally {
    await modules.restore()
  }
})
