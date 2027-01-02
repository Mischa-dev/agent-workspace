import { createServer, type IncomingMessage, type Server } from 'node:http'

import { expect, test, type Page } from '@playwright/test'

import { spaceHref } from '../src/app/href'
import { at } from './addresses'
import { ports, storageStatePath, webOrigin } from './environment'
import { freshSpace, look } from './support/review'

// M1.14: what a connected app draws. A small app runs here with a tab for
// each project, a card for Home and a settings panel. Connecting it shows
// none of them: its tab and card wait for the switch beside it, then open,
// answer a press and go away with the app. At a desk and on a phone, light
// and dark.

test.use({ storageState: storageStatePath })

const origin = `http://127.0.0.1:${ports.server + 3}`
let app: Server

const draw = (title: string, blocks: unknown[]) => ({ panel: { format: 'aw-panel/1', title, blocks } })

const builds = (running: boolean) =>
  draw('Builds', [
    { type: 'status', state: running ? 'working' : 'ok', label: running ? 'Build 215 is running' : 'Nothing is running' },
    {
      type: 'table',
      columns: [
        { id: 'build', label: 'Build' },
        { id: 'status', label: 'Status', kind: 'badge' },
        { id: 'branch', label: 'Branch' },
      ],
      rows: [
        { id: '214', cells: { build: '214', status: { text: 'passed', tone: 'success' }, branch: 'main' } },
        { id: '213', cells: { build: '213', status: { text: 'failed', tone: 'danger' }, branch: 'renderer-cleanup' } },
      ],
    },
    { type: 'buttons', items: [{ label: 'Start a build', action: { id: 'start' }, style: 'primary' }] },
  ])

const manifest = {
  format: 'agent-workspace-module/1',
  id: 'acme.builds',
  name: 'Builds',
  version: '1.0.0',
  description: 'Shows each build of the game.',
  publisher: { name: 'Acme' },
  baseUrl: `${origin}/workspace/`,
  install: 'install',
  account: { name: 'Builds' },
  scopes: [],
  panels: [
    { id: 'builds', slot: 'space.tab', title: 'Builds', entry: 'panels/builds' },
    { id: 'latest', slot: 'home.card', title: 'Latest build', entry: 'panels/latest' },
    { id: 'setup', slot: 'settings.module', title: 'Build settings', entry: 'panels/setup' },
  ],
}

async function text(request: IncomingMessage) {
  let body = ''
  for await (const chunk of request) body += String(chunk)
  return body
}

async function answer(path: string, body: string): Promise<unknown> {
  const sent = JSON.parse(body || '{}') as { action?: { id: string } | null; code?: string }
  switch (path) {
    case '/manifest.json':
      return manifest
    case '/workspace/install': {
      const traded = await fetch(`${webOrigin}/api/v1/connected-modules/token`, {
        method: 'POST',
        headers: { 'content-type': 'application/json' },
        body: JSON.stringify({ code: sent.code }),
      })
      if (!traded.ok) throw new Error(`The install code was refused (${traded.status})`)
      return {}
    }
    case '/workspace/panels/builds':
      return builds(sent.action?.id === 'start')
    case '/workspace/panels/latest':
      return draw('Latest build', [{ type: 'status', state: 'ok', label: 'Build 214 passed', detail: 'On main, in 5 minutes.' }])
    case '/workspace/panels/setup':
      return sent.action ? { done: { message: 'Saved.' } } : draw('Build settings', [{ type: 'buttons', items: [{ label: 'Use nightly builds', action: { id: 'nightly' }, style: 'primary' }] }])
    default:
      return null
  }
}

test.beforeAll(async () => {
  app = createServer((request, response) => {
    void text(request)
      .then((body) => answer(request.url ?? '', body))
      .then(
        (value) => response.writeHead(value ? 200 : 404, { 'content-type': 'application/json' }).end(JSON.stringify(value)),
        (error: unknown) => response.writeHead(500).end(String(error)),
      )
  })
  await new Promise<void>((resolve) => app.listen(ports.server + 3, '127.0.0.1', resolve))
})

test.afterAll(() => {
  app.close()
})

test.beforeEach(async ({ page }) => {
  await page.addInitScript(() => {
    window.localStorage.setItem('agent-workspace:appearance:v2', JSON.stringify({ theme: 'system', overrides: {}, density: 'comfortable', textSize: 'default' }))
  })
})

const addOns = at('/settings/workspace/features#add-ons')
const shows = (page: Page) => page.getByRole('switch', { name: 'Show tabs and cards from connected apps' })

async function openSidebar(page: Page, width: number) {
  await expect(page.getByRole('main').getByRole('heading').first()).toBeVisible()
  if (width === 390) await page.getByRole('button', { name: /open navigation/i }).first().click()
}

for (const width of [1440, 390]) {
  test(`a connected app’s tab and Home card start off, and show once turned on, at ${width}`, async ({ page }) => {
    test.setTimeout(180_000)
    await page.setViewportSize({ width, height: width === 390 ? 844 : 900 })
    await page.goto('/')
    const { op, projectId } = await freshSpace(page, 'Game')
    const installed = await op('connected_module_install', { url: `${origin}/manifest.json` })
    await expect.poll(async () => (await op('module_panel_list', { slot: 'home.card' })).panels.length, { timeout: 30_000 }).toBe(1)

    try {
      // Connected, and nothing is drawn: not in the project, not by its address, not on Home.
      const tab = at(spaceHref(projectId, `/apps/${installed.moduleId}/builds`))
      await page.goto(tab)
      await expect(page.getByText('This tab isn’t here')).toBeVisible()
      await openSidebar(page, width)
      await expect(page.getByRole('navigation', { name: 'Sidebar' }).getByRole('link', { name: 'Builds' })).toHaveCount(0)
      await page.goto(at('/home'))
      await expect(page.getByRole('heading', { level: 1 })).toBeVisible()
      await expect(page.getByText('Build 214 passed')).toHaveCount(0)

      // The switch sits beside the app.
      await page.goto(addOns)
      await expect(shows(page)).not.toBeChecked()
      await shows(page).click()
      await expect(shows(page)).toBeChecked()
      await shows(page).scrollIntoViewIfNeeded()
      await look(page, 'app-panels-switch')

      // The tab opens from the sidebar and answers a press.
      await page.goto(at(spaceHref(projectId)))
      await openSidebar(page, width)
      const row = page.getByRole('navigation', { name: 'Sidebar' }).getByRole('link', { name: 'Builds' })
      await expect(row).toBeVisible()
      await look(page, 'app-panels-sidebar')
      await row.click()
      await expect(page.getByRole('heading', { level: 1, name: 'Builds' })).toBeVisible()
      await expect(page.getByText('Nothing is running')).toBeVisible()
      await page.getByRole('button', { name: 'Start a build' }).click()
      await expect(page.getByText('Build 215 is running')).toBeVisible()
      await look(page, 'app-panels-tab')

      await page.goto(at('/home'))
      await expect(page.getByText('Build 214 passed')).toBeVisible()
      await look(page, 'app-panels-home')

      // The app's own settings open from its menu.
      await page.goto(addOns)
      await page.getByRole('listitem').filter({ hasText: 'By Acme' }).getByRole('button', { name: 'Builds actions' }).click()
      await page.getByRole('menuitem', { name: 'Build settings…' }).click()
      const settings = page.getByRole('dialog', { name: 'Build settings' })
      await expect(settings.getByRole('button', { name: 'Use nightly builds' })).toBeVisible()
      await look(page, 'app-panels-settings')
      await settings.getByRole('button', { name: 'Use nightly builds' }).click()
      await expect(settings).toBeHidden()
      await expect(page.getByText('Saved.')).toBeVisible()

      // Disconnected while a page is open, its card goes from Home.
      await page.goto(at('/home'))
      await expect(page.getByText('Build 214 passed')).toBeVisible()
      await op('connected_module_revoke', { moduleId: installed.moduleId })
      await expect(page.getByText('Build 214 passed')).toHaveCount(0)
    } finally {
      // Leave the workspace as the next spec expects it.
      await op('connected_module_revoke', { moduleId: installed.moduleId }).catch(() => undefined)
      await op('layout_update', { projectId: 'workspace', wholeWorkspace: true })
    }
  })
}
