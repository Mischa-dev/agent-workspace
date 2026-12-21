import type { FileItem, FileSourceSendFormat } from '../api/generated/operations'

// Files in an outside store connected to the workspace (AWD-340): what one
// becomes when it is brought in, and what a page or sheet goes out as. A
// transfer copies; nothing here follows the other side afterwards.

export type Becomes = 'page' | 'sheet'

const SHEET_MIME = 'application/vnd.openxmlformats-officedocument.spreadsheetml.sheet'
const WORD_MIME = 'application/vnd.openxmlformats-officedocument.wordprocessingml.document'

/** The largest file each kind reads, as the server holds it. */
export const LARGEST: Record<Becomes, number> = { page: 20 * 1024 * 1024, sheet: 5 * 1024 * 1024 }

/**
 * What a file becomes here, by its name and then by what the store says it
 * is: a Word, Markdown or text file is a page, an Excel or CSV file a
 * sheet. Null for anything else, and for a folder.
 */
export function becomes(item: Pick<FileItem, 'kind' | 'mime' | 'name'>): Becomes | null {
  if (item.kind !== 'file') return null
  const dot = item.name.lastIndexOf('.')
  const extension = dot >= 0 ? item.name.slice(dot + 1).toLowerCase() : ''
  if (extension === 'xlsx' || extension === 'csv') return 'sheet'
  if (extension === 'docx' || extension === 'md' || extension === 'markdown' || extension === 'txt') return 'page'
  const mime = (item.mime ?? '').split(';')[0].trim()
  if (mime === SHEET_MIME || mime === 'text/csv') return 'sheet'
  if (mime === WORD_MIME || mime === 'text/markdown' || mime === 'text/x-markdown' || mime === 'text/plain') return 'page'
  return null
}

/** Why a file can't be brought in, in a few words; null when it can. */
export function cannotBring(item: FileItem, makes: ReadonlySet<Becomes>): string | null {
  const kind = becomes(item)
  if (!kind) return 'Not a document or a spreadsheet'
  if (!makes.has(kind)) return kind === 'page' ? 'You can’t make pages here' : 'You can’t make sheets here'
  if (item.size != null && item.size > LARGEST[kind]) return `Larger than ${LARGEST[kind] / (1024 * 1024)} MB`
  return null
}

/** The formats a copy goes out as, the one that keeps the most first. */
export const SEND_FORMATS: Record<Becomes, { value: FileSourceSendFormat; label: string; hint: string }[]> = {
  page: [
    { value: 'docx', label: 'Word', hint: 'A .docx file, with the parts of other pages this one shows written out.' },
    { value: 'markdown', label: 'Markdown', hint: 'A .md file of the page’s own text.' },
  ],
  sheet: [
    { value: 'xlsx', label: 'Excel', hint: 'An .xlsx file with every tab, its formulas and formats.' },
    { value: 'csv', label: 'CSV', hint: 'The first tab’s values as a .csv file.' },
  ],
}

/** A place in a store's folders: the root has no ref. */
export type Crumb = { ref: string | null; name: string }

/** Folders first, then files, each by name. */
export function sorted(items: FileItem[]): FileItem[] {
  return [...items].sort((a, b) => (a.kind === b.kind ? a.name.localeCompare(b.name, undefined, { numeric: true, sensitivity: 'base' }) : a.kind === 'folder' ? -1 : 1))
}
