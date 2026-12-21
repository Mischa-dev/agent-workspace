#!/usr/bin/env node
// Starts the connector. Everything it needs comes from the environment;
// README.md says what each setting is.

import { createServer } from 'node:http'

import { Installs, createApp } from './app.mjs'
import { Drive } from './drive.mjs'

function need(name) {
  const value = process.env[name]
  if (!value) {
    console.error(`Set ${name}. README.md lists the settings.`)
    process.exit(2)
  }
  return value
}

const drive = new Drive({
  clientId: need('DRIVE_CLIENT_ID'),
  clientSecret: need('DRIVE_CLIENT_SECRET'),
  refreshToken: need('DRIVE_REFRESH_TOKEN'),
  rootFolder: need('DRIVE_FOLDER_ID'),
  apiBase: process.env.DRIVE_API_BASE,
  tokenUrl: process.env.DRIVE_TOKEN_URL,
})
const app = createApp({
  workspaceUrl: need('WORKSPACE_URL'),
  publicUrl: need('PUBLIC_URL'),
  drive,
  installs: new Installs(process.env.STATE_FILE ?? 'drive-file-source.state.json'),
  moduleId: process.env.MODULE_ID,
  name: process.env.MODULE_NAME,
})
const port = Number(process.env.PORT ?? 8787)
const host = process.env.HOST ?? '127.0.0.1'
createServer((request, response) => void app(request, response)).listen(port, host, () => {
  console.log(`Drive file source listening on ${host}:${port}`)
})
