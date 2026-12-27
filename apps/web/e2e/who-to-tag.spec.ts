import { randomUUID } from 'node:crypto'
import path from 'node:path'

import { expect, test, type Page } from '@playwright/test'

import { screenshotDir, seededValue, storageStatePath, webOrigin } from './environment'
import { asAgent, workspaceId, writer } from './support/done'

// AWD-363: typing @ says what each agent is for and whether it can answer,
// and a tag that gets nowhere says why under the message.

test.use({ storageState: storageStatePath })

const shoot = async (page: Page, name: string) => {
  if (!process.env.E2E_LOOK) return
  for (const [size, viewport] of [['desktop', { width: 1440, height: 900 }], ['phone', { width: 390, height: 844 }]] as const) {
    await page.setViewportSize(viewport)
    // The sidebar slides away on a phone.
    await page.waitForTimeout(500)
    for (const scheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme: scheme })
      await page.screenshot({ path: path.join(screenshotDir, `${name}-${size}-${scheme}.png`) })
    }
  }
  await page.setViewportSize({ width: 1440, height: 900 })
  await page.emulateMedia({ colorScheme: 'light' })
}

test('the @ list says who can answer, and a tag that gets nowhere says why', async ({ page, context, playwright }) => {
  const space = seededValue('E2E_PROJECT_ID')
  await page.goto(`/projects/${space}/channels/${seededValue('E2E_CHANNEL_ID')}`)
  const bare = await playwright.request.newContext({ baseURL: webOrigin, storageState: { cookies: [], origins: [] } })
  const { request, headers } = await writer(context, page)
  const workspace = await workspaceId(request)
  const tag = randomUUID().slice(0, 4)
  const agent = async (name: string) => {
    const made = await request.post(`/api/v1/projects/${space}/external-agents`, {
      headers: headers(),
      data: { connectionName: `${name} runner`, displayName: name, handle: name.toLowerCase(), role: 'member', scopes: ['read', 'write'] },
    })
    expect(made.ok(), await made.text()).toBe(true)
    const body = (await made.json()) as { oneTimeCredential: { token: string }; connection: { actorId: string } }
    return { client: asAgent(bare, body.oneTimeCredential.token), id: body.connection.actorId }
  }
  // Anvil has never been in touch; Rook is here. By name Anvil comes first.
  await agent(`Anvil${tag}`)
  const rook = await agent(`Rook${tag}`)
  const here = await rook.client.call('briefing_get', {}, workspace)
  expect(here.outcome, JSON.stringify(here)).toBe('ok')

  // Whoever manages it says what it is for, on its own page.
  await page.goto(`/messages/agents/${rook.id}`)
  await page.getByLabel('What it’s for').fill('Reviews pull requests and answers questions about the code')
  await page.locator('[data-part="agent-identity"]').getByRole('button', { name: 'Save' }).click()
  await expect(page.getByText('What it’s for is saved')).toBeVisible()
  await shoot(page, 'who-to-tag-agent-page')

  await page.goto(`/projects/${space}/channels/${seededValue('E2E_CHANNEL_ID')}`)
  const box = page.getByRole('combobox', { name: 'Message #general' })
  await box.click()
  await page.keyboard.type('@')
  const ready = page.getByRole('option', { name: new RegExp(`Rook${tag}`) })
  const silent = page.getByRole('option', { name: new RegExp(`Anvil${tag}`) })
  await expect(ready).toContainText('Reviews pull requests')
  await expect(silent).toContainText('Never connected yet')
  await expect(page.getByText('Not answering now')).toBeVisible()
  const place = async (option: typeof ready) => Number((await option.getAttribute('id'))!.split('-').pop())
  expect(await place(ready)).toBeLessThan(await place(silent))
  await shoot(page, 'who-to-tag-list')

  // It can be tagged all the same, and the message says what comes of it.
  await silent.click()
  await page.keyboard.type('are you there?')
  await page.keyboard.press('Enter')
  await expect(page.getByText(`Anvil${tag} has never connected`)).toBeVisible()

  // The project's own worker, which nobody has signed in an account for.
  const setUp = await request.post(`/api/v1/projects/${space}/execution-profiles`, { headers: headers(randomUUID()), data: {} })
  expect(setUp.ok(), await setUp.text()).toBe(true)
  await box.click()
  await page.keyboard.type('@')
  await page.getByRole('option', { name: /Not set up/ }).click()
  await page.keyboard.type('plan the tablet app')
  await page.keyboard.press('Enter')
  await expect(page.getByText(/didn’t start/).first()).toBeVisible({ timeout: 20_000 })
  await shoot(page, 'who-to-tag-lines')
  await bare.dispose()
})
