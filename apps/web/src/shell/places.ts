import type { Experience } from '../experience/layout'
import type { PartId } from '../experience/parts'
import type { IconName } from '../ui'

/** One of the few places the whole app is reached from. */
export type Place = {
  id: 'home' | 'chats' | 'tasks' | 'docs' | 'agents'
  label: string
  icon: IconName
  path: string
  /** What its own first page is called among its tabs. */
  first: string
  /** The old-form addresses that belong to it, so it stays lit inside. */
  holds: RegExp
  /** Shows while the layout shows any of these. */
  parts?: readonly PartId[]
  module?: string
}

/**
 * The five places, the same on a computer and a phone: what needs you, and
 * then the three nouns (chats, tasks, docs) and the agents you hand work to.
 * Everything else a workspace can hold is reached from one of them. Each
 * project has Tasks and Docs of its own (and often a pinned "My tasks" view),
 * so these two say they cover every project.
 */
const PLACES: readonly Place[] = [
  { id: 'home', label: 'Home', icon: 'home', path: '/home', first: 'Overview', holds: /^\/(home|inbox|later|knowledge)(\/|$)/ },
  { id: 'chats', label: 'Chats', icon: 'message', path: '/messages', first: 'All chats', holds: /^\/(messages(?!\/agents)|threads)(\/|$)/, module: 'messages' },
  { id: 'tasks', label: 'All my tasks', icon: 'checklist', path: '/my-work', first: 'My tasks', holds: /^\/(my-work|initiatives)(\/|$)/, parts: ['workspace.my_work'] },
  { id: 'docs', label: 'All docs', icon: 'folder', path: '/docs', first: 'All docs', holds: /^\/(docs|pages|whiteboards)(\/|$)/, parts: ['area.docs', 'area.pages', 'area.whiteboards'] },
  { id: 'agents', label: 'Agents', icon: 'bot', path: '/messages/agents', first: 'All agents', holds: /^\/(messages\/agents|runs|assistant|jobs)(\/|$)/, module: 'agents' },
]

/** What a place is called here, in the layout's own word for a task. */
export function placeLabel(place: Place, experience: Pick<Experience, 'word'>): string {
  return place.id === 'tasks' ? `All my ${experience.word('task', 'many')}` : place.label
}

export function placesFor(experience: Pick<Experience, 'shows' | 'moduleOn'>): Place[] {
  return PLACES.filter((place) => (!place.parts || place.parts.some(experience.shows)) && (!place.module || experience.moduleOn(place.module)))
}

/** The place an address (in its old form) belongs to. */
export function placeOf(path: string): Place['id'] | null {
  return PLACES.find((place) => place.holds.test(path))?.id ?? null
}

export const PLACE_LABELS = Object.fromEntries(PLACES.map((place) => [place.id, place.label])) as Record<Place['id'], string>
