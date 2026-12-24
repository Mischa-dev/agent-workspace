// The template library's words (AWD-340): what each kind is called, what a
// template of it keeps, where a library is and what a copy left behind.
import type { TemplateEntry, TemplateLeftOut, TemplateLibrary, TemplateLibraryPlace } from '../api/generated/operations'
import { spaceHref } from '../app/href'
import { hrefFor } from '../app/thingHref'
import type { IconName } from '../ui'

export type TemplateKind = TemplateEntry['kind']

export const TEMPLATE_KINDS: readonly TemplateKind[] = ['page', 'sheet', 'whiteboard', 'artifact']

export const KIND_WORDS: Record<TemplateKind, { noun: string; label: string; many: string; icon: IconName; keeps: string }> = {
  page: { noun: 'page', label: 'Page', many: 'Pages', icon: 'page', keeps: 'Its text and the pictures it shows.' },
  sheet: { noun: 'sheet', label: 'Sheet', many: 'Sheets', icon: 'table', keeps: 'Its tabs, formulas, formats, rules, named ranges and charts.' },
  whiteboard: { noun: 'whiteboard', label: 'Whiteboard', many: 'Whiteboards', icon: 'whiteboard', keeps: 'Its drawing, with every frame and note.' },
  artifact: { noun: 'artifact', label: 'Artifact', many: 'Artifacts', icon: 'artifact', keeps: 'Its current design, with the polls and forms it declares.' },
}

/** What always stays with the original, whatever the kind. */
export const STAYS = 'Comments, history, votes, responses and who it is shared with stay with the original.'

/** The libraries in the order they are shown, with the heading each has. */
export const LIBRARY_ORDER: readonly TemplateLibrary[] = ['space', 'workspace', 'personal', 'built_in']

export function libraryHeading(library: TemplateLibrary, spaceName?: string | null): string {
  switch (library) {
    case 'space':
      return spaceName ?? 'This space'
    case 'workspace':
      return 'Workspace'
    case 'personal':
      return 'Yours'
    case 'built_in':
      return 'Built in'
  }
}

/** Who can use a template kept in a library, said before it is saved there. */
export function libraryAudience(place: Pick<TemplateLibraryPlace, 'library' | 'spaceName'>): string {
  switch (place.library) {
    case 'personal':
      return 'Only you can use it.'
    case 'workspace':
      return 'Everyone in the workspace can use it.'
    default:
      return `Everyone who can open ${place.spaceName} can use it.`
  }
}

export function libraryOption(place: Pick<TemplateLibraryPlace, 'library' | 'spaceName'>): string {
  switch (place.library) {
    case 'personal':
      return 'My templates'
    case 'workspace':
      return 'The workspace’s templates'
    default:
      return `${place.spaceName}’s templates`
  }
}

/** A built-in page template's title without its variables: "Meeting notes {{date}}" is "Meeting notes", "{{project}} brief" is "Brief". */
export function templateTitle(title: string): string {
  const plain = title.replace(/\{\{[^}]*\}\}/g, '').replace(/\s+/g, ' ').trim()
  return plain ? plain.charAt(0).toUpperCase() + plain.slice(1) : title
}

/**
 * A template's summary as a line to read. A page's is the start of its text,
 * so its Markdown marks go, a variable shows as "…" and a heading starts a
 * new part.
 */
export function templateSummary(summary: string): string {
  return summary
    .replace(/!?\[([^\]]*)\]\([^)]*\)/g, '$1')
    .replace(/\{\{[^}]*\}\}/g, '…')
    .replace(/(^|\s)#{1,6}\s+/g, (_mark, before: string) => (before ? ' · ' : ''))
    .replace(/[*_`>]/g, '')
    .replace(/\s+/g, ' ')
    .replace(/^\s*·\s*/, '')
    .trim()
}

/**
 * What a template is about. A built-in page is headings with blanks under
 * them, so its card names the headings: "Attendees, Agenda, Notes". The
 * text arrives as one line, so a heading ends at its first list, table,
 * number or blank, or where a new sentence starts.
 */
export function templateAbout({ kind, library, summary }: Pick<TemplateEntry, 'kind' | 'library' | 'summary'>): string {
  if (kind !== 'page' || library !== 'built_in') return templateSummary(summary)
  const headings = summary
    .split(/(?:^|\s)##+\s+/)
    .slice(1)
    .map((part) => part.split(/\s(?=[-|…\d[\p{Lu}]|\{\{)/u)[0].trim())
    .filter((heading) => heading && !heading.endsWith('…'))
  return headings.length > 1 ? headings.join(', ') : templateSummary(summary)
}

function count(n: number, one: string, many: string): string {
  return n === 1 ? `1 ${one}` : `${n} ${many}`
}

/**
 * What a template copy left with the original because it belongs to another
 * space, as one sentence; nothing when everything came along.
 */
export function leftOutLine(kind: TemplateKind, left: TemplateLeftOut): string | null {
  const parts: string[] = []
  if (left.outsideThings > 0) {
    parts.push(
      kind === 'whiteboard'
        ? count(left.outsideThings, 'card of something in another space', 'cards of things in another space')
        : count(left.outsideThings, 'embed of something in another space', 'embeds of things in another space'),
    )
  }
  if (left.files > 0) parts.push(count(left.files, 'file the text doesn’t show', 'files the text doesn’t show'))
  if (left.bindings.length > 0) {
    parts.push(`${count(left.bindings.length, 'data source', 'data sources')} from another space (${left.bindings.join(', ')})`)
  }
  if (parts.length === 0) return null
  const list = parts.length === 1 ? parts[0] : `${parts.slice(0, -1).join(', ')} and ${parts[parts.length - 1]}`
  return `Left out: ${list}.`
}

/** Whether `words` all appear in a template's title or summary. */
export function matchesWords(entry: Pick<TemplateEntry, 'title' | 'summary'>, words: string): boolean {
  const text = `${entry.title} ${entry.summary}`.toLowerCase()
  return words
    .toLowerCase()
    .split(/\s+/)
    .filter(Boolean)
    .every((word) => text.includes(word))
}

/** Where a saved template opens: it is a thing of its kind, in its library's space. */
export function templateHref(entry: Pick<TemplateEntry, 'kind' | 'id' | 'spaceId'>): string | null {
  if (!entry.spaceId) return null
  if (entry.kind === 'artifact') return spaceHref(entry.spaceId, `/artifacts/${encodeURIComponent(entry.id)}`)
  return hrefFor({ kind: entry.kind, id: entry.id, spaceId: entry.spaceId })
}

/** Where what was made from a template opens. */
export function madeHref(made: { kind: TemplateKind; id: string; spaceId: string }): string {
  return templateHref(made) ?? hrefFor(made)
}

export const templateKeys = {
  preview: (kind: TemplateKind, id: string) => ['template', 'preview', kind, id] as const,
  /** One reading of a template: a version of it, as a light or a dark app shows it. */
  drawing: (kind: TemplateKind, id: string, version: number, dark: boolean) => ['template', 'preview', kind, id, version, dark] as const,
}
