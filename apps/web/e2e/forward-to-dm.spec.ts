import { randomUUID } from 'node:crypto'

import { expect, test, type Page } from '@playwright/test'

import { spaceHref } from '../src/app/href'
import { at } from './addresses'
import { screenshotDir, seededValue, storageStatePath, webOrigin } from './environment'
import { asAgent, workspaceId, writer } from './support/done'

// AWD-323: forward a synthetic channel message into an existing DM with an
// agent, from a desktop and from a phone. The DM is first in the list, the
// text is shared by default, and the agent reads it through its own
// connection as quoted words, with no way into the channel it came from.

test.use({ storageState: storageStatePath })

const text = (value: string) => ({ content: { version: 1, nodes: [{ type: 'text', text: value }] } })

const sizes = [
  { name: 'desktop', viewport: { width: 1440, height: 900 }, touch: false },
  { name: 'phone', viewport: { width: 390, height: 844 }, touch: true },
] as const

for (const size of sizes) {
  test.describe(size.name, () => {
    test.use({ viewport: size.viewport, hasTouch: size.touch, isMobile: size.touch })

    test('forwards a message into an agent DM, its text shared', async ({ page, context, playwright }) => {
      test.setTimeout(120_000)
      await page.goto(at('/messages'))
      const { request, headers } = await writer(context, page)
      const workspace = await workspaceId(request)
      const project = seededValue('E2E_PROJECT_ID')
      const tag = randomUUID().slice(0, 6)
      const made = await request.post(`/api/v1/projects/${project}/external-agents`, {
        headers: headers(),
        data: { connectionName: `Relay ${tag}`, displayName: `Relay ${tag}`, handle: `relay-${tag}`, role: 'member', scopes: ['read', 'write'] },
      })
      expect(made.ok(), await made.text()).toBe(true)
      const { connection, oneTimeCredential } = (await made.json()) as {
        connection: { actorId: string }
        oneTimeCredential: { token: string }
      }
      const op = async <T,>(name: string, data: Record<string, unknown>) => {
        const response = await request.post(`/api/v2/w/${workspace}/ops/${name}`, { headers: headers(randomUUID()), data })
        expect(response.ok(), await response.text()).toBe(true)
        const body = (await response.json()) as { value?: T } & T
        return body.value ?? body
      }
      // An existing DM with the agent, and a channel the agent isn't in.
      const dm = (await op<{ conversation: { id: string } }>('conversation_start', { people: [connection.actorId], text: 'Morning.' })).conversation.id
      const room = await op<{ id: string }>('channel_create', { projectId: project, name: `plans-${tag}`, private: true })
      const words = `Synthetic plan ${tag}: the beta ships Friday.`
      await op('message_send', { conversationId: room.id, ...text(words) })

      await page.goto(spaceHref(project, `/channels/${room.id}`))
      const message = page.locator('article.aw-msg', { hasText: words })
      await expect(message).toBeVisible()
      await openForward(page, message, size.touch)

      const dialog = page.getByRole('dialog', { name: 'Forward message' })
      await expect(dialog).toBeVisible()
      // The DM comes first, before any channel, and the share box is ticked.
      const rows = dialog.locator('.aw-dest__row')
      await expect(rows.first()).toContainText(`Relay ${tag}`)
      await expect(dialog.getByRole('checkbox', { name: 'Share the message text' })).toBeChecked()
      await dialog.getByRole('searchbox', { name: 'Forward to' }).fill(`relay-${tag}`)
      await expect(rows).toHaveCount(1)
      await rows.first().click()
      await expect(dialog.getByText(`Everyone in Relay ${tag} can read the text`)).toBeVisible()
      await expect(dialog.getByRole('button', { name: 'Forward' })).toBeEnabled()
      for (const scheme of ['light', 'dark'] as const) {
        await page.emulateMedia({ colorScheme: scheme })
        await page.screenshot({ path: `${screenshotDir}/awd323/forward-dialog-${size.name}-${scheme}.png` })
      }
      await page.emulateMedia({ colorScheme: 'light' })
      await dialog.getByRole('textbox', { name: 'Add a message (optional)' }).fill('For the release notes.')
      await dialog.getByRole('button', { name: 'Forward' }).click()
      await expect(dialog).toBeHidden()

      // The agent reads the shared text through its own connection, and can't open the channel.
      const bare = await playwright.request.newContext({ baseURL: webOrigin, storageState: { cookies: [], origins: [] } })
      const agent = asAgent(bare, oneTimeCredential.token)
      const read = (await agent.call('conversation_get', { conversationId: dm }, workspace)) as {
        outcome: string
        value?: { messages: Array<{ text: string; forwarded?: { text?: string; shared?: boolean; trust?: string } }> }
      }
      expect(read.outcome, JSON.stringify(read)).toBe('ok')
      const forward = read.value?.messages.find((item) => item.forwarded)
      expect(forward?.text).toBe('For the release notes.')
      expect(forward?.forwarded).toMatchObject({ text: words, shared: true, trust: 'content' })
      const channel = await agent.call('conversation_get', { conversationId: room.id }, workspace)
      expect(channel.outcome).not.toBe('ok')

      // The DM shows the quote, with who said it and where.
      await page.goto(at(`/messages/${dm}`))
      const quote = page.locator('.aw-forward', { hasText: words })
      await expect(quote).toBeVisible()
      await expect(quote).toContainText(`in #plans-${tag}`)
      for (const scheme of ['light', 'dark'] as const) {
        await page.emulateMedia({ colorScheme: scheme })
        await page.screenshot({ path: `${screenshotDir}/awd323/forwarded-in-dm-${size.name}-${scheme}.png` })
      }
      await bare.dispose()
    })
  })
}

/** Opens Forward from a message's More menu: by hover on a desktop, by tapping the message on a phone. */
async function openForward(page: Page, message: ReturnType<Page['locator']>, touch: boolean) {
  if (touch) await message.tap()
  else await message.hover()
  await message.getByRole('button', { name: 'More' }).click()
  await page.getByRole('menuitem', { name: 'Forward…' }).click()
}
