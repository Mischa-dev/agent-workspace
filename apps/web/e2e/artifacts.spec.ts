import { expect, test } from '@playwright/test'

import { spaceHref } from '../src/app/href'
import { ports, storageStatePath, webOrigin } from './environment'
import { look, reviewSpace } from './support/review'

// AWD-340: artifacts. A person starts a temporary one from a template, keeps it and
// uses it; an agent's pick arrives while it is open; an agent makes one
// over a sheet's numbers in one call and revises it; then its designs,
// source, responses, a move and an embed in a page, at a desk and on a
// phone, light and dark. The bundle runs on the content site (the server's
// other loopback name here), in a frame that reaches nothing of the app.

// Screenshots a person will look at: twice the pixels.
// One device pixel per pixel here, unlike the other walks: a scale factor set
// on the page isn't one the browser carries into a frame on another site in
// the same way everywhere. CI's Chrome drew the artifact at twice the size
// inside a frame half as wide as its element, so a click aimed by the
// frame's own measurements landed beside the button and nothing was picked.
// A real screen has one scale for both.
test.use({ storageState: storageStatePath, deviceScaleFactor: 1 })

test.beforeEach(async ({ page }) => {
  await page.addInitScript(() => {
    // This runs in the artifact's frame too, which has no storage to write.
    if (window.top !== window) return
    window.localStorage.setItem(
      'agent-workspace:appearance:v2',
      JSON.stringify({ theme: 'system', overrides: {}, density: 'comfortable', textSize: 'default' }),
    )
  })
})

const CONTENT_HOST = `localhost:${ports.server}`

for (const width of [1440, 390] as const) {
  test(`an artifact is made, kept, used and revised at ${width}px`, async ({ page, playwright }) => {
    test.setTimeout(180_000)
    await page.setViewportSize({ width, height: width === 390 ? 844 : 900 })
    const errors: string[] = []
    page.on('pageerror', (error) => errors.push(error.message))
    const bare = await playwright.request.newContext({ baseURL: webOrigin, storageState: { cookies: [], origins: [] } })
    const { agent, op, projectId, tag, workspace } = await reviewSpace(page, bare)
    const home = spaceHref(projectId, '/artifacts', 'smoke-org')

    // Nothing here yet.
    await page.goto(home)
    await expect(page.getByRole('heading', { name: 'No artifacts yet' })).toBeVisible()
    await look(page, 'artifacts-empty')

    // A person starts one from a template.
    const title = `Onboarding flow ${tag}`
    await page.getByRole('button', { name: 'New artifact' }).first().click()
    const dialog = page.getByRole('dialog', { name: 'New artifact' })
    const heading = dialog.getByLabel('Heading', { exact: true })
    await expect(dialog.getByLabel('Start from')).toBeFocused()
    await heading.fill(title)
    await dialog.getByLabel('Options').fill('Checklist: every step on one page')
    await dialog.getByRole('button', { name: 'Create artifact' }).click()
    await expect(dialog.getByText('Give 2 to 6 options to compare.')).toBeVisible()
    await dialog.getByLabel('Options').fill('Checklist: every step on one page\nGuided tour: one step at a time')
    await dialog.getByLabel('Let people leave a note').check()
    // Its look: a name above it and an accent of its own.
    await dialog.getByLabel('Name above it (optional)').fill('Quokka Works')
    await dialog.getByLabel('Accent colour (optional)').fill('teal')
    await dialog.getByRole('button', { name: 'Create artifact' }).click()
    await expect(dialog.getByText('Give the accent colour as a hex colour, such as #1d4ed8.')).toBeVisible()
    await dialog.getByLabel('Accent colour (optional)').fill('#0f766e')
    // Artifacts are kept; a temporary one is a choice.
    await expect(dialog.getByLabel('Temporary')).not.toBeChecked()
    await dialog.getByLabel('Temporary').check()
    await look(page, 'artifacts-new')
    await dialog.getByRole('button', { name: 'Create artifact' }).click()
    await expect(page).toHaveURL(/\/artifacts\/[0-9a-f-]{36}$/)
    const artifactId = new URL(page.url()).pathname.split('/').pop() ?? ''

    // It opens as a temporary one: a working preview that doesn't collect yet.
    const frame = page.frameLocator(`iframe[title="${title}"]`)
    await expect(frame.getByRole('heading', { name: title })).toBeVisible()
    await expect(frame.getByText('Quokka Works')).toBeVisible()
    await expect(frame.getByText('Picks and notes open once this artifact is kept.')).toBeVisible()
    await expect(frame.getByRole('button', { name: 'Pick this one' }).first()).toBeDisabled()
    await expect(page.getByText(/^Temporary, archived/)).toBeVisible()
    await look(page, 'artifact-scratch')

    // The bundle runs on the content site, in a frame that can only run its
    // own scripts: it can't read the page around it, and it can't call the app.
    const shell = page.locator('iframe.aw-artifact-frame__window')
    await expect(shell).toHaveAttribute('sandbox', 'allow-scripts')
    expect(new URL((await shell.getAttribute('src')) ?? '').host).toBe(CONTENT_HOST)
    const inside = page.frames().find((candidate) => new URL(candidate.url()).host === CONTENT_HOST)
    if (!inside) throw new Error('The artifact’s frame did not load from the content site')
    const reach = await inside.evaluate(async (app) => {
      const tried: Record<string, string> = {}
      try {
        tried.parent = String(window.parent.document.title).length >= 0 ? 'read' : 'read'
      } catch {
        tried.parent = 'blocked'
      }
      try {
        tried.cookie = document.cookie === '' ? 'none' : 'has cookies'
      } catch {
        tried.cookie = 'blocked'
      }
      try {
        tried.storage = window.localStorage.length >= 0 ? 'open' : 'open'
      } catch {
        tried.storage = 'blocked'
      }
      try {
        const answer = await fetch(`${app}/api/v1/auth/session`, { credentials: 'include' })
        tried.api = `answered ${answer.status}`
      } catch {
        tried.api = 'blocked'
      }
      return tried
    }, webOrigin)
    expect(reach).toEqual({ parent: 'blocked', cookie: 'blocked', storage: 'blocked', api: 'blocked' })

    // Kept, it collects. The person picks one and leaves a note.
    // Keeping it opens the design again with a new pass, so the bundle is
    // told it collects now: wait for that frame, not the one being replaced.
    const scratchPass = await page.locator(`iframe[title="${title}"]`).getAttribute('src')
    await page.getByRole('button', { name: 'Keep', exact: true }).click()
    await expect(page.getByText(`${title} kept`)).toBeVisible()
    await expect(page.locator(`iframe[title="${title}"]`)).not.toHaveAttribute('src', scratchPass ?? '')
    await expect(frame.getByRole('button', { name: 'Pick this one' }).first()).toBeEnabled()
    // Whether the pick left the page at all, said when it doesn't show: a click that missed the button sends nothing.
    let asked = 0
    page.on('request', (request) => {
      if (request.url().includes('/ops/artifact_vote_set')) asked += 1
    })
    await frame.getByRole('button', { name: 'Pick this one' }).first().click()
    await expect(frame.getByRole('button', { name: 'Your pick' }))
      .toBeVisible()
      .catch((error: Error) => {
        throw new Error(`${error.message}\nVote requests the page sent: ${asked}`)
      })
    await expect(frame.getByText('1 pick', { exact: true })).toHaveCount(1)

    // A new title reaches the open page, and the design stays connected: it
    // says hello once, so a connection dropped by a rename would leave every
    // later pick and note unanswered until a reload.
    for (const next of [`${title} (final)`, title]) {
      const renamed = await agent.call('artifact_update', { artifactId, title: next }, workspace)
      expect(renamed.outcome, renamed.message).toBe('ok')
      await expect(page.getByRole('heading', { name: next, exact: true })).toBeVisible()
      await expect(page.locator(`iframe[title="${next}"]`)).toBeVisible()
    }

    // An agent picks the other one; the count arrives without a reload.
    const picked = await agent.call('artifact_vote_set', { artifactId, poll: 'pick', choice: 'o2' }, workspace)
    expect(picked.outcome, picked.message).toBe('ok')
    await expect(frame.getByText('1 pick', { exact: true })).toHaveCount(2)
    await frame.getByLabel('A note for whoever decides (optional)').fill('The tour hides step four until the end.')
    await frame.getByRole('button', { name: 'Send note' }).click()
    await expect(frame.getByText('Your note was sent.')).toBeVisible()
    await look(page, 'artifact-kept')

    // What it collected, for whoever manages responses.
    await page.getByRole('radio', { name: 'Responses' }).click()
    await expect(page.getByText('The tour hides step four until the end.')).toBeVisible()
    await expect(page.getByText('Guided tour', { exact: true })).toBeVisible()
    await expect(page.getByText('1 vote')).toHaveCount(2)
    // It waits for a decision; approving it says who decided and empties the waiting list.
    await expect(page.getByRole('radio', { name: 'Waiting (1)' })).toBeVisible()
    await page.getByRole('button', { name: /^Approve .+ response$/ }).click()
    await expect(page.getByText(/^Approved by /)).toBeVisible()
    await page.getByRole('radio', { name: 'Waiting', exact: true }).click()
    await expect(page.getByRole('heading', { name: 'Nothing waits for a decision' })).toBeVisible()
    await page.getByRole('radio', { name: 'All', exact: true }).click()
    await expect(page.getByRole('button', { name: /^Take back the decision/ })).toBeVisible()
    await look(page, 'artifact-responses')

    // Its source: each file of the design, readable in place.
    await page.getByRole('radio', { name: 'Source' }).click()
    await page.getByRole('button', { name: 'index.html' }).click()
    await expect(page.locator('.aw-artifact__code')).toContainText('<!doctype html>')
    await look(page, 'artifact-source')

    // An agent makes a what-if over a sheet's numbers in one call, and gets
    // back where it lives, who can open it and what it reads.
    const sheet = await op('sheet_create', {
      projectId,
      name: `Budget ${tag}`,
      cells: [
        { cell: 'A1', input: 'Item' }, { cell: 'B1', input: 'Cost' },
        { cell: 'A2', input: 'Venue' }, { cell: 'B2', input: '4200' },
        { cell: 'A3', input: 'Catering' }, { cell: 'B3', input: '1850' },
        { cell: 'A4', input: 'Travel' }, { cell: 'B4', input: '960' },
      ],
    })
    const whatIf = `Offsite budget ${tag}`
    const made = await agent.call(
      'artifact_create',
      { spaceId: projectId, title: whatIf, retention: 'kept', template: { key: 'what_if', inputs: { heading: whatIf, intro: 'Nudge a line to see the total.', sheetId: sheet.id, range: 'A2:B4' } } },
      workspace,
    )
    expect(made.outcome, made.message).toBe('ok')
    const budget = made.value as { artifact: { id: string; revision: number; url: string }; dependencies: Array<{ state: string }>; audience: { members: number } }
    expect(budget.dependencies.map((dependency) => dependency.state)).toEqual(['ok'])
    await page.goto(spaceHref(projectId, `/artifacts/${budget.artifact.id}`, 'smoke-org'))
    const numbers = page.frameLocator(`iframe[title="${whatIf}"]`)
    await expect(numbers.getByText('Catering', { exact: true })).toBeVisible()
    await expect(numbers.getByText('7,010').first()).toBeVisible()
    await look(page, 'artifact-what-if')

    // The agent revises it against the design it read; the earlier design stays.
    const revised = await agent.call(
      'artifact_update',
      {
        artifactId: budget.artifact.id,
        expectedRevision: budget.artifact.revision,
        note: 'Adds the unit',
        template: { key: 'what_if', inputs: { heading: whatIf, intro: 'Nudge a line to see the total.', sheetId: sheet.id, range: 'A2:B4', unit: 'EUR' } },
      },
      workspace,
    )
    expect(revised.outcome, revised.message).toBe('ok')
    await expect(numbers.getByText('EUR 7,010').first()).toBeVisible()
    const designs = page.getByRole('combobox', { name: 'Design' })
    await designs.selectOption('1')
    await expect(page.getByText('This is design 1')).toBeVisible()
    await look(page, 'artifact-older-design')
    await page.getByRole('radio', { name: 'Source' }).click()
    await page.getByRole('combobox', { name: 'Compare with' }).selectOption('2')
    await expect(page.getByText('Changed').first()).toBeVisible()
    await page.getByRole('radio', { name: 'Preview' }).click()
    await designs.selectOption('2')

    // A stale revise is refused with what to do next.
    const stale = await agent.call('artifact_update', { artifactId: budget.artifact.id, expectedRevision: 1, files: [{ path: 'extra.js', text: '// late' }] }, workspace)
    expect(stale.outcome).toBe('conflict')

    // Sized like a phone, to see how the design holds up.
    if (width === 1440) {
      await page.getByRole('radio', { name: 'Phone' }).click()
      await expect(page.locator('.aw-artifact-frame')).toHaveAttribute('data-device', 'phone')
      await expect(numbers.getByText('Catering', { exact: true })).toBeVisible()
      await look(page, 'artifact-phone-size')
      await page.getByRole('radio', { name: 'Fit' }).click()
    }

    // Moving it says who can open it now and who will.
    await page.getByRole('button', { name: 'More actions' }).click()
    await page.getByRole('menuitem', { name: 'Move to another space' }).click()
    const move = page.getByRole('dialog', { name: /^Move / })
    await move.getByLabel('Move to').selectOption({ label: 'My space (only you)' })
    await expect(move.getByText('After the move:')).toBeVisible()
    await expect(move.getByText('Only you can open it')).toBeVisible()
    await look(page, 'artifact-move')
    await move.getByRole('button', { name: 'Cancel' }).click()

    // In a page it is a card; the design runs only when someone asks.
    const doc = await op('page_create', {
      projectId,
      title: `Offsite plan ${tag}`,
      body: `What the offsite costs.\n\n[${whatIf}](/projects/${projectId}/artifacts/${budget.artifact.id} "embed")\n`,
    })
    await page.goto(spaceHref(projectId, `/pages/${doc.id}`, 'smoke-org'))
    const card = page.locator('.aw-artifact-card')
    await expect(card.getByRole('link', { name: whatIf })).toBeVisible()
    await expect(page.locator('iframe.aw-artifact-frame__window')).toHaveCount(0)
    await card.getByRole('button', { name: 'Show here' }).click()
    await expect(page.frameLocator(`iframe[title="${whatIf}"]`).getByText('Venue', { exact: true })).toBeVisible()
    await card.scrollIntoViewIfNeeded()
    await look(page, 'artifact-in-page')

    // Archived, it stops opening and can come back.
    await page.goto(spaceHref(projectId, `/artifacts/${artifactId}`, 'smoke-org'))
    await page.getByRole('button', { name: 'More actions' }).click()
    await page.getByRole('menuitem', { name: 'Archive' }).click()
    await expect(page.getByRole('heading', { name: 'This artifact is archived' })).toBeVisible()
    await look(page, 'artifact-archived')
    await page.goto(home)
    await expect(page.getByRole('link', { name: whatIf })).toBeVisible()
    await expect(page.getByRole('link', { name: title })).toHaveCount(0)
    await page.getByRole('radio', { name: 'Archived' }).click()
    await page.getByRole('listitem').filter({ hasText: title }).getByRole('button', { name: 'Restore' }).click()
    await expect(page.getByText(`${title} restored`)).toBeVisible()
    await page.getByRole('radio', { name: 'Open' }).click()
    await expect(page.getByRole('link', { name: title })).toBeVisible()
    await look(page, 'artifacts-list')

    await bare.dispose()
    expect(errors).toEqual([])
  })
}
