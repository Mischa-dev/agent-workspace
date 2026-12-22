import { spawn, type ChildProcess } from 'node:child_process'
import path from 'node:path'

import { expect, test, type Page } from '@playwright/test'

import { spaceHref } from '../src/app/href'
import { at } from './addresses'
import { outputRoot, ports, repoRoot, storageStatePath, webOrigin } from './environment'
import { freshSpace, look } from './support/review'

// AWD-340: files in an outside store. The example connector runs here
// against its stand-in for the store's API (nothing leaves this machine),
// is installed as a connected module, and then: Docs offers "From a file
// source…", the store's folders are browsed, a Markdown file comes in as a
// page and a CSV file as a sheet; the page's menu sends a copy back as a
// Word file into a folder, and that file is brought in again and still
// reads the same; the sheet's menu sends its values as CSV. At a desk and
// on a phone, light and dark.

test.use({ storageState: storageStatePath })

const connectorOrigin = `http://127.0.0.1:${ports.server + 3}`
let connector: ChildProcess | undefined

test.beforeAll(async () => {
  connector = spawn(process.execPath, [path.join(repoRoot, 'examples/drive-file-source/test/demo.mjs')], {
    env: {
      PATH: process.env.PATH,
      WORKSPACE_URL: webOrigin,
      PORT: String(ports.server + 3),
      // The same state across a restarted worker: the workspace keeps the install.
      STATE_FILE: path.join(outputRoot, 'state', 'drive-file-source.json'),
    },
    stdio: ['ignore', 'pipe', 'inherit'],
  })
  await new Promise<void>((resolve, reject) => {
    const running = connector!
    running.once('exit', (code) => reject(new Error(`The connector stopped (${code})`)))
    running.stdout!.on('data', (chunk: Buffer) => {
      if (chunk.toString().includes('ready')) resolve()
    })
  })
})

test.afterAll(() => {
  connector?.kill()
})

test.beforeEach(async ({ page }) => {
  await page.addInitScript(() => {
    window.localStorage.setItem('agent-workspace:appearance:v2', JSON.stringify({ theme: 'system', overrides: {}, density: 'comfortable', textSize: 'default' }))
  })
})

async function bringIn(page: Page, space: string) {
  await page.goto(at(spaceHref(space, '/docs')))
  await page.getByRole('button', { name: 'New', exact: true }).first().click()
  await page.getByRole('menuitem', { name: 'From a file source…' }).click()
  const dialog = page.getByRole('dialog', { name: 'Bring in a file' })
  await expect(dialog.getByRole('button', { name: 'Plans' })).toBeVisible()
  return dialog
}

for (const width of [1440, 390]) {
  test(`a file comes in from a connected store and a copy goes back at ${width}`, async ({ page }) => {
    test.setTimeout(240_000)
    await page.setViewportSize({ width, height: width === 390 ? 844 : 900 })
    await page.goto('/')
    const { op, projectId } = await freshSpace(page, 'Offsite')

    // The store is connected once for the workspace, as an admin would.
    const before = await op('file_store_list', {})
    if (before.sources.length === 0) await op('connected_module_install', { url: `${connectorOrigin}/manifest.json` })
    await expect.poll(async () => (await op('file_store_list', {})).sources.filter((source) => !source.problem && source.takesFiles).length).toBe(1)

    // Browsing: folders first, what each file becomes, and what can't come in.
    const browse = await bringIn(page, projectId)
    await expect(browse.getByText('Becomes a page').first()).toBeVisible()
    await expect(browse.getByText('Becomes a sheet').first()).toBeVisible()
    await expect(browse.getByText('Not a document or a spreadsheet').first()).toBeVisible()
    await look(page, 'file-source-browse')

    await browse.getByRole('button', { name: 'Plans' }).click()
    await expect(browse.getByText('Q3 review.md')).toBeVisible()
    await browse.getByRole('navigation', { name: 'Folder' }).getByRole('button', { name: 'Drive folder' }).click()

    // A Markdown file becomes a page, and opens.
    await browse.getByRole('button', { name: 'Bring in Offsite notes.md' }).click()
    await expect(page.getByText('Ship the field app in March.')).toBeVisible()
    await expect(page).toHaveURL(/\/pages\//)
    await look(page, 'file-source-page')

    // A copy of the page goes back as a Word file, into a folder.
    await page.getByRole('button', { name: 'More page actions' }).click()
    await page.getByRole('menuitem', { name: 'Send a copy to a file source' }).click()
    const send = page.getByRole('dialog', { name: 'Send a copy to a file source' })
    await expect(send.getByRole('radio', { name: 'Word' })).toHaveAttribute('aria-checked', 'true')
    await send.getByRole('button', { name: 'Plans' }).click()
    await expect(send.getByText('No folders in here.')).toBeVisible()
    await look(page, 'file-source-send')
    await send.getByRole('button', { name: 'Send a copy' }).click()
    await expect(page.getByText('A copy is in Drive folder')).toBeVisible()
    await expect(send).toBeHidden()

    // The Word file the store now holds comes in again and reads the same.
    const again = await bringIn(page, projectId)
    await again.getByRole('button', { name: 'Plans' }).click()
    await again.getByRole('button', { name: 'Bring in Offsite notes.docx' }).first().click()
    await expect(page.getByText('One on-call rota for both teams.')).toBeVisible()
    await expect(page.getByText('Who owns the supplier list?')).toBeVisible()

    // A CSV file becomes a sheet, and its values go back out as CSV.
    const third = await bringIn(page, projectId)
    await third.getByRole('button', { name: 'Bring in Offsite budget.csv' }).click()
    await expect(page).toHaveURL(/\/sheets\//)
    await expect(page.getByText('Venue').first()).toBeVisible()
    await page.getByRole('button', { name: 'Sheet actions' }).click()
    await page.getByRole('menuitem', { name: 'Send a copy to a file source' }).click()
    const out = page.getByRole('dialog', { name: 'Send a copy to a file source' })
    await out.getByRole('radio', { name: 'CSV' }).click()
    await out.getByLabel('File name').fill('Offsite budget final')
    await look(page, 'file-source-sheet-send')
    await out.getByRole('button', { name: 'Send a copy' }).click()
    await expect(page.getByText('A copy is in Drive folder')).toBeVisible()

    const last = await bringIn(page, projectId)
    await expect(last.getByText('Offsite budget final.csv').first()).toBeVisible()
  })
}
