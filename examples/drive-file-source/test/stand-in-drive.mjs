// A stand-in for the parts of the Google Drive API the connector uses, for
// tests: files in memory, the same addresses, queries and answers. It is
// not Drive: what it proves is that the connector asks for the right
// things and answers the contract, not that Google agrees.

import { createServer } from 'node:http'

export const FOLDER = 'application/vnd.google-apps.folder'
export const DOCUMENT = 'application/vnd.google-apps.document'
export const SPREADSHEET = 'application/vnd.google-apps.spreadsheet'
export const SLIDES = 'application/vnd.google-apps.presentation'
export const DOCX = 'application/vnd.openxmlformats-officedocument.wordprocessingml.document'
export const XLSX = 'application/vnd.openxmlformats-officedocument.spreadsheetml.sheet'

export const GRANT = { clientId: 'client-1', clientSecret: 'client-secret-1', refreshToken: 'refresh-token-1' }

/** A small Drive: one served folder with a subfolder, and a folder outside it. */
export function sampleFiles() {
  const at = '2026-12-01T08:00:00.000Z'
  return [
    { id: 'served', name: 'Workspace files', mimeType: FOLDER, parents: ['my-drive'], modifiedTime: at },
    { id: 'plans', name: 'Plans', mimeType: FOLDER, parents: ['served'], modifiedTime: at },
    { id: 'doc1', name: 'Roadmap', mimeType: DOCUMENT, parents: ['plans'], modifiedTime: at, exports: { [DOCX]: Buffer.from('docx bytes of the roadmap') } },
    { id: 'md1', name: 'notes.md', mimeType: 'text/markdown', parents: ['served'], modifiedTime: at, content: Buffer.from('# Notes\n\nBring the cake.\n') },
    { id: 'csv1', name: 'budget.csv', mimeType: 'text/csv', parents: ['served'], modifiedTime: at, content: Buffer.from('Item,Cost\nRent,1200\nFood,300\n') },
    { id: 'sheet1', name: 'Budget 2027', mimeType: SPREADSHEET, parents: ['served'], modifiedTime: at, exports: { [XLSX]: Buffer.from('xlsx bytes of the budget') } },
    { id: 'slides1', name: 'Kickoff deck', mimeType: SLIDES, parents: ['served'], modifiedTime: at },
    { id: 'binned', name: 'old.md', mimeType: 'text/markdown', parents: ['served'], modifiedTime: at, trashed: true, content: Buffer.from('gone') },
    { id: 'elsewhere', name: 'Payroll', mimeType: FOLDER, parents: ['my-drive'], modifiedTime: at },
    { id: 'secret1', name: 'payroll.csv', mimeType: 'text/csv', parents: ['elsewhere'], modifiedTime: at, content: Buffer.from('Name,Pay\n') },
  ]
}

function meta(file) {
  const { content, exports, ...rest } = file
  return {
    ...rest,
    trashed: Boolean(file.trashed),
    webViewLink: `https://drive.example.com/open/${file.id}`,
    ...(content ? { size: String(content.length) } : {}),
  }
}

/** Starts the stand-in on a free port (or `port`). */
export async function startStandInDrive({ files = sampleFiles(), port = 0, pageSize = 200 } = {}) {
  const drive = {
    files,
    /** Every request, as `METHOD path?query`. */
    requests: [],
    tokens: 0,
    token: null,
    changes: [],
    /** The next API call is refused as an expired token would be. */
    expire() {
      drive.token = 'expired'
    },
  }
  const json = (response, status, body) => {
    const bytes = Buffer.from(JSON.stringify(body))
    response.writeHead(status, { 'content-type': 'application/json', 'content-length': bytes.length })
    response.end(bytes)
  }
  const read = async (request) => {
    const chunks = []
    for await (const chunk of request) chunks.push(chunk)
    return Buffer.concat(chunks)
  }
  const server = createServer(async (request, response) => {
    const url = new URL(request.url, 'http://drive.invalid')
    drive.requests.push(`${request.method} ${url.pathname}${url.search}`)
    if (request.method === 'POST' && url.pathname === '/token') {
      const form = new URLSearchParams((await read(request)).toString())
      if (form.get('grant_type') !== 'refresh_token' || form.get('refresh_token') !== GRANT.refreshToken || form.get('client_id') !== GRANT.clientId || form.get('client_secret') !== GRANT.clientSecret) {
        return json(response, 400, { error: 'invalid_grant' })
      }
      drive.tokens += 1
      drive.token = `access-token-${drive.tokens}`
      return json(response, 200, { access_token: drive.token, expires_in: 3600, token_type: 'Bearer' })
    }
    if (request.headers.authorization !== `Bearer ${drive.token}`) return json(response, 401, { error: { code: 401 } })
    const find = (id) => drive.files.find((file) => file.id === id)
    if (request.method === 'GET' && url.pathname === '/drive/v3/files') {
      const parent = /^'([^']+)' in parents and trashed = false$/.exec(url.searchParams.get('q') ?? '')?.[1]
      if (!parent) return json(response, 400, { error: { code: 400 } })
      const all = drive.files.filter((file) => file.parents?.includes(parent) && !file.trashed)
      const start = Number(url.searchParams.get('pageToken') ?? 0)
      const page = all.slice(start, start + pageSize)
      return json(response, 200, { files: page.map(meta), ...(start + pageSize < all.length ? { nextPageToken: String(start + pageSize) } : {}) })
    }
    if (request.method === 'GET' && url.pathname === '/drive/v3/changes/startPageToken') return json(response, 200, { startPageToken: '100' })
    if (request.method === 'GET' && url.pathname === '/drive/v3/changes') {
      return json(response, 200, {
        changes: drive.changes.map((change) => ({ fileId: change.fileId, removed: Boolean(change.removed), ...(find(change.fileId) && !change.removed ? { file: meta(find(change.fileId)) } : {}) })),
        newStartPageToken: '101',
      })
    }
    const one = /^\/drive\/v3\/files\/([^/]+)(\/export)?$/.exec(url.pathname)
    if (request.method === 'GET' && one) {
      const file = find(decodeURIComponent(one[1]))
      if (!file) return json(response, 404, { error: { code: 404 } })
      let bytes
      let type
      if (one[2]) {
        type = url.searchParams.get('mimeType')
        bytes = file.exports?.[type]
        if (!bytes) return json(response, 400, { error: { code: 400 } })
      } else if (url.searchParams.get('alt') === 'media') {
        if (!file.content) return json(response, 403, { error: { code: 403 } })
        bytes = file.content
        type = file.mimeType
      } else {
        return json(response, 200, meta(file))
      }
      const range = /^bytes=(\d+)-(\d+)$/.exec(request.headers.range ?? '')
      // Like Drive, a converted document comes whole whatever range is asked.
      if (range && !one[2]) {
        const part = bytes.subarray(Number(range[1]), Number(range[2]) + 1)
        response.writeHead(206, { 'content-type': type, 'content-length': part.length })
        return response.end(part)
      }
      response.writeHead(200, { 'content-type': type, 'content-length': bytes.length })
      return response.end(bytes)
    }
    if (request.method === 'POST' && url.pathname === '/upload/drive/v3/files' && url.searchParams.get('uploadType') === 'multipart') {
      const boundary = /boundary=(.+)$/.exec(request.headers['content-type'] ?? '')?.[1]
      const body = await read(request)
      const parts = []
      let at = 0
      const mark = Buffer.from(`--${boundary}`)
      while (boundary) {
        const start = body.indexOf(mark, at)
        if (start < 0) break
        const next = body.indexOf(mark, start + mark.length)
        if (next < 0) break
        const part = body.subarray(start + mark.length + 2, next - 2)
        const split = part.indexOf('\r\n\r\n')
        parts.push({ headers: part.subarray(0, split).toString(), body: part.subarray(split + 4) })
        at = next
      }
      if (parts.length !== 2) return json(response, 400, { error: { code: 400 } })
      const given = JSON.parse(parts[0].body.toString())
      const file = {
        id: `new${drive.files.length}`,
        name: given.name,
        mimeType: /content-type: (.+)/i.exec(parts[1].headers)?.[1] ?? 'application/octet-stream',
        parents: given.parents,
        modifiedTime: '2026-12-20T09:00:00.000Z',
        content: Buffer.from(parts[1].body),
      }
      drive.files.push(file)
      return json(response, 200, meta(file))
    }
    return json(response, 404, { error: { code: 404 } })
  })
  await new Promise((resolve) => server.listen(port, '127.0.0.1', resolve))
  drive.origin = `http://127.0.0.1:${server.address().port}`
  drive.close = () => new Promise((resolve) => server.close(resolve))
  return drive
}
