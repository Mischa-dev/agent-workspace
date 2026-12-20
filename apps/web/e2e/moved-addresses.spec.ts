import { expect, test } from '@playwright/test'

import { spaceHref } from '../src/app/href'
import { storageStatePath, webOrigin } from './environment'
import { reviewSpace } from './support/review'

// AWD-340: an address kept from before a thing moved still opens it. The
// hard case is a draft that left someone's own space: nobody else can open
// that space, so the old address names a place the reader is refused, and
// the thing must be found by its id instead. Here an agent drafts a sheet
// and an artifact in its own space, moves both into a project, and the
// person follows the addresses the drafts had.

test.use({ storageState: storageStatePath })

test('an address from before a move out of a private space leads to the thing', async ({ page, playwright }) => {
  test.setTimeout(120_000)
  await page.setViewportSize({ width: 1440, height: 900 })
  const bare = await playwright.request.newContext({ baseURL: webOrigin, storageState: { cookies: [], origins: [] } })
  const { agent, projectId, tag, workspace } = await reviewSpace(page, bare)
  const call = async <T,>(name: string, input: Record<string, unknown>) => {
    const answer = await agent.call(name, input, workspace)
    expect(answer.outcome, `${name}: ${answer.message}`).toBe('ok')
    return answer.value as T
  }
  const own = await call<{ id: string }>('space_personal_get', {})

  const sheetName = `Draft numbers ${tag}`
  const sheet = await call<{ id: string }>('sheet_create', { projectId: own.id, name: sheetName, cells: [{ cell: 'A1', input: 'Venue' }, { cell: 'B1', input: '4200' }] })
  await call('doc_move', { id: sheet.id, toSpaceId: projectId })

  const artifactTitle = `Draft options ${tag}`
  const made = await call<{ artifact: { id: string } }>('artifact_create', {
    spaceId: own.id,
    title: artifactTitle,
    retention: 'kept',
    files: [{ path: 'index.html', text: '<!doctype html><title>Draft</title><p>One option.</p>' }],
  })
  await call('artifact_move', { artifactId: made.artifact.id, toSpaceId: projectId })

  // The sheet's old address names the agent's own space, which this person can't open.
  await page.goto(spaceHref(own.id, `/sheets/${sheet.id}`, 'smoke-org'))
  await expect(page.getByRole('heading', { name: sheetName })).toBeVisible()
  await expect(page).toHaveURL(new RegExp(`/${projectId}/sheets/${sheet.id}`))

  // The artifact's old address, pinned to its first design, keeps the design.
  await page.goto(`${spaceHref(own.id, `/artifacts/${made.artifact.id}`, 'smoke-org')}?design=1`)
  await expect(page.getByRole('heading', { name: artifactTitle })).toBeVisible()
  await expect(page).toHaveURL(new RegExp(`/${projectId}/artifacts/${made.artifact.id}\\?design=1$`))
})
