import { spawnSync } from 'node:child_process'
import { randomUUID } from 'node:crypto'

import { expect, test, type Page } from '@playwright/test'

import { spaceHref } from '../src/app/href'
import { at } from './addresses'
import { seededValue, storageStatePath } from './environment'
import { freshSpace, look } from './support/review'

// AWD-340: a page and an artifact tied to the pull request they are about.
// The space has a repository with an open pull request and a merged one
// (written as the code host's sync stores them: no code host is called). The
// page's menu opens "Repositories and pull requests", the pull request is
// found by a word of its title and linked, and the page then lists it under
// "Code", opening where the code host keeps it. The artifact with the design
// alternatives is tied to the merged one the same way. At a desk and on a
// phone, light and dark.

test.use({ storageState: storageStatePath })

test.beforeEach(async ({ page }) => {
  await page.addInitScript(() => {
    // This runs in the artifact's frame too, which has no storage to write.
    if (window.top !== window) return
    window.localStorage.setItem('agent-workspace:appearance:v2', JSON.stringify({ theme: 'system', overrides: {}, density: 'comfortable', textSize: 'default' }))
  })
})

/** Runs psql with values passed as variables (:'name'), never spliced into the SQL. */
function sql(statement: string, variables: Record<string, string>) {
  const args = [seededValue('E2E_DATABASE_URL'), '-X', '-q', '-t', '-A', '-v', 'ON_ERROR_STOP=1']
  for (const [name, value] of Object.entries(variables)) args.push('-v', `${name}=${value}`)
  const result = spawnSync('psql', args, { input: statement, encoding: 'utf8' })
  if (result.status !== 0) throw new Error(result.stderr || result.error?.message || 'psql failed')
  return result.stdout.trim()
}

/** A connected repository with an open and a merged pull request, as a sync would have stored them. */
function connectCode(space: string, name: string) {
  const host = String(1_000_000 + Math.floor(Math.random() * 800_000_000))
  const install = String(1_000_000 + Math.floor(Math.random() * 800_000_000))
  sql(
    `
    BEGIN;
    INSERT INTO actors (id, kind, status, owner_workspace_id)
      SELECT :'integration', 'integration', 'active', organization_id FROM projects WHERE id = :'space';
    INSERT INTO project_memberships (id, project_id, actor_id, role, display_name, handle)
      VALUES (:'membership', :'space', :'integration', 'member', 'Code host', 'code_host_integration');
    INSERT INTO github_installations (
        id, project_id, integration_actor_id, app_id, installation_id, account_id, account_login,
        target_type, repository_selection, metadata_permission, contents_permission,
        pull_requests_permission, checks_permission, subscribed_events, state, enabled, last_success_at)
      VALUES (:'installation', :'space', :'integration', 4442593, :'install', 777, 'quokka-works',
        'Organization', 'selected', 'read', 'write', 'write', 'read',
        ARRAY['push', 'pull_request', 'pull_request_review', 'check_suite', 'check_run'], 'available', true, now());
    INSERT INTO repositories (
        id, project_id, github_repository_id, github_app_installation_id, owner, name, clone_url,
        default_branch, mirror_path, trusted, enabled, preparation_state, prepared_at)
      VALUES (:'repository', :'space', :'host', :'install', 'quokka-works', :'name',
        'https://github.com/quokka-works/' || :'name' || '.git', 'main',
        '/tmp/agent-workspace-e2e-' || :'repository' || '.git', true, true, 'ready', now());
    INSERT INTO github_pull_requests (
        id, project_id, repository_id, github_installation_id, github_repository_id,
        pull_request_number, node_id, html_url, head_ref, head_sha, base_ref, title, author_login,
        draft, state, merged_at, merge_commit_sha, external_created_at, external_updated_at)
      VALUES
        (:'open', :'space', :'repository', :'installation', :'host', 7, 'PR_' || :'open',
         'https://github.com/quokka-works/' || :'name' || '/pull/7', 'offline-mode', repeat('a', 40),
         'main', 'Offline mode for the field app', 'quokka', false, 'open', NULL, NULL, now(), now()),
        (:'merged', :'space', :'repository', :'installation', :'host', 4, 'PR_' || :'merged',
         'https://github.com/quokka-works/' || :'name' || '/pull/4', 'sync-queue', repeat('b', 40),
         'main', 'Queue edits while there is no signal', 'quokka', false, 'merged', now(),
         repeat('c', 40), now(), now());
    COMMIT;
    `,
    {
      space,
      name,
      host,
      install,
      integration: randomUUID(),
      membership: randomUUID(),
      installation: randomUUID(),
      repository: randomUUID(),
      open: randomUUID(),
      merged: randomUUID(),
    },
  )
}

async function openCodeLinks(page: Page, menu: string) {
  await page.getByRole('button', { name: menu }).click()
  await page.getByRole('menuitem', { name: 'Repositories and pull requests' }).click()
  const dialog = page.getByRole('dialog', { name: 'Repositories and pull requests' })
  await expect(dialog).toBeVisible()
  return dialog
}

for (const width of [1440, 390] as const) {
  test(`a page and an artifact are tied to the pull request they are about at ${width}px`, async ({ page }) => {
    test.setTimeout(180_000)
    await page.setViewportSize({ width, height: width === 390 ? 844 : 900 })
    const errors: string[] = []
    page.on('pageerror', (error) => errors.push(error.message))
    await page.goto('/')
    await expect(page.getByRole('heading', { level: 1 })).toBeVisible()
    const { op, projectId, tag } = await freshSpace(page, 'Field app')
    const repository = `field-app-${tag}`
    connectCode(projectId, repository)

    const plan = `Offline plan ${tag}`
    const note = await op('page_create', {
      projectId,
      title: plan,
      body: '# Working without a signal\n\nEdits are kept on the phone and sent when it is back in range.\n\n## Open questions\n\n1. How long do we keep a queued edit?\n2. What does someone see when two edits collide?\n',
    })
    const made = await op('artifact_create', {
      spaceId: projectId,
      title: `Offline designs ${tag}`,
      retention: 'kept',
      template: { key: 'form', inputs: { heading: 'Which design should we build?', fields: [{ id: 'pick', label: 'Your pick' }] } },
    })

    // The page's menu opens the list: nothing yet, and the space's code to pick from.
    await page.goto(at(spaceHref(projectId, `/pages/${note.id}`)))
    await expect(page.getByRole('heading', { level: 1, name: plan })).toBeVisible()
    await expect(page.getByRole('heading', { name: 'Code' })).toHaveCount(0)
    let dialog = await openCodeLinks(page, 'More page actions')
    await expect(dialog.getByText('Nothing is linked yet.')).toBeVisible()
    const find = dialog.getByRole('combobox', { name: 'Link a repository or pull request' })
    await expect(dialog.getByRole('option', { name: new RegExp(`${repository}#7 Offline mode`) })).toBeVisible()
    await look(page, 'code-links-pick')
    // Typing narrows the list. The space's own name for it is typed: another space the reader is in may have code of the same title.
    await find.fill(`${repository}#7`)
    await expect(dialog.getByRole('option')).toHaveCount(1)
    await dialog.getByRole('option', { name: new RegExp(`${repository}#7`) }).click()
    const linked = dialog.getByRole('list', { name: 'Repositories and pull requests' })
    await expect(linked.getByRole('link', { name: new RegExp(`${repository}#7 Offline mode for the field app`) })).toHaveAttribute(
      'href',
      `https://github.com/quokka-works/${repository}/pull/7`,
    )
    await expect(linked.getByText('Open', { exact: true })).toBeVisible()
    // What is linked leaves the list to pick from; the repository joins it.
    await find.fill('')
    await expect(dialog.getByRole('option', { name: new RegExp(`${repository}#7`) })).toHaveCount(0)
    await dialog.getByRole('option', { name: new RegExp(`^quokka-works/${repository}(?!#)`) }).click()
    await expect(linked.getByRole('listitem')).toHaveCount(2)
    await look(page, 'code-links-linked')
    await page.keyboard.press('Escape')
    await expect(dialog).toHaveCount(0)

    // The page lists its code under the text, each opening where the code host keeps it.
    const code = page.getByRole('region', { name: 'Code' }).or(page.locator(`#code-links-${note.id}`)).first()
    await expect(code.getByRole('link', { name: new RegExp(`${repository}#7`) })).toBeVisible()
    await expect(code.getByRole('link', { name: `quokka-works/${repository}`, exact: true })).toHaveAttribute('href', `https://github.com/quokka-works/${repository}`)
    await code.scrollIntoViewIfNeeded()
    await look(page, 'code-links-page')

    // Taking one away takes it off the page.
    dialog = await openCodeLinks(page, 'More page actions')
    await dialog.getByRole('button', { name: `Unlink quokka-works/${repository}`, exact: true }).click()
    await expect(dialog.getByRole('list', { name: 'Repositories and pull requests' }).getByRole('listitem')).toHaveCount(1)
    await page.keyboard.press('Escape')
    await expect(code.getByRole('link', { name: `quokka-works/${repository}`, exact: true })).toHaveCount(0)

    // The artifact with the design alternatives is tied to the merged one.
    await page.goto(at(spaceHref(projectId, `/artifacts/${made.artifact.id}`)))
    await expect(page.getByRole('heading', { level: 1, name: `Offline designs ${tag}` })).toBeVisible()
    dialog = await openCodeLinks(page, 'More actions')
    await dialog.getByRole('combobox', { name: 'Link a repository or pull request' }).fill('queue')
    await dialog.getByRole('option', { name: new RegExp(`${repository}#4`) }).click()
    await expect(dialog.getByRole('list', { name: 'Repositories and pull requests' }).getByText('Merged', { exact: true })).toBeVisible()
    await look(page, 'code-links-artifact')
    await page.keyboard.press('Escape')

    // With Code switched off in the space the action is gone, and so is the page's list.
    await op('workspace_update', { projectId, inProjectOnly: true, modules: { code: false } })
    await page.goto(at(spaceHref(projectId, `/pages/${note.id}`)))
    await expect(page.getByRole('heading', { level: 1, name: plan })).toBeVisible()
    await page.getByRole('button', { name: 'More page actions' }).click()
    await expect(page.getByRole('menuitem', { name: 'Copy link' })).toBeVisible()
    await expect(page.getByRole('menuitem', { name: 'Repositories and pull requests' })).toHaveCount(0)
    await expect(page.getByRole('link', { name: new RegExp(`${repository}#7`) })).toHaveCount(0)

    expect(errors).toEqual([])
  })
}
