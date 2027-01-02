import { FileText, Paperclip } from 'lucide-react'

import type { IconGlyph } from '../ui'

/** Every kind of thing search finds, as a person reads it. */
export const KIND_LABEL = {
  decision: 'Decision',
  page: 'Page',
  thread: 'Thread',
  task: 'Task',
  record: 'Record',
  message: 'Message',
  file: 'File',
  link: 'Link',
  whiteboard: 'Whiteboard',
  sheet: 'Sheet',
  artifact: 'Artifact',
  // Places quick search finds by name.
  space: 'Project',
  channel: 'Channel',
  dm: 'Direct message',
  group: 'Group',
  person: 'Person',
} as const

export type SearchKind = keyof typeof KIND_LABEL

export const KIND_ICON: Record<SearchKind, IconGlyph> = {
  page: FileText,
  decision: 'bookmark',
  thread: 'messages',
  task: 'checklist',
  record: 'layers',
  message: 'message',
  file: Paperclip,
  link: 'link',
  whiteboard: 'whiteboard',
  sheet: 'table',
  artifact: 'artifact',
  space: 'folder',
  channel: 'hash',
  dm: 'message',
  group: 'users',
  person: 'user',
}
