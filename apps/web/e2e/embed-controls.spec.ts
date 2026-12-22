import { expect, test, type Page } from '@playwright/test'

import { spaceHref, workspaceHref } from '../src/app/href'
import { at } from './addresses'
import { storageStatePath } from './environment'
import { freshSpace, look } from './support/review'

// AWD-340: what a writer can do with something shown in a page. A review
// page shows a budget's range, a whiteboard's frame and an artifact. Each
// has a menu in its corner. The budget's values are kept as a copy: a table
// of the page's own, which stays when the sheet changes. The frame is kept
// as a picture. The artifact stays on the design that is current, through a
// newer one being saved, and then follows the newest again. At a desk and
// on a phone, light and dark.

test.use({ storageState: storageStatePath })

test.beforeEach(async ({ page }) => {
  await page.addInitScript(() => {
    // This runs in the artifact's frame too, which has no storage to write.
    if (window.top !== window) return
    window.localStorage.setItem('agent-workspace:appearance:v2', JSON.stringify({ theme: 'system', overrides: {}, density: 'comfortable', textSize: 'default' }))
  })
})

/** Opens the menu in the corner of the embed that shows `text`. */
async function embedMenu(page: Page, text: string, label: string) {
  const embed = page.locator('.aw-live .aw-embed').filter({ hasText: text }).first()
  await embed.scrollIntoViewIfNeeded()
  await embed.hover()
  await embed.getByRole('button', { name: `Actions for ${label}` }).click()
  return embed
}

for (const width of [1440, 390] as const) {
  test(`an embed is kept as a copy, or stays on a design, at ${width}px`, async ({ page }) => {
    test.setTimeout(180_000)
    await page.setViewportSize({ width, height: width === 390 ? 844 : 900 })
    const errors: string[] = []
    page.on('pageerror', (error) => errors.push(error.message))
    await page.goto('/')
    await expect(page.getByRole('heading', { level: 1 })).toBeVisible()
    const { op, projectId, tag, workspace } = await freshSpace(page, 'Quarter review')

    const budget = `Budget ${tag}`
    const sheet = await op('sheet_create', {
      projectId,
      name: budget,
      cells: [
        { cell: 'A1', input: 'Item' },
        { cell: 'B1', input: 'Cost' },
        { cell: 'A2', input: 'Venue' },
        { cell: 'B2', input: '4200' },
        { cell: 'A3', input: 'Catering' },
        { cell: 'B3', input: '2810' },
      ],
    })
    const board = await op('whiteboard_create', {
      projectId,
      title: `Planning ${tag}`,
      operations: [
        { op: 'add', type: 'frame', id: 'ideas', name: 'Ideas', x: 0, y: 0, width: 800, height: 420 },
        { op: 'add', type: 'rectangle', id: 'ship', x: 60, y: 90, width: 240, height: 120, text: 'Ship in March', frameId: 'ideas' },
        { op: 'add', type: 'rectangle', id: 'wait', x: 380, y: 90, width: 240, height: 120, text: 'Wait for the audit', frameId: 'ideas' },
      ],
    })
    const poll = `Which venue ${tag}`
    const form = (heading: string) => ({ key: 'form', inputs: { heading, fields: [{ id: 'pick', label: 'Your pick' }] } })
    const made = await op('artifact_create', { spaceId: projectId, title: poll, retention: 'kept', template: form('Which venue?') })
    const second = await op('artifact_update', { artifactId: made.artifact.id, expectedRevision: made.artifact.revision, note: 'Asks by Friday', template: form('Which venue, by Friday?') })
    const title = `Review ${tag}`
    const note = await op('page_create', {
      projectId,
      title,
      body: [
        '# Quarter review',
        'What we planned to spend:',
        `[${budget}](${spaceHref(projectId, `/sheets/${sheet.id}`, workspace)}?range=A1:B3 "embed")`,
        'What the workshop came up with:',
        `[Ideas](${workspaceHref(workspace, `/whiteboards/${board.whiteboard.id}`)}?frame=ideas "embed")`,
        'And the question we sent round:',
        `[${poll}](${spaceHref(projectId, `/artifacts/${made.artifact.id}`, workspace)} "embed")`,
        'Decisions follow next week.',
      ].join('\n\n'),
    })

    await page.goto(at(spaceHref(projectId, `/pages/${note.id}`)))
    await expect(page.getByRole('heading', { level: 1, name: title })).toBeVisible()
    const editor = page.locator('.aw-live__page')
    await expect(editor.getByRole('cell', { name: '4,200' })).toBeVisible()

    // The sheet's menu: it follows its source, and can be kept as a copy.
    const range = await embedMenu(page, budget, budget)
    await expect(range.getByText('Follows its source')).toBeVisible()
    await expect(page.getByRole('menuitem', { name: 'Open' })).toBeVisible()
    await expect(page.getByRole('menuitem', { name: 'Stay on what it shows now' })).toHaveCount(0)
    await look(page, 'embed-menu')
    await page.getByRole('menuitem', { name: 'Keep a copy here…' }).click()
    const ask = page.getByRole('dialog', { name: 'Keep a copy in this page?' })
    await expect(ask).toContainText('everyone who can read this page reads it, including people who can’t open the source')
    await look(page, 'embed-keep-ask')
    await ask.getByRole('button', { name: 'Keep a copy' }).click()
    await expect(ask).toHaveCount(0)
    // The live one is gone; a table of the page's own holds the values, with where they came from.
    await expect(page.locator('.aw-live .aw-embed').filter({ hasText: budget })).toHaveCount(0)
    const kept = editor.locator('table').filter({ hasText: 'Venue' })
    await expect(kept.getByRole('columnheader', { name: 'Cost' })).toBeVisible()
    await expect(kept.getByRole('cell', { name: '4,200' })).toBeVisible()
    await expect(editor.getByText('Copied from')).toBeVisible()
    await expect(editor.getByRole('link', { name: budget })).toBeVisible()

    // The frame is kept as a picture of the page's own.
    await embedMenu(page, 'Ideas', 'Ideas')
    await page.getByRole('menuitem', { name: 'Keep a copy here…' }).click()
    await ask.getByRole('button', { name: 'Keep a copy' }).click()
    await expect(ask).toHaveCount(0)
    await expect(editor.getByRole('img', { name: /Ideas/ })).toBeVisible()
    await expect(editor.getByRole('link', { name: `Ideas, Planning ${tag}` })).toBeVisible()

    // The artifact stays on the design that is current now.
    const artifact = await embedMenu(page, poll, poll)
    await expect(artifact.getByText('Follows the newest design')).toBeVisible()
    await page.getByRole('menuitem', { name: 'Stay on what it shows now' }).click()
    await expect(artifact.getByText(`Stays on design ${second.artifact.revision}`)).toBeVisible()
    await expect(page.getByText('Saved', { exact: true })).toBeVisible()
    await editor.getByText('Copied from').first().scrollIntoViewIfNeeded()
    await look(page, 'embed-kept')

    // The sheet changes and a newer design is saved: the page shows what it kept.
    await op('sheet_update', { projectId, sheet: sheet.id, cells: [{ cell: 'B2', input: '9999' }] })
    await op('artifact_update', { artifactId: made.artifact.id, expectedRevision: second.artifact.revision, note: 'Asks by Monday', template: form('Which venue, by Monday?') })
    await page.reload()
    await expect(page.getByRole('heading', { level: 1, name: title })).toBeVisible()
    await expect(editor.locator('table').filter({ hasText: 'Venue' }).getByRole('cell', { name: '4,200' })).toBeVisible()
    await expect(editor.getByText('9,999')).toHaveCount(0)
    const stays = page.locator('.aw-live .aw-embed').filter({ hasText: poll }).first()
    await stays.scrollIntoViewIfNeeded()
    await expect(stays.getByText(`Stays on design ${second.artifact.revision}`)).toBeVisible()
    await expect(stays.getByText(`Design ${second.artifact.revision} of 3, kept as it was`)).toBeVisible()
    await stays.getByRole('button', { name: 'Show here' }).click()
    await expect(stays.frameLocator('iframe').getByText('Which venue, by Friday?')).toBeVisible()
    await stays.hover()
    await look(page, 'embed-stays')

    // And it follows the newest again when asked.
    await embedMenu(page, poll, poll)
    await page.getByRole('menuitem', { name: 'Follow the newest design' }).click()
    await expect(stays.getByText('Follows the newest design')).toBeVisible()
    await expect(stays.frameLocator('iframe').getByText('Which venue, by Monday?')).toBeVisible()

    expect(errors).toEqual([])
  })
}
