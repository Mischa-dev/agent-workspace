// The quick search window's results (AWD-348): what this browser already
// knows by name, shown at once and the most used first, then what
// `quick_search` finds as you type.
import { useQuery } from '@tanstack/react-query'
import type { ReactNode } from 'react'

import { opQuery, type OpOutput } from '../api/ops'
import { useWorkspaceId } from '../app/workspace'
import { KIND_ICON, KIND_LABEL } from '../memory/searchKinds'
import { Avatar, formatRelativeShort, Icon, type CommandItem } from '../ui'
import { matchScore } from '../ui/commandModel'
import { MarkedText } from '../ui/MarkedText'
import type { RecentPlace } from './recentPlaces'
import { usedWeight } from './recentPlaces'

export type QuickHit = OpOutput<'quick_search'>['hits'][number]

export const RESULTS = 'Results'

/** The groups whose entries are places with a name: once something is typed, they are results. */
const NAMED = new Set(['Recent', 'Channels', 'Threads', 'Projects', 'Messages', 'People'])

/** How many of the places known here lead the results, so that what's found has room and nothing jumps. */
const KNOWN = 4

/**
 * Where results stand among commands: under one whose name starts with
 * what's typed ("Settings"), over one with it somewhere inside. When a
 * result is called exactly that, results lead.
 */
const RESULT_SCORE = 75
const NAMED_SCORE = 101
/** "See every result" comes right after them. */
export const AFTER_RESULTS = 74

export function useQuickSearch(typed: string, spaceId: string | undefined, enabled: boolean) {
  const workspaceId = useWorkspaceId() ?? undefined
  const q = typed.trim()
  return useQuery({
    ...opQuery('quick_search', { q, ...(spaceId ? { spaceId } : {}) }, { workspaceId }),
    enabled: enabled && Boolean(workspaceId) && q.length >= 2,
    // The last letters' results stay while the next are looked for. Another workspace's, or another project's, never do.
    placeholderData: (previous, asked) => {
      const [, inWorkspace, , input] = asked?.queryKey ?? []
      return inWorkspace === workspaceId && (input as { spaceId?: string } | undefined)?.spaceId === spaceId ? previous : undefined
    },
    staleTime: 15_000,
    retry: false,
  })
}

/** A name without the sign it's written with: `#general`, `@mara`. */
const bare = (name: string) => name.trim().replace(/^[#@](?=.)/, '')

/** The groups also known by what stands beside the name: a person's handle, a project's key. */
const BY_HINT = new Set(['People', 'Projects'])

/** How well what's typed names an entry, by its name or by its handle or key. */
function namedBy(item: CommandItem, typed: string) {
  return Math.max(matchScore(bare(item.label), bare(typed)), BY_HINT.has(item.group) && item.hint ? matchScore(bare(item.hint), bare(typed)) : 0)
}

const words = (text: string) => text.toLocaleLowerCase().split(/\s+/).filter(Boolean)

/** Whether a result for the letters typed before still fits the ones typed now. */
export function stillFits(hit: Pick<QuickHit, 'title' | 'snippet' | 'detail'>, typed: string) {
  const text = `${hit.title} ${hit.detail ?? ''} ${(hit.snippet ?? '').replaceAll('**', '')}`.toLocaleLowerCase()
  return words(typed).every((word) => text.includes(word))
}

/** The id of the thing an entry or an address leads to: the one it ends with. A list inside a project ends with none, and is itself. */
function thingOf(text: string) {
  return (/([0-9a-f]{8}-[0-9a-f-]{27})\/?$/i.exec(text)?.[1] ?? text).toLowerCase()
}

function lineOf(hit: QuickHit): ReactNode {
  const kind = KIND_LABEL[hit.kind as keyof typeof KIND_LABEL] ?? ''
  const about = hit.detail ?? (hit.kind === 'message' ? '' : kind)
  return (
    <>
      {about ? <span className="aw-cmdk__about">{about}</span> : null}
      {about && hit.snippet ? <span aria-hidden="true">·</span> : null}
      {hit.snippet ? (
        <span className="aw-cmdk__words">
          <MarkedText limit={160} text={hit.snippet} />
        </span>
      ) : null}
    </>
  )
}

function markOf(hit: QuickHit): ReactNode {
  if (hit.accountId) return <Avatar name={hit.title} seed={hit.accountId} size={20} />
  return <Icon name={KIND_ICON[hit.kind as keyof typeof KIND_ICON] ?? 'search'} size={16} />
}

/**
 * The entries as they show once something is typed. `items` are the window's
 * own; those that are places join `hits` in one list, each thing once, and
 * the rest stay commands.
 */
export function withResults({
  hits,
  items,
  open,
  places,
  typed,
}: {
  hits: QuickHit[]
  items: CommandItem[]
  /** Opens a result. */
  open: (hit: QuickHit) => void
  places: RecentPlace[]
  typed: string
}): CommandItem[] {
  const now = Date.now()
  const used = new Map(places.map((place) => [thingOf(place.path), usedWeight(place, now)]))
  const found = new Map(hits.map((hit) => [hit.id.toLowerCase(), hit]))
  // A person you have a DM with is that DM.
  const people = new Set(hits.filter((hit) => hit.kind === 'dm').map((hit) => hit.accountId?.toLowerCase()))
  const seen = new Set<string>()
  const known = items
    .filter((item) => NAMED.has(item.group))
    .map((item, order) => {
      const thing = thingOf(item.id)
      return { item, order, thing, score: namedBy(item, typed), weight: used.get(thing) ?? 0 }
    })
    // By the start of a word: letters scattered through a title are no reason to lead.
    .filter((candidate) => candidate.score >= 60 && !people.has(candidate.thing))
    .sort((left, right) => Number(right.score >= 100) - Number(left.score >= 100) || right.weight - left.weight || right.score - left.score || left.order - right.order)
    .filter(({ thing }) => !seen.has(thing) && Boolean(seen.add(thing)))
    .slice(0, KNOWN)
  const score = known[0]?.score === 100 || hits[0]?.title.toLocaleLowerCase() === typed.toLocaleLowerCase() ? NAMED_SCORE : RESULT_SCORE
  const listed = new Set(known.map(({ thing }) => thing))
  return [
    ...known.map(({ item, thing }) => {
      const hit = found.get(thing)
      return {
        ...item,
        // What a page calls itself in the tab says its project too.
        label: hit?.title ?? item.label,
        group: RESULTS,
        // A DM shows the other one's face, wherever it was known from.
        mark: item.mark ?? (hit?.accountId ? markOf(hit) : undefined),
        matched: true,
        score,
        shortcut: undefined,
        hint: hit?.at ? formatRelativeShort(hit.at) : undefined,
        line: hit ? lineOf(hit) : item.line ?? <span className="aw-cmdk__about">{item.hint}</span>,
      }
    }),
    ...hits
      .filter((hit) => !listed.has(hit.id.toLowerCase()))
      .map((hit) => ({
        id: `q:${hit.kind}:${hit.id}`,
        group: RESULTS,
        label: hit.title,
        line: lineOf(hit),
        hint: hit.at ? formatRelativeShort(hit.at) : undefined,
        mark: markOf(hit),
        matched: true,
        score,
        onSelect: () => open(hit),
      })),
    ...items.filter((item) => !NAMED.has(item.group)),
  ]
}
