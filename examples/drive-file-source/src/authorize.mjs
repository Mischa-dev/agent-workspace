#!/usr/bin/env node
// Gets the refresh token the connector runs with, once, on the machine of
// whoever owns the Drive folder: opens Google's consent page for the
// scopes the connector uses, and prints the token Google gives back.
//
//   DRIVE_CLIENT_ID=… DRIVE_CLIENT_SECRET=… node src/authorize.mjs
//
// The OAuth client is a "Desktop app" client, which may redirect to this
// machine's loopback address.

import { createServer } from 'node:http'
import { randomBytes } from 'node:crypto'

const clientId = process.env.DRIVE_CLIENT_ID
const clientSecret = process.env.DRIVE_CLIENT_SECRET
if (!clientId || !clientSecret) {
  console.error('Set DRIVE_CLIENT_ID and DRIVE_CLIENT_SECRET.')
  process.exit(2)
}
// Reading the folder's files, and writing the files the connector makes.
// DRIVE_SCOPES (space-separated) asks for others instead: README.md says
// when the one broad scope is needed.
const SCOPES = process.env.DRIVE_SCOPES?.split(/\s+/).filter(Boolean) ?? [
  'https://www.googleapis.com/auth/drive.readonly',
  'https://www.googleapis.com/auth/drive.file',
]
const state = randomBytes(16).toString('hex')

const server = createServer(async (request, response) => {
  const url = new URL(request.url, 'http://127.0.0.1')
  if (url.pathname !== '/callback') {
    response.writeHead(404).end()
    return
  }
  const done = (text) => response.writeHead(200, { 'content-type': 'text/plain; charset=utf-8' }).end(text)
  if (url.searchParams.get('state') !== state || !url.searchParams.get('code')) {
    done('That isn’t the answer this was waiting for. Start again.')
    return
  }
  const answer = await fetch('https://oauth2.googleapis.com/token', {
    method: 'POST',
    headers: { 'content-type': 'application/x-www-form-urlencoded' },
    body: new URLSearchParams({
      grant_type: 'authorization_code',
      code: url.searchParams.get('code'),
      client_id: clientId,
      client_secret: clientSecret,
      redirect_uri: `http://127.0.0.1:${server.address().port}/callback`,
    }),
  })
  const tokens = await answer.json()
  if (!answer.ok || !tokens.refresh_token) {
    done('Google gave no refresh token. Remove the app’s access in your Google account and start again.')
    console.error('No refresh token came back.')
  } else {
    done('Done. The token is in the terminal; this tab can be closed.')
    console.log(`\nDRIVE_REFRESH_TOKEN=${tokens.refresh_token}\n\nKeep it where the connector’s other secrets are kept. It reads the Drive of whoever just signed in.`)
  }
  server.close()
})

server.listen(0, '127.0.0.1', () => {
  const query = new URLSearchParams({
    client_id: clientId,
    redirect_uri: `http://127.0.0.1:${server.address().port}/callback`,
    response_type: 'code',
    scope: SCOPES.join(' '),
    access_type: 'offline',
    prompt: 'consent',
    state,
  })
  console.log(`Open this address, sign in as the folder’s owner, and allow it:\n\nhttps://accounts.google.com/o/oauth2/v2/auth?${query}\n`)
})
