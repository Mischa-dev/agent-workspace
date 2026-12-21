// The connector as Agent Workspace sees it: a manifest to install from, an
// install address that takes the one-time code, and the file source
// contract's calls, each a signed post.

import { readFileSync, writeFileSync } from 'node:fs'

import { DriveError } from './drive.mjs'
import { verify } from './signing.mjs'

export const CALLS = ['list', 'get', 'content', 'thumbnail', 'changes', 'put']
/** A call's body: a new file comes base64-encoded, 10 MB at most. */
const MAX_BODY_BYTES = 15 * 1024 * 1024
/** How long a call's id is remembered, so a replayed post is refused. */
const REPLAY_WINDOW_MS = 10 * 60_000

/** The module manifest a workspace admin installs from. */
export function manifest({ publicUrl, moduleId = 'example.drive_folder', name = 'Drive folder' }) {
  const base = publicUrl.replace(/\/$/, '')
  return {
    format: 'agent-workspace-module/1',
    id: moduleId,
    name,
    version: '0.1.0',
    description: 'One folder of a Google Drive as a file source: browse it, bring a document in as a page or a sheet, and send a copy of a page or sheet back as a new file.',
    publisher: { name: 'Example' },
    baseUrl: `${base}/workspace/`,
    install: 'install',
    account: { name },
    scopes: [],
    fileSource: {
      put: true,
      calls: Object.fromEntries(CALLS.map((call) => [call, `files/${call}`])),
    },
  }
}

/**
 * The signing secrets of the workspaces this connector is installed in,
 * kept in one file only its own user can read. Nothing else is kept: the
 * connector never uses the Workspace credential an install also offers.
 */
export class Installs {
  constructor(path) {
    this.path = path
    this.installs = {}
    if (path) {
      try {
        this.installs = JSON.parse(readFileSync(path, 'utf8'))
      } catch {
        this.installs = {}
      }
    }
  }

  secret(moduleId) {
    return this.installs[moduleId]?.signingSecret ?? null
  }

  keep(moduleId, workspaceId, signingSecret) {
    this.installs[moduleId] = { workspaceId, signingSecret }
    if (this.path) writeFileSync(this.path, JSON.stringify(this.installs), { mode: 0o600 })
  }
}

async function bodyOf(request) {
  const chunks = []
  let size = 0
  for await (const chunk of request) {
    size += chunk.length
    if (size > MAX_BODY_BYTES) return null
    chunks.push(chunk)
  }
  return Buffer.concat(chunks).toString('utf8')
}

function send(response, status, body, type = 'application/json') {
  const bytes = Buffer.isBuffer(body) ? body : Buffer.from(typeof body === 'string' ? body : JSON.stringify(body))
  response.writeHead(status, { 'content-type': type, 'content-length': bytes.length, 'cache-control': 'no-store', 'x-content-type-options': 'nosniff' })
  response.end(bytes)
}

const refuse = (response, status, message) => send(response, status, { error: { message } })

/**
 * @param {object} options
 * @param {string} options.workspaceUrl The Agent Workspace server this connector answers.
 * @param {string} options.publicUrl This connector's own address, as the workspace reaches it.
 * @param {import('./drive.mjs').Drive} options.drive
 * @param {Installs} options.installs
 */
export function createApp({ workspaceUrl, publicUrl, drive, installs, moduleId, name, fetch: fetcher = fetch, now = () => Date.now() }) {
  const workspace = new URL(workspaceUrl)
  const seen = new Map()
  const fresh = (id) => {
    const at = now()
    for (const [key, time] of seen) if (at - time > REPLAY_WINDOW_MS) seen.delete(key)
    if (seen.has(id)) return false
    seen.set(id, at)
    return true
  }

  async function install(request, response) {
    const raw = await bodyOf(request)
    let sent
    try {
      sent = JSON.parse(raw ?? '')
    } catch {
      return refuse(response, 400, 'The install call isn’t JSON.')
    }
    const module = sent?.module?.id
    if (sent?.format !== 'agent-workspace-install/1' || typeof sent.code !== 'string' || typeof module !== 'string') {
      return refuse(response, 400, 'That isn’t an install call.')
    }
    // The code is exchanged only with the workspace this connector was set
    // up for, whatever address the call names.
    let exchange
    try {
      exchange = new URL(sent.exchange)
    } catch {
      return refuse(response, 400, 'The install call names no exchange address.')
    }
    if (exchange.origin !== workspace.origin) return refuse(response, 403, 'This connector answers another workspace.')
    const answer = await fetcher(new URL('/api/v1/connected-modules/token', workspace), {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ code: sent.code }),
    })
    if (!answer.ok) return refuse(response, 403, 'The workspace refused the install code.')
    const credentials = await answer.json()
    const secret = credentials.outboundSigningSecret
    // The call was signed with the secret the exchange just gave.
    if (typeof secret !== 'string' || !verify(secret, request.headers, raw, now())) {
      return refuse(response, 401, 'The install call’s signature doesn’t match.')
    }
    installs.keep(module, sent.workspace?.id ?? null, secret)
    return send(response, 200, { installed: true })
  }

  async function files(call, request, response) {
    const raw = await bodyOf(request)
    if (raw == null) return refuse(response, 413, 'That call is too large.')
    let sent
    try {
      sent = JSON.parse(raw)
    } catch {
      return refuse(response, 400, 'The call isn’t JSON.')
    }
    const secret = typeof sent?.module?.id === 'string' ? installs.secret(sent.module.id) : null
    if (!secret || !verify(secret, request.headers, raw, now())) return refuse(response, 401, 'The call’s signature doesn’t match an install.')
    if (!fresh(request.headers['webhook-id'])) return refuse(response, 409, 'That call was already answered.')
    if (sent.format !== 'agent-workspace-files/1' || sent.call !== call) return refuse(response, 400, 'That isn’t a file source call.')
    const input = sent.input ?? {}
    try {
      switch (call) {
        case 'list':
          return send(response, 200, await drive.list(input))
        case 'get':
          return send(response, 200, await drive.get(input))
        case 'content': {
          const { bytes, mime } = await drive.content(input)
          return send(response, 200, bytes, mime)
        }
        case 'thumbnail':
          // Drive's thumbnail addresses need the grant, which stays here.
          await drive.get(input)
          return send(response, 200, { url: null })
        case 'changes':
          return send(response, 200, await drive.changes(input))
        case 'put':
          return send(response, 200, await drive.put(input))
        default:
          return refuse(response, 404, 'No such call.')
      }
    } catch (error) {
      if (error instanceof DriveError) return refuse(response, error.status, error.message)
      console.error(`${call} failed:`, error instanceof Error ? error.message : 'unknown error')
      return refuse(response, 503, 'The connector couldn’t answer.')
    }
  }

  return async function handle(request, response) {
    const { pathname } = new URL(request.url, 'http://connector.invalid')
    try {
      if (request.method === 'GET' && pathname === '/manifest.json') return send(response, 200, manifest({ publicUrl, moduleId, name }))
      if (request.method === 'GET' && pathname === '/healthz') return send(response, 200, { ok: true })
      if (request.method === 'POST' && pathname === '/workspace/install') return await install(request, response)
      const call = request.method === 'POST' && pathname.startsWith('/workspace/files/') ? pathname.slice('/workspace/files/'.length) : null
      if (call && CALLS.includes(call)) return await files(call, request, response)
      return refuse(response, 404, 'Not found.')
    } catch (error) {
      console.error('request failed:', error instanceof Error ? error.message : 'unknown error')
      if (!response.headersSent) refuse(response, 500, 'The connector failed.')
    }
  }
}
