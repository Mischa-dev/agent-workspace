import type { DocEntry } from '../api/generated/operations'
import type { ChipTone } from '../ui'

export type OutOfDate = NonNullable<DocEntry['outOfDate']>

/** Why a document may be out of date: a sentence on the document, and words for its row in Docs. */
export const OUT_OF_DATE: Record<OutOfDate, { sentence: string; row: string }> = {
  replaced: { sentence: 'Another document replaced this.', row: 'Replaced' },
  marked: { sentence: 'Someone marked this as out of date.', row: 'Out of date' },
  work_finished: { sentence: 'The work this report is about has finished since.', row: 'its work has finished' },
  unchecked: { sentence: 'Nobody has changed or checked this in months.', row: 'not checked in months' },
}

/** The chip a row gets when someone said the document is no longer right; the app's own guesses stay in the quiet line. */
export function outOfDateChip(reason: DocEntry['outOfDate']): { label: string; tone: ChipTone } | null {
  return reason === 'replaced' || reason === 'marked' ? { label: OUT_OF_DATE[reason].row, tone: 'muted' } : null
}

/** What asking an agent for an update to a document says. */
export function updateText(title: string, url: string, reason?: OutOfDate | null) {
  const why = reason ? ` ${OUT_OF_DATE[reason].sentence}` : ''
  return `Bring “${title}” up to date: ${url}${why}\n\nRead it, check it against how things are now, and fix what’s wrong. If it’s still right, say so on it. If something else replaced it, mark which. Tell me what you changed.`
}

/** What asking an agent to sort loose documents says. */
export function sortText(project: string, loose: number) {
  return `Sort the docs of “${project}”. ${loose} of them aren’t in a folder. Make a few folders by topic, move each document into the one it belongs in, and mark the ones another document has replaced. Don’t archive or delete anything. Tell me how you sorted them.`
}
