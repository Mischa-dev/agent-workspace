// The shared contract (AWD-75, principle 1 of the build-out plan), as the web
// app reads it. It mirrors apps/server/src/modules/contract.rs; see
// docs/plans/modules.md.

/** What a tool does, in the one pattern every module's tools follow. */
export type ToolVerb = 'describe' | 'query' | 'create' | 'change' | 'suggest'

import type { LinkPart } from '../api/generated/operations'

/** How one thing relates to another; every link reads both ways. */
export type LinkKind = 'part_of' | 'blocks' | 'about' | 'made_from' | 'relates_to' | 'duplicates' | 'embeds'

/** A field's type: the one list, in fields/fieldModel.ts (T1.2). */
export type { FieldType } from '../fields/fieldModel'
import type { FieldType } from '../fields/fieldModel'

/** A way to look at many things at once: the one list, in views/kinds.ts (T1.2). */
export type { ViewKind as ViewType } from '../views/kinds'

/** A piece of screen the app draws for a module. */
export type PieceType = 'list' | 'table' | 'board' | 'detail' | 'fields' | 'form' | 'card' | 'actions'

export type Piece = {
  type: PieceType
  /** The kind of thing it shows. */
  thing: string
  /** Fields in order: the shared ones (`title`, `status`, `owner`) or the thing's own. */
  fields?: string[]
  groupBy?: string
  actions?: string[]
}

/** How a value reads as a chip; as the app's StatusChip draws them. */
export type ChipTone = 'muted' | 'agent' | 'warning' | 'success' | 'danger'

export type FieldDecl = {
  id: string
  label: string
  type: FieldType
  options?: string[]
  /** How a label or choice reads as a chip, by value; the rest read muted. */
  tones?: Record<string, ChipTone>
  /** Long text written in Markdown: drawn in full, not as a two-line summary. */
  markdown?: boolean
}

export type ThingDecl = { kind: string; one: string; many: string; href: string; fields: FieldDecl[] }

export type EmbedDecl = { id: string; label: string; description: string; thing: string; piece: Piece }

/** One thing, as any module, tool or screen sees it. */
export type Thing = {
  id: string
  kind: string
  module: string
  title: string
  /** A short handle drawn before the title, such as a task's key ("AWD-12"). */
  key?: string
  status?: string
  owner?: { id: string; name: string }
  projectId?: string
  /** The space it's in (today its project); none for a thing across a workspace. */
  spaceId?: string
  /** What holds it: a thread's channel, a record's collection, a subtask's task. */
  parentId?: string
  /** Its own version or revision. */
  version?: number
  updatedAt?: string
  href: string
  /** Values of the thing's own fields, by field id. */
  fields?: Record<string, FieldValue>
}

export type FieldValue = string | number | boolean | string[] | LinkValue | null

/** A link field's value: what it reads as, and where it goes (none when the reader can't open it). */
export type LinkValue = { label: string; href: string | null }

export type ThingLink = {
  kind: LinkKind
  direction: 'outgoing' | 'incoming'
  /** The link in words from this side, such as "Blocked by". */
  label: string
  other: Thing
  /** The parts of the linked-to thing the link names, such as the chart a page shows. */
  parts?: LinkPart[]
}

/** The fields every thing has, whatever its kind. */
export const SHARED_FIELDS: FieldDecl[] = [
  { id: 'title', label: 'Title', type: 'text' },
  { id: 'status', label: 'Status', type: 'status' },
  { id: 'owner', label: 'Owner', type: 'person' },
]
