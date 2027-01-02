import { expect, test } from '@playwright/test'

import { spaceHref } from '../../src/app/href'
import { at } from '../addresses'
import { storageStatePath, webOrigin } from '../environment'
import { APPEARANCE, agentIn, connectCode, sql, sweepArtifactsNow } from '../support/acceptance'
import { freshSpace, look } from '../support/review'

// AWD-340, acceptance scenario 1. In a conversation, someone asks an agent
// for three temporary design alternatives, for a phone and a desk, tied to a
// pull request. They compare them, keep one, attach it to the task, have
// another agent revise it, and bring an expired alternative back inside its
// recovery window. Who made each, who keeps it and which commit each design
// was made from are checked at every step.

// One device pixel per pixel: the walk looks inside artifacts' frames on
// another site (see artifacts.spec.ts).
test.use({ storageState: storageStatePath, deviceScaleFactor: 1 })

test.beforeEach(async ({ page }) => {
  await page.addInitScript(APPEARANCE)
})

/** A small design that says which layout it drew, so a size can be told from inside its frame. */
function design(name: string, colour: string, words: string) {
  return `<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>${name}</title>
<style>
  body { margin: 0; font: 16px/1.4 system-ui, sans-serif; color: #1c1917; background: #fafaf9; }
  main { max-width: 960px; margin: 0 auto; padding: 24px; }
  .notice { padding: 12px 16px; border-radius: 8px; color: #fff; background: ${colour}; }
  .desk { display: block; } .phone { display: none; }
  @media (max-width: 600px) { .desk { display: none; } .phone { display: block; } main { padding: 12px; } }
</style>
</head>
<body>
<main>
  <h1>${name}</h1>
  <p class="notice">${words}</p>
  <p class="desk">Desk layout: the notice sits above the list.</p>
  <p class="phone">Phone layout: the notice sticks to the bottom edge.</p>
</main>
</body>
</html>
`
}

test('1. three design alternatives tied to a pull request: compared, one kept, attached, revised, and an expired one recovered', async ({ page, playwright }) => {
  test.setTimeout(300_000)
  await page.setViewportSize({ width: 1440, height: 900 })
  const errors: string[] = []
  page.on('pageerror', (error) => errors.push(error.message))
  await page.goto('/')
  await expect(page.getByRole('heading', { level: 1 })).toBeVisible()
  const { op, projectId, tag } = await freshSpace(page, 'Field app')
  const session = (await (await page.request.get('/api/v1/auth/session')).json()) as { user: { actorId: string; displayName: string } }
  const me = session.user
  const repository = `field-app-${tag}`
  const code = connectCode(projectId, repository)
  const bare = await playwright.request.newContext({ baseURL: webOrigin, storageState: { cookies: [], origins: [] } })
  const finch = await agentIn(page, bare, projectId, 'Finch')
  const wren = await agentIn(page, bare, projectId, 'Wren')

  // The work: a task tied to the pull request.
  const task = await op('task_create', { projectId, title: `Offline notice ${tag}`, status: 'Backlog' })
  await op('task_link', { taskId: task.workItemId, pullRequestId: code.open })

  // In a conversation the person asks; the agent answers with three temporary
  // designs, each made from the pull request's head commit and tied to it.
  const { conversation } = await op('conversation_start', {
    people: [finch.actorId],
    text: 'Can you sketch three quick takes on the offline notice in pull request 7? Phone and desk, nothing to keep yet.',
  })
  const takes = [
    { name: `Banner ${tag}`, colour: '#b45309', words: 'You are offline. Edits are kept on this phone.' },
    { name: `Toast ${tag}`, colour: '#0f766e', words: 'Offline: 3 edits waiting to send.' },
    { name: `Badge ${tag}`, colour: '#1d4ed8', words: 'Offline' },
  ]
  const made: Array<{ id: string; title: string }> = []
  for (const [index, take] of takes.entries()) {
    const input = {
      spaceId: projectId,
      title: take.name,
      files: [{ path: 'index.html', text: design(take.name, take.colour, take.words) }],
      source: { repositoryId: code.repository, commit: code.headSha, label: 'offline-mode' },
      note: 'First pass',
      retention: 'scratch' as const,
    }
    const key = `acc1-${tag}-${index}`
    const first = await finch.done('artifact_create', input, key)
    // Temporary as asked, the agent's own, and it says what it was made from.
    expect(first.artifact.retention).toBe('scratch')
    expect(first.artifact.expiresAt).toBeTruthy()
    expect(first.artifact.createdBy).toBe(finch.actorId)
    expect(first.artifact.owner).toBe(finch.actorId)
    expect(first.artifact.source).toMatchObject({ commit: code.headSha, label: 'offline-mode', repositoryId: code.repository })
    expect(first.artifact.revision).toBe(1)
    expect(first.audience.spaceId).toBe(projectId)
    // The same request again is a retry: it answers with the one already made.
    const again = await finch.done('artifact_create', input, key)
    expect(again.artifact.id).toBe(first.artifact.id)
    const tied = await finch.done('thing_link', { from: first.artifact.id, kind: 'about', to: code.open })
    expect(tied.changed).toBe(true)
    made.push({ id: first.artifact.id, title: take.name })
  }
  const listed = await op('artifact_list', { spaceId: projectId })
  expect(listed.artifacts.map((artifact) => artifact.title).sort()).toEqual(takes.map((take) => take.name).sort())
  const address = (id: string) => spaceHref(projectId, `/artifacts/${id}`, 'smoke-org')
  await finch.done('message_send', {
    conversationId: conversation.id,
    text: `Three takes, all made from the head of offline-mode:\n\n${made.map((one) => `- [${one.title}](${address(one.id)})`).join('\n')}`,
  })

  // The conversation shows a card for each: how long it lasts, who made it,
  // a way to keep it, and its design only when someone asks.
  await page.goto(at(`/messages/${conversation.id}`))
  const cards = page.getByRole('list', { name: 'Linked here' }).locator('.aw-artifact-card')
  await expect(cards).toHaveCount(3)
  for (const one of made) {
    const card = cards.filter({ hasText: one.title })
    await expect(card.getByText(/^Temporary, archived .+ · by Finch$/)).toBeVisible()
    await expect(card.getByRole('button', { name: `Keep ${one.title}` })).toBeVisible()
  }
  await expect(page.locator('iframe.aw-artifact-frame__window')).toHaveCount(0)
  // Two of them side by side with the talk, to compare. Each has drawn before
  // the next is opened: a design taking its placeholder's place moves the
  // cards under it, and a click made in that moment misses its button.
  for (const [index, one] of made.slice(0, 2).entries()) {
    await cards.filter({ hasText: one.title }).getByRole('button', { name: 'Show here' }).click()
    await expect(page.frameLocator(`iframe[title="${one.title}"]`).getByText(takes[index].words)).toBeVisible()
  }
  await expect(page.locator('iframe.aw-artifact-frame__window')).toHaveCount(2)
  await look(page, 'acceptance-1-conversation')
  // And next to each other in one view, from either one's menu.
  await page.goto(address(made[0].id))
  await page.getByRole('button', { name: 'More actions' }).click()
  await page.getByRole('menuitem', { name: 'Compare with…' }).click()
  await page.getByRole('option', { name: made[1].title }).click()
  for (const [index, side] of (['left', 'right'] as const).entries()) {
    await expect(page.frameLocator(`iframe[title="${made[index].title}, ${side}"]`).getByText(takes[index].words)).toBeVisible()
  }
  await look(page, 'acceptance-1-side-by-side')

  // On its own page: the desk layout, then sized like a phone, and what it was made from.
  await page.goto(address(made[1].id))
  const toast = page.frameLocator(`iframe[title="${made[1].title}"]`)
  await expect(toast.getByText('Desk layout: the notice sits above the list.')).toBeVisible()
  await expect(page.getByText('by Finch · From offline-mode at aaaaaaa', { exact: false })).toBeVisible()
  await page.getByRole('radio', { name: 'Phone' }).click()
  await expect(toast.getByText('Phone layout: the notice sticks to the bottom edge.')).toBeVisible()
  await look(page, 'acceptance-1-phone-size')
  await page.getByRole('radio', { name: 'Fit' }).click()

  // Keep one, from the conversation. The person who keeps it owns it; the agent stays its maker.
  await page.goto(at(`/messages/${conversation.id}`))
  const toastCard = cards.filter({ hasText: made[1].title })
  await toastCard.getByRole('button', { name: `Keep ${made[1].title}` }).click()
  await expect(toastCard.getByText(`by Finch, kept by ${me.displayName}`)).toBeVisible()
  await expect(toastCard.getByRole('button', { name: `Keep ${made[1].title}` })).toHaveCount(0)
  const kept = await op('artifact_get', { artifactId: made[1].id })
  expect(kept.artifact).toMatchObject({ retention: 'kept', owner: me.actorId, createdBy: finch.actorId })
  expect(kept.artifact.expiresAt ?? null).toBeNull()
  expect(kept.artifact.source).toMatchObject({ commit: code.headSha })

  // Attached to the task: the task says so, and so does the artifact.
  await op('thing_link', { from: task.workItemId, kind: 'about', to: made[1].id })
  const fromTask = await op('thing_get', { id: task.workItemId, kind: 'task' })
  expect(fromTask.links?.some((link) => link.other.id === made[1].id && link.direction === 'outgoing')).toBe(true)
  const fromArtifact = await op('thing_get', { id: made[1].id, kind: 'artifact' })
  expect(fromArtifact.links?.some((link) => link.other.id === task.workItemId && link.direction === 'incoming')).toBe(true)
  expect(fromArtifact.links?.some((link) => link.other.id === code.open && link.other.kind === 'pull_request')).toBe(true)

  // The pull request gets a new commit: the kept design says it may be out of date.
  sql("UPDATE github_pull_requests SET head_sha = repeat('d', 40), external_updated_at = now() WHERE id = :'id'", { id: code.open })
  await page.goto(address(made[1].id))
  await expect(page.getByText(`quokka-works/${repository}#7 Offline mode for the field app is at ddddddd now. This design was made from aaaaaaa, so it may be out of date.`)).toBeVisible()
  await look(page, 'acceptance-1-out-of-date')

  // Another agent reads the source, revises it against the design it read and the new commit.
  const read = await wren.done('artifact_get', { artifactId: made[1].id, includeFiles: true, includeSource: true })
  const html = read.files?.find((file) => file.path === 'index.html')?.text ?? ''
  expect(html).toContain('Offline: 3 edits waiting to send.')
  const revised = await wren.done('artifact_update', {
    artifactId: made[1].id,
    expectedRevision: read.artifact.revision,
    files: [{ path: 'index.html', text: html.replace('Offline: 3 edits waiting to send.', 'Offline: 3 edits waiting. Tap to see them.') }],
    source: { repositoryId: code.repository, commit: 'd'.repeat(40), label: 'offline-mode' },
    note: 'Says what a tap does',
  })
  expect(revised.artifact).toMatchObject({ revision: 2, owner: me.actorId, createdBy: finch.actorId, retention: 'kept' })
  // A revise against a design that is no longer current is refused, with nothing written.
  const stale = await finch.call('artifact_update', { artifactId: made[1].id, expectedRevision: 1, files: [{ path: 'late.css', text: 'p{}' }] })
  expect(stale.outcome).toBe('conflict')
  const history = await op('artifact_history', { artifactId: made[1].id })
  expect(history.revisions.map((revision) => [revision.revision, revision.createdBy, revision.sourceCommit?.slice(0, 7)]).sort()).toEqual([
    [1, finch.actorId, 'aaaaaaa'],
    [2, wren.actorId, 'ddddddd'],
  ])
  // The open page follows: the new words, the new commit, and no notice. The earlier design still says what it was made from.
  await expect(toast.getByText('Offline: 3 edits waiting. Tap to see them.')).toBeVisible()
  await expect(page.getByText(`by Finch, kept by ${me.displayName} · From offline-mode at ddddddd`, { exact: false })).toBeVisible()
  await expect(page.getByText('so it may be out of date')).toHaveCount(0)
  await page.getByRole('combobox', { name: 'Design' }).selectOption('1')
  await expect(page.getByText('From offline-mode at aaaaaaa', { exact: false })).toBeVisible()
  await expect(page.getByText('so it may be out of date')).toBeVisible()
  await look(page, 'acceptance-1-earlier-design')

  // An alternative nobody kept runs out of time: it is archived, not deleted.
  sql("UPDATE artifacts SET expires_at = now() - interval '1 minute' WHERE id = :'id'", { id: made[0].id })
  await expect
    .poll(
      async () => {
        sweepArtifactsNow()
        return (await op('artifact_get', { artifactId: made[0].id })).artifact.archivedReason ?? null
      },
      { timeout: 150_000, intervals: [2_000] },
    )
    .toBe('expired')
  const expired = await op('artifact_get', { artifactId: made[0].id })
  expect(expired.artifact.restorableUntil).toBeTruthy()
  // The space lists it with what is archived, saying until when it can come back.
  await page.goto(spaceHref(projectId, '/artifacts', 'smoke-org'))
  await page.getByRole('radio', { name: 'Archived' }).click()
  await expect(page.getByRole('listitem').filter({ hasText: made[0].title })).toBeVisible()
  // Where it was linked it says so, and offers nothing to run.
  await page.goto(at(`/messages/${conversation.id}`))
  const banner = cards.filter({ hasText: made[0].title })
  await expect(banner.getByText(/^Expired, kept until .+ · by Finch$/)).toBeVisible()
  await expect(banner.getByRole('button', { name: 'Show here' })).toHaveCount(0)
  await look(page, 'acceptance-1-expired')
  // Inside its recovery window it comes back from there, with its design, its maker and its source.
  await banner.getByRole('button', { name: `Restore ${made[0].title}` }).click()
  await expect(banner.getByText(/^Temporary, archived .+ · by Finch$/)).toBeVisible()
  const back = await op('artifact_get', { artifactId: made[0].id, includeFiles: true, includeSource: true })
  expect(back.artifact).toMatchObject({ retention: 'scratch', createdBy: finch.actorId, owner: finch.actorId, revision: 1 })
  expect(back.artifact.archivedAt ?? null).toBeNull()
  expect(back.artifact.expiresAt).toBeTruthy()
  expect(back.artifact.source).toMatchObject({ commit: code.headSha, label: 'offline-mode' })
  expect(back.files?.find((file) => file.path === 'index.html')?.text).toContain('You are offline. Edits are kept on this phone.')
  await page.goto(address(made[0].id))
  await expect(page.frameLocator(`iframe[title="${made[0].title}"]`).getByText('You are offline. Edits are kept on this phone.')).toBeVisible()

  await bare.dispose()
  expect(errors).toEqual([])
})
