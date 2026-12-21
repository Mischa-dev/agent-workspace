// The Drive side: one folder of a Google Drive, read and written with the
// connector's own grant. Nothing of that grant is ever put in an answer.
//
// What the contract calls a file's `ref` is the Drive file id. Every ref
// is checked to be inside the folder this connector serves before it is
// read or written, so a ref someone types can't reach the rest of the
// Drive the grant covers.

const FOLDER = 'application/vnd.google-apps.folder'
const DOCUMENT = 'application/vnd.google-apps.document'
const SPREADSHEET = 'application/vnd.google-apps.spreadsheet'
const DOCX = 'application/vnd.openxmlformats-officedocument.wordprocessingml.document'
const XLSX = 'application/vnd.openxmlformats-officedocument.spreadsheetml.sheet'
/** A Drive document is answered as the file its `content` call converts it to. */
const EXPORTS = { [DOCUMENT]: DOCX, [SPREADSHEET]: XLSX }
const FIELDS = 'id,name,mimeType,size,modifiedTime,webViewLink,parents,trashed'
/** The most bytes `content` answers, as the contract has it. */
export const MAX_CONTENT_BYTES = 25 * 1024 * 1024
/** How many folders up a file is looked for under the served folder. */
const MAX_DEPTH = 30

const MIME_BY_EXTENSION = {
  docx: DOCX,
  xlsx: XLSX,
  md: 'text/markdown',
  csv: 'text/csv',
  txt: 'text/plain',
  pdf: 'application/pdf',
}

export class DriveError extends Error {
  constructor(status, message) {
    super(message)
    this.status = status
  }
}

/** A Drive file as the contract's item. */
export function itemOf(file) {
  const folder = file.mimeType === FOLDER
  const item = {
    ref: file.id,
    name: file.name,
    kind: folder ? 'folder' : 'file',
    modifiedAt: file.modifiedTime ?? new Date(0).toISOString(),
  }
  if (!folder) {
    item.mime = EXPORTS[file.mimeType] ?? file.mimeType
    // A Drive document has no size of its own.
    if (file.size != null && !EXPORTS[file.mimeType]) item.size = Number(file.size)
  }
  if (typeof file.webViewLink === 'string' && file.webViewLink.startsWith('https://')) item.webUrl = file.webViewLink
  return item
}

export class Drive {
  /**
   * @param {object} options
   * @param {string} options.clientId, options.clientSecret, options.refreshToken The connector's own grant.
   * @param {string} options.rootFolder The Drive folder served (its id).
   * @param {string} [options.apiBase] `https://www.googleapis.com` unless a test stands in for it.
   * @param {string} [options.tokenUrl]
   */
  constructor({ clientId, clientSecret, refreshToken, rootFolder, apiBase = 'https://www.googleapis.com', tokenUrl = 'https://oauth2.googleapis.com/token', fetch: fetcher = fetch }) {
    this.grant = { clientId, clientSecret, refreshToken }
    this.root = rootFolder
    this.apiBase = apiBase.replace(/\/$/, '')
    this.tokenUrl = tokenUrl
    this.fetch = fetcher
    this.token = null
    this.tokenExpires = 0
  }

  async accessToken(fresh = false) {
    if (!fresh && this.token && Date.now() < this.tokenExpires - 60_000) return this.token
    const response = await this.fetch(this.tokenUrl, {
      method: 'POST',
      headers: { 'content-type': 'application/x-www-form-urlencoded' },
      body: new URLSearchParams({
        grant_type: 'refresh_token',
        client_id: this.grant.clientId,
        client_secret: this.grant.clientSecret,
        refresh_token: this.grant.refreshToken,
      }),
    })
    if (!response.ok) throw new DriveError(503, 'The Drive grant was refused. Authorize the connector again.')
    const answer = await response.json()
    this.token = answer.access_token
    this.tokenExpires = Date.now() + Number(answer.expires_in ?? 3600) * 1000
    return this.token
  }

  /** A call to the Drive API, with one retry on an expired token. */
  async call(path, init = {}) {
    for (const fresh of [false, true]) {
      const token = await this.accessToken(fresh)
      const response = await this.fetch(`${this.apiBase}${path}`, { ...init, headers: { ...init.headers, authorization: `Bearer ${token}` } })
      if (response.status === 401 && !fresh) continue
      if (response.status === 404) throw new DriveError(404, 'No such file.')
      if (response.status === 403 || response.status === 401) throw new DriveError(403, 'Drive refused that for this connector’s grant.')
      if (response.status === 429 || response.status >= 500) throw new DriveError(503, 'Drive is busy. Try again.')
      if (!response.ok) throw new DriveError(422, 'Drive refused that request.')
      return response
    }
    throw new DriveError(503, 'Drive is busy. Try again.')
  }

  async file(id) {
    const query = new URLSearchParams({ fields: FIELDS, supportsAllDrives: 'true' })
    const response = await this.call(`/drive/v3/files/${encodeURIComponent(id)}?${query}`)
    return response.json()
  }

  /**
   * Whether a folder is the served one or inside it, walking up its parents
   * as Drive has them now. `seen` holds what one call already asked, and
   * nothing is kept past the call: a folder moved out of the served one
   * stops being served with the next call, and one moved in starts.
   */
  async folderInside(id, seen = new Map(), depth = 0) {
    if (id === this.root) return true
    if (seen.has(id)) return seen.get(id)
    if (depth > MAX_DEPTH) return false
    let inside = false
    try {
      const folder = await this.file(id)
      if (folder.mimeType === FOLDER && !folder.trashed) {
        for (const parent of folder.parents ?? []) {
          if (await this.folderInside(parent, seen, depth + 1)) {
            inside = true
            break
          }
        }
      }
    } catch (error) {
      if (!(error instanceof DriveError) || error.status === 503) throw error
    }
    seen.set(id, inside)
    return inside
  }

  /** The file a ref names, only when it is inside the served folder. */
  async served(ref) {
    if (typeof ref !== 'string' || !/^[A-Za-z0-9_-]{1,200}$/.test(ref)) throw new DriveError(404, 'No such file.')
    if (ref === this.root) throw new DriveError(404, 'No such file.')
    const file = await this.file(ref)
    if (file.trashed) throw new DriveError(404, 'No such file.')
    const seen = new Map()
    for (const parent of file.parents ?? []) {
      if (await this.folderInside(parent, seen)) return file
    }
    throw new DriveError(404, 'No such file.')
  }

  /** The folder a call names: the served one when none is given. */
  async folder(ref) {
    if (ref == null || ref === '') return this.root
    const folder = await this.served(ref)
    if (folder.mimeType !== FOLDER) throw new DriveError(422, 'That is a file, not a folder.')
    return folder.id
  }

  async list({ folder, cursor }) {
    const parent = await this.folder(folder)
    const query = new URLSearchParams({
      q: `'${parent}' in parents and trashed = false`,
      fields: `nextPageToken,files(${FIELDS})`,
      orderBy: 'folder,name_natural',
      pageSize: '200',
      supportsAllDrives: 'true',
      includeItemsFromAllDrives: 'true',
    })
    if (cursor) query.set('pageToken', cursor)
    const answer = await (await this.call(`/drive/v3/files?${query}`)).json()
    return { items: (answer.files ?? []).map(itemOf), nextCursor: answer.nextPageToken ?? null }
  }

  async get({ ref }) {
    return itemOf(await this.served(ref))
  }

  /** A file's bytes: a Drive document converted, anything else as it is. */
  async content({ ref, range }) {
    const file = await this.served(ref)
    if (file.mimeType === FOLDER) throw new DriveError(422, 'That is a folder.')
    const as = EXPORTS[file.mimeType]
    if (!as && file.mimeType.startsWith('application/vnd.google-apps.')) {
      throw new DriveError(422, 'Drive has no file to give for that kind of document.')
    }
    const headers = {}
    if (range && Number.isInteger(range.start) && Number.isInteger(range.end) && range.end >= range.start) {
      headers.range = `bytes=${range.start}-${range.end}`
    }
    const id = encodeURIComponent(file.id)
    const response = as
      ? await this.call(`/drive/v3/files/${id}/export?${new URLSearchParams({ mimeType: as })}`, { headers })
      : await this.call(`/drive/v3/files/${id}?${new URLSearchParams({ alt: 'media', supportsAllDrives: 'true' })}`, { headers })
    const chunks = []
    let size = 0
    for await (const chunk of response.body) {
      size += chunk.length
      if (size > MAX_CONTENT_BYTES) throw new DriveError(422, 'That file is larger than 25 MB.')
      chunks.push(chunk)
    }
    let bytes = Buffer.concat(chunks)
    // A converted document isn't served in ranges: cut what was asked for.
    if (headers.range && response.status !== 206) bytes = bytes.subarray(range.start, range.end + 1)
    return { bytes, mime: as ?? file.mimeType }
  }

  /** Where the next `changes` starts, and what changed since `cursor`. */
  async changes({ cursor }) {
    if (!cursor) {
      const start = await (await this.call('/drive/v3/changes/startPageToken?supportsAllDrives=true')).json()
      return { changes: [], cursor: String(start.startPageToken) }
    }
    const query = new URLSearchParams({
      pageToken: cursor,
      fields: 'nextPageToken,newStartPageToken,changes(fileId,removed,file(trashed,parents))',
      pageSize: '200',
      supportsAllDrives: 'true',
      includeItemsFromAllDrives: 'true',
    })
    const answer = await (await this.call(`/drive/v3/changes?${query}`)).json()
    const changes = []
    // One page of changes asks about each folder once.
    const seen = new Map()
    for (const change of answer.changes ?? []) {
      if (typeof change.fileId !== 'string') continue
      const gone = change.removed || change.file?.trashed
      // Only what is inside the served folder is told; what left Drive
      // altogether has no parents to check, and its id says nothing.
      if (!gone) {
        let inside = false
        for (const parent of change.file?.parents ?? []) {
          if (await this.folderInside(parent, seen)) inside = true
        }
        if (!inside) continue
      }
      changes.push({ ref: change.fileId, change: gone ? 'removed' : 'updated' })
    }
    return { changes, cursor: String(answer.nextPageToken ?? answer.newStartPageToken ?? cursor) }
  }

  /** A new file in a folder of the served one. Nothing there is replaced. */
  async put({ folder, name, contentBase64 }) {
    if (typeof name !== 'string' || !name.trim() || name.length > 255 || /[\u0000-\u001f]/.test(name)) throw new DriveError(422, 'Give the file a name on one line.')
    if (typeof contentBase64 !== 'string') throw new DriveError(422, 'A new file comes as contentBase64.')
    const parent = await this.folder(folder)
    const bytes = Buffer.from(contentBase64, 'base64')
    const extension = name.includes('.') ? name.slice(name.lastIndexOf('.') + 1).toLowerCase() : ''
    const mime = MIME_BY_EXTENSION[extension] ?? 'application/octet-stream'
    const boundary = `aw${crypto.randomUUID().replaceAll('-', '')}`
    const body = Buffer.concat([
      Buffer.from(`--${boundary}\r\ncontent-type: application/json; charset=UTF-8\r\n\r\n${JSON.stringify({ name, parents: [parent] })}\r\n--${boundary}\r\ncontent-type: ${mime}\r\n\r\n`),
      bytes,
      Buffer.from(`\r\n--${boundary}--\r\n`),
    ])
    const query = new URLSearchParams({ uploadType: 'multipart', fields: FIELDS, supportsAllDrives: 'true' })
    const response = await this.call(`/upload/drive/v3/files?${query}`, {
      method: 'POST',
      headers: { 'content-type': `multipart/related; boundary=${boundary}` },
      body,
    })
    return itemOf(await response.json())
  }
}
