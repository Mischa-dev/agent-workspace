import type { LinkPart } from '../../api/generated/operations'
import type { Thing, ThingLink } from '../contract'

// The parts of a thing a link names (AWD-340): the chart a page shows, the
// named range an artifact reads. The server says which, and whether the
// thing still has it; these are the words for one.

const NOUN: Record<LinkPart['kind'], string> = {
  chart: 'chart',
  range: 'named range',
  cells: 'block of cells',
  tab: 'tab',
  view: 'view',
  design: 'design',
  frame: 'frame',
  block: 'block',
}

/** One part in words, such as chart “Costs” or cells Budget!A1:B9. */
export function partWords(part: LinkPart): string {
  if (part.gone) return `a ${NOUN[part.kind]} that is gone`
  switch (part.kind) {
    case 'range':
      return `range “${part.key}”`
    case 'cells':
      return `cells ${part.key}`
    case 'design':
      return `design ${part.key}`
    case 'block':
      return 'one block'
    default:
      return part.label ? `${NOUN[part.kind]} “${part.label}”` : `a ${NOUN[part.kind]}`
  }
}

/** What a link says about its target, after the kind word: "shows chart “Costs”", "embeds it", or nothing. */
export function linkWords(link: Pick<ThingLink, 'kind' | 'parts'>): string {
  const parts = (link.parts ?? []).map(partWords)
  if (link.kind === 'embeds') return parts.length ? `shows ${list(parts)}` : 'embeds it'
  return parts.length ? `uses ${list(parts)}` : ''
}

function list(words: string[]): string {
  if (words.length <= 1) return words.join('')
  return `${words.slice(0, -1).join(', ')} and ${words[words.length - 1]}`
}

/** The things whose links to this one name the part (a sheet's chart by id, a named range by name). */
export function usesOfPart(links: readonly ThingLink[] | undefined, kind: LinkPart['kind'], key: string): Thing[] {
  const wanted = key.toLowerCase()
  return (links ?? [])
    .filter((link) => link.direction === 'incoming' && (link.parts ?? []).some((part) => part.kind === kind && part.key.toLowerCase() === wanted))
    .map((link) => link.other)
}

/** "Review", "Review and What if", "Review, What if and 2 more". */
export function titlesOf(things: readonly Thing[]): string {
  const titles = things.slice(0, 2).map((thing) => thing.title)
  const more = things.length - titles.length
  return list(more > 0 ? [...titles, `${more} more`] : titles)
}
