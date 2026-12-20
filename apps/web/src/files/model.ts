// Files and link previews as the server sends them (W20): types, checks and
// URLs, small enough for the initial load. Uploading lives in ./api.

import { apiUrl } from '../api/client'

/** A file on a message, task or comment. Its URLs are built from the id and checked against the session. */
export type FileAttachment = {
  id: string
  name: string
  contentType: string
  size: number
  /** Set for images shown inline. */
  width: number | null
  height: number | null
  /** The task comment it was posted with. */
  commentId: string | null
  /** The start of a text or code file, to show before it is opened. */
  preview: string | null
  /** Set for video and audio that play in place (the server serves those inline, with byte ranges). */
  media: 'video' | 'audio' | null
  uploadedBy: string
  createdAt: string
}

/** A web page's title, description and image, under a message that links to it. */
export type LinkPreview = {
  id: string
  url: string
  title: string
  description: string | null
  siteName: string | null
  imageWidth: number | null
  imageHeight: number | null
}

type WireRecord = Record<string, unknown>

function record(value: unknown): WireRecord | null {
  return value && typeof value === 'object' && !Array.isArray(value) ? (value as WireRecord) : null
}

function positive(value: unknown) {
  return typeof value === 'number' && Number.isFinite(value) && value > 0 ? Math.round(value) : null
}

const ID = /^[0-9a-f-]{36}$/i

export function normalizeFile(value: unknown): FileAttachment | null {
  const file = record(value)
  if (!file || typeof file.id !== 'string' || !ID.test(file.id) || typeof file.name !== 'string') return null
  return {
    id: file.id,
    name: file.name.slice(0, 255),
    contentType: typeof file.contentType === 'string' ? file.contentType : 'application/octet-stream',
    size: typeof file.size === 'number' && file.size >= 0 ? file.size : 0,
    width: positive(file.width),
    height: positive(file.height),
    commentId: typeof file.commentId === 'string' ? file.commentId : null,
    preview: typeof file.preview === 'string' ? file.preview.slice(0, 2000) : null,
    media: file.media === 'video' || file.media === 'audio' ? file.media : null,
    uploadedBy: typeof file.uploadedBy === 'string' ? file.uploadedBy : '',
    createdAt: typeof file.createdAt === 'string' ? file.createdAt : '',
  }
}

export function normalizeFiles(value: unknown): FileAttachment[] {
  return Array.isArray(value) ? value.map(normalizeFile).filter((file): file is FileAttachment => file !== null) : []
}

export function normalizeLinkPreview(value: unknown): LinkPreview | null {
  const preview = record(value)
  if (!preview || typeof preview.id !== 'string' || !ID.test(preview.id)) return null
  if (typeof preview.url !== 'string' || !/^https?:\/\//i.test(preview.url)) return null
  if (typeof preview.title !== 'string' || !preview.title.trim()) return null
  return {
    id: preview.id,
    url: preview.url,
    title: preview.title.slice(0, 300),
    description: typeof preview.description === 'string' ? preview.description.slice(0, 600) : null,
    siteName: typeof preview.siteName === 'string' ? preview.siteName.slice(0, 100) : null,
    imageWidth: positive(preview.imageWidth),
    imageHeight: positive(preview.imageHeight),
  }
}

export function normalizeLinkPreviews(value: unknown): LinkPreview[] {
  return Array.isArray(value)
    ? value.map(normalizeLinkPreview).filter((preview): preview is LinkPreview => preview !== null)
    : []
}

/**
 * An external link attached to a message, comment, task or page (AWD-339).
 * Only an address: the app never opens or fetches it, so it works whatever the
 * destination needs to sign in.
 */
export type LinkAttachment = {
  id: string
  url: string
  /** Where it really goes, as the server wrote it (an international name in its ASCII form). */
  host: string
  title: string | null
  addedBy: string
  createdAt: string
  /** The message or comment it was sent with. */
  messageId: string | null
  taskId: string | null
  pageId: string | null
}

export function normalizeLink(value: unknown): LinkAttachment | null {
  const link = record(value)
  if (!link || typeof link.id !== 'string' || !ID.test(link.id)) return null
  if (typeof link.url !== 'string' || !/^https?:\/\//i.test(link.url)) return null
  if (typeof link.host !== 'string' || !link.host) return null
  const id = (key: string) => (typeof link[key] === 'string' && ID.test(link[key] as string) ? (link[key] as string) : null)
  return {
    id: link.id,
    url: link.url,
    host: link.host.slice(0, 260),
    title: typeof link.title === 'string' && link.title.trim() ? link.title.slice(0, 300) : null,
    addedBy: typeof link.addedBy === 'string' ? link.addedBy : '',
    createdAt: typeof link.createdAt === 'string' ? link.createdAt : '',
    messageId: id('messageId'),
    taskId: id('taskId'),
    pageId: id('pageId'),
  }
}

export function normalizeLinks(value: unknown): LinkAttachment[] {
  return Array.isArray(value) ? value.map(normalizeLink).filter((link): link is LinkAttachment => link !== null) : []
}

/** The longest address the server keeps. */
export const MAX_LINK_LENGTH = 2048
/** The most links one message carries. */
export const MAX_MESSAGE_LINKS = 10

/**
 * Checks an address the way the server will before it is sent: http or https,
 * with a host and no user name or password. A bare "example.com/x" gets
 * https. The query and fragment are kept as typed.
 */
export function checkLinkAddress(raw: string): { url: string; host: string } | { error: string } {
  const typed = raw.trim()
  if (!typed) return { error: 'Enter an address.' }
  if (typed.length > MAX_LINK_LENGTH) return { error: 'That address is too long.' }
  if ([...typed].some((character) => /\s/.test(character) || character.charCodeAt(0) < 32 || character.charCodeAt(0) === 127)) {
    return { error: 'An address can’t have spaces in it.' }
  }
  const schemed = /^[a-z][a-z0-9+.-]*:/i.test(typed) && !/^[^:/?#]+:\d+(?:[/?#]|$)/.test(typed) ? typed : `https://${typed}`
  let parsed: URL
  try {
    parsed = new URL(schemed)
  } catch {
    return { error: 'That isn’t a web address.' }
  }
  if (parsed.protocol !== 'http:' && parsed.protocol !== 'https:') return { error: 'Only http and https links can be attached.' }
  if (!parsed.hostname) return { error: 'That address has no site in it.' }
  if (parsed.username || parsed.password) return { error: 'Leave the user name and password out of the address.' }
  return { url: parsed.href, host: parsed.host }
}

/** An external link waiting in a composer: checked, and sent by address and title. */
export type ComposerLink = { id: string; url: string; host: string; title: string | null }

/** What a send takes for its links: none left out entirely. */
export const linksToSend = (links: ComposerLink[] | undefined) =>
  links?.length ? links.map((link) => ({ url: link.url, title: link.title })) : undefined

/** A link's address without its scheme, for when it has no title. */
export function linkLabel(link: { url: string; title?: string | null }) {
  if (link.title) return link.title
  return link.url.replace(/^https?:\/\//i, '').replace(/\/$/, '')
}

export const fileContentUrl = (id: string, download = false) =>
  apiUrl(`/api/v1/files/${encodeURIComponent(id)}/content${download ? '?download=1' : ''}`)
export const fileThumbnailUrl = (id: string) => apiUrl(`/api/v1/files/${encodeURIComponent(id)}/thumbnail`)
export const linkPreviewImageUrl = (id: string) => apiUrl(`/api/v1/link-previews/${encodeURIComponent(id)}/image`)

/** Shown inline as a picture (the server sets width and height only for those). */
export const isInlineImage = (file: FileAttachment) => file.width !== null && file.height !== null

export function formatBytes(bytes: number) {
  if (bytes < 1024) return `${bytes} B`
  const units = ['KB', 'MB', 'GB']
  let value = bytes / 1024
  let unit = 0
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024
    unit += 1
  }
  return `${value < 10 ? value.toFixed(1) : Math.round(value)} ${units[unit]}`
}
