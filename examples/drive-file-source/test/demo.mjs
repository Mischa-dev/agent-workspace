#!/usr/bin/env node
// Runs the connector against the stand-in Drive, so the whole path can be
// tried with no Google account: installing it in a workspace, browsing,
// bringing a file in and sending a copy out. Nothing here reaches Google,
// and what is sent out lives in memory until this stops.
//
//   WORKSPACE_URL=http://127.0.0.1:5173 PORT=8787 node test/demo.mjs
//
// The workspace must trust the connector's plain-http origin
// (AGENT_WORKSPACE_WEBHOOK_TRUSTED_ORIGINS=http://127.0.0.1:8787); then
// install http://127.0.0.1:8787/manifest.json as a connected module.

import { mkdtempSync } from 'node:fs'
import { createServer } from 'node:http'
import { tmpdir } from 'node:os'
import path from 'node:path'

import { Installs, createApp } from '../src/app.mjs'
import { Drive } from '../src/drive.mjs'
import { FOLDER, GRANT, SLIDES, startStandInDrive } from './stand-in-drive.mjs'

const workspaceUrl = process.env.WORKSPACE_URL
if (!workspaceUrl) {
  console.error('Set WORKSPACE_URL to the address people open the workspace at.')
  process.exit(2)
}
const port = Number(process.env.PORT ?? 8787)
const publicUrl = process.env.PUBLIC_URL ?? `http://127.0.0.1:${port}`

const at = '2026-12-01T08:00:00.000Z'
const store = await startStandInDrive({
  files: [
    { id: 'served', name: 'Team files', mimeType: FOLDER, parents: ['my-drive'], modifiedTime: at },
    { id: 'plans', name: 'Plans', mimeType: FOLDER, parents: ['served'], modifiedTime: at },
    {
      id: 'notes',
      name: 'Offsite notes.md',
      mimeType: 'text/markdown',
      parents: ['served'],
      modifiedTime: '2026-12-14T10:30:00.000Z',
      content: Buffer.from(
        '# Offsite notes\n\nWhat we agreed on the second day.\n\n## Decisions\n\n- Ship the field app in March.\n- One on-call rota for both teams.\n\n## Open questions\n\n1. Who owns the supplier list?\n2. Do we keep the Friday review?\n',
      ),
    },
    {
      id: 'budget',
      name: 'Offsite budget.csv',
      mimeType: 'text/csv',
      parents: ['served'],
      modifiedTime: '2026-12-15T16:05:00.000Z',
      content: Buffer.from('Item,Cost\nVenue,1200\nFood,640\nTravel,980\nPrinting,75\n'),
    },
    { id: 'deck', name: 'Kickoff deck', mimeType: SLIDES, parents: ['served'], modifiedTime: at },
    { id: 'photo', name: 'Whiteboard photo.png', mimeType: 'image/png', parents: ['served'], modifiedTime: at, content: Buffer.from([137, 80, 78, 71]) },
    { id: 'q3', name: 'Q3 review.md', mimeType: 'text/markdown', parents: ['plans'], modifiedTime: at, content: Buffer.from('# Q3 review\n\nOn track.\n') },
  ],
})

const drive = new Drive({ ...GRANT, rootFolder: 'served', apiBase: store.origin, tokenUrl: `${store.origin}/token` })
const app = createApp({
  workspaceUrl,
  publicUrl,
  drive,
  installs: new Installs(process.env.STATE_FILE ?? path.join(mkdtempSync(path.join(tmpdir(), 'drive-file-source-demo-')), 'state.json')),
  moduleId: process.env.MODULE_ID,
  name: process.env.MODULE_NAME,
})
const server = createServer((request, response) => void app(request, response))
server.listen(port, '127.0.0.1', () => {
  console.log(`ready: install ${publicUrl}/manifest.json in ${workspaceUrl}`)
})

for (const signal of ['SIGINT', 'SIGTERM']) {
  process.on(signal, () => {
    server.close()
    void store.close().then(() => process.exit(0))
  })
}
