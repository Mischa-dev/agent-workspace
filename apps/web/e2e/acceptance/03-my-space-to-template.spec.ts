import { expect, test } from '@playwright/test'

import { spaceHref } from '../../src/app/href'
import { at } from '../addresses'
import { storageStatePath, webOrigin } from '../environment'
import { APPEARANCE, agentIn, notBuilt, withoutIds } from '../support/acceptance'
import { freshSpace, look } from '../support/review'

// AWD-340, acceptance scenario 3. A draft begins in My space, beside things
// that are nobody else's business. An agent is let into the draft alone and
// helps with it. The result is copied into a project, saved as a template
// and started again in a different project, where it takes that project's
// name; a form made the same way gets a new look and new questions. Nothing
// private travels: not the other things in My space, not the comments, not
// who the draft was shared with, not the answers the form collected.

test.use({ storageState: storageStatePath, deviceScaleFactor: 1 })

test.beforeEach(async ({ page }) => {
  await page.addInitScript(APPEARANCE)
})

test('3. a draft in My space gets an agent’s help, is copied into a project, becomes a template and starts again elsewhere', async ({ page, playwright }) => {
  test.setTimeout(300_000)
  await page.setViewportSize({ width: 1440, height: 900 })
  const errors: string[] = []
  page.on('pageerror', (error) => errors.push(error.message))
  await page.goto('/')
  await expect(page.getByRole('heading', { level: 1 })).toBeVisible()
  const { op, projectId, tag, workspace } = await freshSpace(page, 'Launch')
  const project = `Launch ${tag}`
  const retail = `Retail ${tag}`
  const elsewhere = await op('space_create', { name: retail, key: `RT${tag.toUpperCase()}` })
  const bare = await playwright.request.newContext({ baseURL: webOrigin, storageState: { cookies: [], origins: [] } })
  const finch = await agentIn(page, bare, projectId, 'Finch')
  const mine = await op('space_personal_get', {})

  // The draft, and what else My space holds.
  const title = `Launch brief ${tag}`
  const draft = await op('page_create', { projectId: mine.id, title, body: '# Brief for {{project}}\n\nWhy now.\n\n## Open questions\n\n- Price\n' })
  const payTitle = `Pay review ${tag}`
  const pay = await op('page_create', { projectId: mine.id, title: payTitle, body: `Asking for 4100 a month (${tag}).` })
  const savings = await op('sheet_create', { projectId: mine.id, name: `Savings ${tag}`, cells: [{ cell: 'A1', input: 'Saved' }, { cell: 'B1', input: '18250' }] })
  const doubt = `Not sure the price holds (${tag}).`
  await op('page_comment_create', { pageId: draft.id, text: doubt })

  // The agent is in the project, which gives it nothing in My space.
  for (const refused of [
    await finch.call('page_get', { pageId: draft.id }),
    await finch.call('page_get', { pageId: pay.id }),
    await finch.call('sheet_get', { projectId: mine.id, sheet: savings.id }),
  ]) {
    expect(refused.outcome, JSON.stringify(refused).slice(0, 300)).not.toBe('ok')
  }

  // The person lets it into the draft, and only the draft, to edit.
  await op('thing_share_add', { kind: 'page', id: draft.id, account: finch.actorId, level: 'edit' })
  const draftAddress = at(spaceHref(mine.id, `/pages/${draft.id}`, workspace))
  await page.goto(draftAddress)
  await expect(page.getByRole('heading', { level: 1, name: title })).toBeVisible()
  await page.getByRole('button', { name: 'Share' }).click()
  const sharing = page.getByRole('dialog')
  await expect(sharing.getByText('Finch').first()).toBeVisible()
  await look(page, 'acceptance-3-shared-with-agent')
  await page.keyboard.press('Escape')

  // It reads the draft and adds to it.
  const read = await finch.done('page_get', { pageId: draft.id })
  expect(JSON.stringify(read)).toContain('Why now.')
  await finch.done('page_update_blocks', {
    pageId: draft.id,
    edits: [{ op: 'append', markdown: '## Risks\n\n- The supplier needs six weeks.' }],
    note: 'Adds the risks',
  })
  // The rest of My space stays closed to it: reading, listing, searching, and making anything there.
  for (const refused of [
    await finch.call('page_get', { pageId: pay.id }),
    await finch.call('sheet_get', { projectId: mine.id, sheet: savings.id }),
    await finch.call('doc_list', { spaceId: mine.id }),
    await finch.call('page_create', { projectId: mine.id, title: `Left by Finch ${tag}`, body: 'Hello.' }),
  ]) {
    expect(refused.outcome, JSON.stringify(refused).slice(0, 300)).not.toBe('ok')
    expect(withoutIds(JSON.stringify(refused))).not.toContain('4100')
  }
  for (const words of [payTitle, '4100', `Savings ${tag}`]) {
    const found = await finch.call('workspace_search', { query: words })
    expect(JSON.stringify(found)).not.toContain(pay.id)
    expect(JSON.stringify(found)).not.toContain(savings.id)
  }
  notBuilt('An agent can’t be given leave to make something new in a person’s My space: it works on what is shared with it by name, and the person copies or saves the result themselves.')

  // The person copies the result into the project, and is told who will open it there.
  await page.reload()
  await expect(page.getByText('The supplier needs six weeks.')).toBeVisible()
  await page.getByRole('button', { name: 'More page actions' }).click()
  await page.getByRole('menuitem', { name: 'Make a copy' }).click()
  const copying = page.getByRole('dialog', { name: `Copy “${title}”` })
  await expect(copying.getByText('Only you can open it.')).toBeVisible()
  await copying.getByLabel('Copy to').selectOption({ label: project })
  await expect(copying.getByText(new RegExp(`of ${project} can open it\\.`))).toBeVisible()
  await look(page, 'acceptance-3-copy-into-project')
  await copying.getByRole('button', { name: 'Make a copy' }).click()
  await expect(page.getByText(`Copied to ${project}`)).toBeVisible()
  await page.getByRole('button', { name: 'Open the copy' }).click()
  await expect(page).toHaveURL(new RegExp(`/s/${projectId}/pages/`))
  const copyId = new URL(page.url()).pathname.split('/').at(-1) ?? ''
  expect(copyId).not.toBe(draft.id)
  await expect(page.getByText('The supplier needs six weeks.')).toBeVisible()
  // The copy carries the words: no comments, no shares with named accounts, and nothing else from My space.
  await expect(page.getByText(doubt)).toHaveCount(0)
  expect((await op('page_comment_list', { pageId: copyId })).threads).toEqual([])
  expect((await op('thing_share_list', { kind: 'page', id: copyId })).accounts).toEqual([])
  // The draft is where it was, still shared with the agent, its comment in place.
  expect((await op('thing_get', { kind: 'page', id: draft.id })).thing.spaceId).toBe(mine.id)
  expect((await op('thing_share_list', { kind: 'page', id: draft.id })).accounts.map((shared) => shared.account)).toEqual([finch.actorId])
  expect((await op('page_comment_list', { pageId: draft.id })).threads).toHaveLength(1)
  // Being in the project, the agent reads the copy by its membership; the pay review stays out of reach.
  expect((await finch.call('page_get', { pageId: copyId })).outcome).toBe('ok')
  expect((await finch.call('page_get', { pageId: pay.id })).outcome).not.toBe('ok')

  // The copy is saved as a template for the workspace.
  await page.getByRole('button', { name: 'More page actions' }).click()
  await page.getByRole('menuitem', { name: 'Save as template' }).click()
  const saving = page.getByRole('dialog', { name: `Save “${title}” as a template` })
  await saving.getByLabel('Save to').selectOption({ label: 'The workspace’s templates' })
  await look(page, 'acceptance-3-save-template')
  await saving.getByRole('button', { name: 'Save as template' }).click()
  await expect(page.getByText(`“${title} template” saved as a template`)).toBeVisible()

  // In a different project it starts a page that names that project.
  await page.goto(at(spaceHref(elsewhere.id, '/templates', workspace)))
  await page.getByRole('button', { name: `Use ${title} template` }).click()
  await page.getByRole('dialog', { name: `Start from ${title} template` }).getByRole('button', { name: 'Create page' }).click()
  await expect(page.getByRole('heading', { name: `Brief for ${retail}` })).toBeVisible()
  await expect(page).toHaveURL(new RegExp(`/s/${elsewhere.id}/pages/`))
  const startedId = new URL(page.url()).pathname.split('/').at(-1) ?? ''
  await expect(page.getByText('The supplier needs six weeks.')).toBeVisible()
  await expect(page.getByText(doubt)).toHaveCount(0)
  await look(page, 'acceptance-3-started-elsewhere')
  expect((await op('page_comment_list', { pageId: startedId })).threads).toEqual([])
  expect((await op('thing_share_list', { kind: 'page', id: startedId })).accounts).toEqual([])
  // The agent isn't in that project, so the new page isn't its to read.
  expect((await finch.call('page_get', { pageId: startedId })).outcome).not.toBe('ok')

  // A form made the same way: drafted in My space with a look of its own, and answered once.
  const form = `Launch sign-up ${tag}`
  const drafted = await op('artifact_create', {
    spaceId: mine.id,
    title: form,
    retention: 'kept',
    template: {
      key: 'form',
      inputs: {
        heading: 'Join the launch list',
        intro: 'We write once, on the day.',
        fields: [{ id: 'q1', label: 'Where do you shop?', type: 'long_text' }],
        brand: { pack: 'generic', name: `Launch ${tag}`, accent: '#1d4ed8' },
      },
    },
  })
  const answer = `Only at the corner shop (${tag}).`
  await op('artifact_response_send', { artifactId: drafted.artifact.id, channel: 'responses', payload: { q1: answer } })
  expect((await op('artifact_response_list', { artifactId: drafted.artifact.id })).responses).toHaveLength(1)
  // Copied into the project and saved as a template, it holds the design and none of the answers.
  const inProject = await op('artifact_duplicate', { artifactId: drafted.artifact.id, toSpaceId: projectId, retention: 'kept' })
  expect(inProject.artifact.spaceId).toBe(projectId)
  expect((await op('artifact_response_list', { artifactId: inProject.artifact.id })).responses).toEqual([])
  const template = await op('thing_template_save', { kind: 'artifact', id: inProject.artifact.id, title: `${form} template` })
  // Started in the other project, then given that project's look and questions.
  const started = await op('thing_from_template', { kind: 'artifact', templateId: template.id, toSpaceId: elsewhere.id, title: `Retail sign-up ${tag}` })
  expect(started.spaceId).toBe(elsewhere.id)
  expect(started.templateId).toBe(template.id)
  expect((await op('artifact_response_list', { artifactId: started.id })).responses).toEqual([])
  await op('artifact_update', {
    artifactId: started.id,
    expectedRevision: 1,
    note: 'Retail’s look and questions',
    template: {
      key: 'form',
      inputs: {
        heading: 'Join the retail list',
        intro: 'One letter a month.',
        fields: [
          { id: 'q1', label: 'Which shop is yours?', type: 'long_text' },
          { id: 'q2', label: 'What should we stock?', type: 'long_text' },
        ],
        brand: { pack: 'generic', name: retail, accent: '#0f766e' },
      },
    },
  })
  notBuilt('Starting from a saved artifact template doesn’t ask for a look or inputs in the dialog: they are set on the new artifact afterwards (artifact_update), by a person’s agent or a connected app.')
  await page.goto(at(spaceHref(elsewhere.id, `/artifacts/${started.id}`, workspace)))
  await expect(page.getByRole('heading', { level: 1, name: `Retail sign-up ${tag}` })).toBeVisible()
  const frame = page.frameLocator(`iframe[title="Retail sign-up ${tag}"]`)
  await expect(frame.getByText('Join the retail list')).toBeVisible()
  await expect(frame.getByText(retail).first()).toBeVisible()
  await expect(frame.getByText('What should we stock?')).toBeVisible()
  await expect(frame.getByText('Join the launch list')).toHaveCount(0)
  await expect(frame.getByText(`Launch ${tag}`)).toHaveCount(0)
  await look(page, 'acceptance-3-form-rebranded')
  // The draft in My space keeps its own look, and its answer, which only its owner reads.
  const kept = await op('artifact_response_list', { artifactId: drafted.artifact.id })
  expect(JSON.stringify(kept.responses)).toContain(answer)
  expect((await finch.call('artifact_response_list', { artifactId: drafted.artifact.id })).outcome).not.toBe('ok')
  expect((await finch.call('artifact_get', { artifactId: drafted.artifact.id })).outcome).not.toBe('ok')

  expect(errors).toEqual([])
})
