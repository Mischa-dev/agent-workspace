// The connector against a stand-in for the Drive API: every call of the
// file source contract, signed as Agent Workspace signs it, and the ways a
// connector must not be fooled.

import assert from 'node:assert/strict'
import { randomBytes } from 'node:crypto'
import { createServer } from 'node:http'
import { after, before, test } from 'node:test'

import { Installs, createApp, manifest } from '../src/app.mjs'
import { Drive } from '../src/drive.mjs'
import { sign } from '../src/signing.mjs'
import { DOCX, GRANT, XLSX, startStandInDrive } from './stand-in-drive.mjs'

const WORKSPACE = 'https://workspace.example.com'
const MODULE = '0193a1c2-0000-7000-8000-000000000001'
const SECRET = `whsec_${randomBytes(32).toString('base64')}`

let standIn
let origin
let server
let installs
/** What the stand-in workspace's token address was asked. */
const exchanged = []

before(async () => {
  standIn = await startStandInDrive()
  const drive = new Drive({ ...GRANT, rootFolder: 'served', apiBase: standIn.origin, tokenUrl: `${standIn.origin}/token` })
  installs = new Installs(null)
  const app = createApp({
    workspaceUrl: WORKSPACE,
    publicUrl: 'https://files.example.com',
    drive,
    installs,
    // The workspace's side of the install: one code, one answer.
    fetch: async (url, init) => {
      exchanged.push({ url: String(url), body: JSON.parse(init.body) })
      const good = JSON.parse(init.body).code === 'code-1'
      return new Response(JSON.stringify(good ? { clientSecret: 'workspace-credential-1', outboundSigningSecret: SECRET, inboundSigningSecret: 'whsec_aW5ib3VuZA==' } : { error: 'invalid_grant' }), {
        status: good ? 200 : 400,
      })
    },
  })
  server = createServer((request, response) => void app(request, response))
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve))
  origin = `http://127.0.0.1:${server.address().port}`
})

after(async () => {
  await new Promise((resolve) => server.close(resolve))
  await standIn.close()
})

let sent = 0
/** A post as Agent Workspace signs it. */
async function post(path, body, { secret = SECRET, at = Date.now(), id } = {}) {
  const raw = JSON.stringify(body)
  const messageId = id ?? `msg_${(sent += 1)}`
  const timestamp = Math.floor(at / 1000)
  return fetch(`${origin}${path}`, {
    method: 'POST',
    headers: { 'content-type': 'application/json', 'webhook-id': messageId, 'webhook-timestamp': String(timestamp), 'webhook-signature': sign(secret, messageId, timestamp, raw) },
    body: raw,
  })
}

const call = (name, input, options) =>
  post(
    `/workspace/files/${name}`,
    { format: 'agent-workspace-files/1', call: name, input, caller: { account: 'account-1', requestedBy: null }, workspace: { id: 'workspace-1' }, module: { id: MODULE, key: 'example.drive_folder' }, requestId: `request-${sent}` },
    options,
  )

const installCall = (code, extra = {}, options) =>
  post('/workspace/install', { format: 'agent-workspace-install/1', code, expiresAt: '2026-12-20T10:00:00Z', module: { id: MODULE, key: 'example.drive_folder' }, workspace: { id: 'workspace-1' }, exchange: `${WORKSPACE}/api/v1/connected-modules/token`, ...extra }, options)

/** The contract's item, as the server reads it. */
function assertItem(item) {
  assert.equal(typeof item.ref, 'string')
  assert.ok(item.ref.length >= 1 && item.ref.length <= 500)
  assert.ok(item.name.length >= 1 && item.name.length <= 255)
  assert.ok(item.kind === 'file' || item.kind === 'folder')
  assert.ok(!Number.isNaN(Date.parse(item.modifiedAt)))
  if (item.webUrl != null) assert.ok(item.webUrl.startsWith('https://'))
  if (item.size != null) assert.ok(Number.isInteger(item.size) && item.size >= 0)
  for (const key of Object.keys(item)) assert.ok(['ref', 'name', 'kind', 'size', 'mime', 'modifiedAt', 'webUrl'].includes(key), `an item holds only the contract’s fields, not ${key}`)
}

test('the manifest declares a file source with every call under its base address', () => {
  const made = manifest({ publicUrl: 'https://files.example.com/' })
  assert.equal(made.format, 'agent-workspace-module/1')
  assert.equal(made.baseUrl, 'https://files.example.com/workspace/')
  assert.match(made.id, /^[a-z0-9_]+\.[a-z0-9_]+$/)
  assert.equal(made.fileSource.put, true)
  for (const name of ['list', 'get', 'content', 'thumbnail', 'changes', 'put']) assert.equal(made.fileSource.calls[name], `files/${name}`)
  assert.deepEqual(made.scopes, [], 'it asks for nothing in the workspace')
})

test('before it is installed, no call is answered', async () => {
  const response = await call('list', { folder: null, cursor: null })
  assert.equal(response.status, 401)
})

test('an install is taken only from its own workspace, with a code that works and a signature that matches', async () => {
  const elsewhere = await installCall('code-1', { exchange: 'https://attacker.example.com/api/v1/connected-modules/token' })
  assert.equal(elsewhere.status, 403)
  assert.equal(exchanged.length, 0, 'the code is never sent anywhere else')

  const spent = await installCall('code-0')
  assert.equal(spent.status, 403)
  assert.equal(installs.secret(MODULE), null)

  const forged = await installCall('code-1', {}, { secret: `whsec_${randomBytes(32).toString('base64')}` })
  assert.equal(forged.status, 401)
  assert.equal(installs.secret(MODULE), null)

  const installed = await installCall('code-1')
  assert.equal(installed.status, 200)
  assert.equal(exchanged.at(-1).url, `${WORKSPACE}/api/v1/connected-modules/token`)
  assert.equal(installs.secret(MODULE), SECRET)
  assert.ok(!JSON.stringify(installs.installs).includes('workspace-credential-1'), 'the workspace credential it has no use for isn’t kept')
})

test('a call that is unsigned, signed by someone else, stale or replayed is refused', async () => {
  const unsigned = await fetch(`${origin}/workspace/files/list`, { method: 'POST', body: JSON.stringify({ module: { id: MODULE } }) })
  assert.equal(unsigned.status, 401)
  const other = await call('list', { folder: null }, { secret: `whsec_${randomBytes(32).toString('base64')}` })
  assert.equal(other.status, 401)
  const stale = await call('list', { folder: null }, { at: Date.now() - 6 * 60_000 })
  assert.equal(stale.status, 401)
  const first = await call('list', { folder: null }, { id: 'msg_once' })
  assert.equal(first.status, 200)
  const again = await call('list', { folder: null }, { id: 'msg_once' })
  assert.equal(again.status, 409)
})

test('list answers the served folder a page at a time, as the contract’s items', async () => {
  const response = await call('list', { folder: null, cursor: null })
  assert.equal(response.status, 200)
  const text = await response.text()
  for (const secret of [GRANT.refreshToken, GRANT.clientSecret, 'access-token-']) assert.ok(!text.includes(secret), 'nothing of the grant is in an answer')
  const list = JSON.parse(text)
  assert.equal(list.nextCursor, null)
  list.items.forEach(assertItem)
  const byName = Object.fromEntries(list.items.map((item) => [item.name, item]))
  assert.deepEqual(Object.keys(byName).sort(), ['Budget 2027', 'Kickoff deck', 'Plans', 'budget.csv', 'notes.md'])
  assert.equal(byName.Plans.kind, 'folder')
  assert.equal(byName['budget.csv'].size, 29)
  assert.equal(byName['budget.csv'].webUrl, 'https://drive.example.com/open/csv1')
  // A Drive document is described as the file its content call answers.
  assert.equal(byName['Budget 2027'].mime, XLSX)
  assert.equal(byName['Budget 2027'].size, undefined)
  assert.ok(!('old.md' in byName), 'what is in the bin isn’t listed')

  const inside = await (await call('list', { folder: 'plans', cursor: null })).json()
  assert.deepEqual(
    inside.items.map((item) => [item.name, item.mime]),
    [['Roadmap', DOCX]],
  )
})

test('a long folder is paged with the cursor', async () => {
  const small = await startStandInDrive({ pageSize: 2 })
  try {
    const drive = new Drive({ ...GRANT, rootFolder: 'served', apiBase: small.origin, tokenUrl: `${small.origin}/token` })
    const first = await drive.list({ folder: null, cursor: null })
    assert.equal(first.items.length, 2)
    assert.equal(first.nextCursor, '2')
    const names = [...first.items]
    let cursor = first.nextCursor
    while (cursor) {
      const next = await drive.list({ folder: null, cursor })
      names.push(...next.items)
      cursor = next.nextCursor
    }
    assert.equal(names.length, 5)
  } finally {
    await small.close()
  }
})

test('a ref outside the served folder isn’t found, whatever the grant can read', async () => {
  for (const ref of ['secret1', 'elsewhere', 'served', 'my-drive', 'no-such-file', '../served', 'binned']) {
    for (const name of ['get', 'content', 'thumbnail']) {
      const response = await call(name, { ref, size: 128 })
      assert.equal(response.status, 404, `${name} ${ref}`)
    }
  }
  const listed = await call('list', { folder: 'elsewhere', cursor: null })
  assert.equal(listed.status, 404)
  const written = await call('put', { folder: 'elsewhere', name: 'leak.md', contentBase64: Buffer.from('x').toString('base64') })
  assert.equal(written.status, 404)
  assert.ok(!standIn.files.some((file) => file.name === 'leak.md'))
})

test('a folder moved out of the served folder stops being served, and one moved in starts', async () => {
  const plans = standIn.files.find((file) => file.id === 'plans')
  const payroll = standIn.files.find((file) => file.id === 'elsewhere')
  // Both were asked about before the move: what was learned then decides nothing now.
  assert.equal((await call('get', { ref: 'doc1' })).status, 200)
  assert.equal((await call('get', { ref: 'secret1' })).status, 404)
  try {
    plans.parents = ['my-drive']
    payroll.parents = ['served']
    for (const name of ['get', 'content']) assert.equal((await call(name, { ref: 'doc1' })).status, 404, `${name} doc1`)
    assert.equal((await call('list', { folder: 'plans', cursor: null })).status, 404)
    assert.equal((await call('get', { ref: 'secret1' })).status, 200)
  } finally {
    plans.parents = ['served']
    payroll.parents = ['my-drive']
  }
  assert.equal((await call('get', { ref: 'doc1' })).status, 200)
  assert.equal((await call('get', { ref: 'secret1' })).status, 404)
})

test('get answers the item asked for', async () => {
  const item = await (await call('get', { ref: 'doc1' })).json()
  assertItem(item)
  assert.deepEqual([item.ref, item.name, item.kind, item.mime], ['doc1', 'Roadmap', 'file', DOCX])
})

test('content answers a file’s bytes, a Drive document converted, and a range of them', async () => {
  const csv = await call('content', { ref: 'csv1' })
  assert.equal(csv.status, 200)
  assert.equal(await csv.text(), 'Item,Cost\nRent,1200\nFood,300\n')

  const part = await call('content', { ref: 'md1', range: { start: 0, end: 6 } })
  assert.equal(await part.text(), '# Notes')

  const before = standIn.requests.length
  const document = await call('content', { ref: 'doc1' })
  assert.equal(await document.text(), 'docx bytes of the roadmap')
  assert.equal(document.headers.get('content-type'), DOCX)
  assert.ok(
    standIn.requests.slice(before).some((request) => request.startsWith('GET /drive/v3/files/doc1/export?') && request.includes(encodeURIComponent(DOCX))),
    'a document is asked of Drive as a Word file',
  )
  const ranged = await call('content', { ref: 'sheet1', range: { start: 0, end: 3 } })
  assert.equal(await ranged.text(), 'xlsx', 'a converted document is cut to the range here')

  const slides = await call('content', { ref: 'slides1' })
  assert.equal(slides.status, 422)
  const folder = await call('content', { ref: 'plans' })
  assert.equal(folder.status, 422)
})

test('thumbnail answers none, and never an address that needs the grant', async () => {
  const response = await call('thumbnail', { ref: 'md1', size: 128 })
  assert.deepEqual(await response.json(), { url: null })
})

test('changes starts from now, then tells what changed inside the served folder', async () => {
  const start = await (await call('changes', { cursor: null })).json()
  assert.deepEqual(start, { changes: [], cursor: '100' })
  standIn.changes = [{ fileId: 'md1' }, { fileId: 'secret1' }, { fileId: 'gone-for-good', removed: true }]
  const next = await (await call('changes', { cursor: '100' })).json()
  assert.deepEqual(next, { changes: [{ ref: 'md1', change: 'updated' }, { ref: 'gone-for-good', change: 'removed' }], cursor: '101' })
})

test('put makes a new file in the folder asked for, and replaces nothing', async () => {
  const bytes = Buffer.from('# Plan\n\nShip it.\n')
  const response = await call('put', { folder: 'plans', name: 'Plan.md', contentBase64: bytes.toString('base64') })
  assert.equal(response.status, 200)
  const item = await response.json()
  assertItem(item)
  assert.equal(item.name, 'Plan.md')
  const stored = standIn.files.find((file) => file.id === item.ref)
  assert.deepEqual(stored.parents, ['plans'])
  assert.equal(stored.mimeType, 'text/markdown')
  assert.deepEqual(stored.content, bytes)

  // The same name again is a second file: Drive keeps both.
  const second = await (await call('put', { folder: null, name: 'Plan.md', contentBase64: bytes.toString('base64') })).json()
  assert.notEqual(second.ref, item.ref)
  assert.deepEqual(standIn.files.find((file) => file.id === second.ref).parents, ['served'])
  // What was put can be read back through the contract.
  const back = await call('content', { ref: item.ref })
  assert.equal(await back.text(), bytes.toString())

  const unnamed = await call('put', { folder: null, name: ' ', contentBase64: '' })
  assert.equal(unnamed.status, 422)
})

test('an expired access token is renewed once and the call answered', async () => {
  const tokens = standIn.tokens
  standIn.expire()
  const response = await call('get', { ref: 'md1' })
  assert.equal(response.status, 200)
  assert.equal(standIn.tokens, tokens + 1)
})

test('the suite Agent Workspace runs after an install passes', async () => {
  // What `conformance` in the server does, in its order.
  const list = await (await call('list', { folder: null, cursor: null })).json()
  list.items.forEach(assertItem)
  const first = list.items[0]
  const got = await (await call('get', { ref: first.ref })).json()
  assert.equal(got.ref, first.ref)
  const file = list.items.find((item) => item.kind === 'file')
  const content = await call('content', { ref: file.ref, range: { start: 0, end: 1023 } })
  assert.equal(content.status, 200)
  const thumbnail = await (await call('thumbnail', { ref: file.ref, size: 128 })).json()
  assert.ok(thumbnail.url === null || thumbnail.url.startsWith('https://'))
  const changes = await (await call('changes', { cursor: null })).json()
  assert.ok(Array.isArray(changes.changes) && typeof changes.cursor === 'string' && changes.cursor.length > 0)
})

test('a grant Drive refuses says so without saying more', async () => {
  const drive = new Drive({ ...GRANT, refreshToken: 'revoked', rootFolder: 'served', apiBase: standIn.origin, tokenUrl: `${standIn.origin}/token` })
  await assert.rejects(drive.list({ folder: null, cursor: null }), (error) => error.status === 503 && !error.message.includes('revoked'))
})
