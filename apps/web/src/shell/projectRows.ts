import type { Experience } from '../experience/layout'
import { sidebarRows } from '../modules/registry'

/** Rows ranked this low or lower are a project's main places. */
const MAIN = 20

/**
 * A project's places from its modules' registrations: the main ones (tasks
 * and docs, with whatever the layout puts first), and the rest, which its
 * menu lists.
 */
export function projectRows(experience: Pick<Experience, 'shows' | 'moduleOn' | 'lead'>) {
  const leads = (part: string | undefined) => Boolean(part && experience.lead.includes(part))
  const rows = sidebarRows('project', experience).sort((left, right) => Number(leads(right.part)) - Number(leads(left.part)))
  const main = (row: (typeof rows)[number]) => row.rank <= MAIN || leads(row.part)
  return { leading: rows.filter(main), rest: rows.filter((row) => !main(row)) }
}
