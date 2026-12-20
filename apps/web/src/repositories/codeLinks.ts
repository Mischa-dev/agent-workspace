// A page, sheet, whiteboard or artifact can be about a repository or a pull
// request (AWD-340): a link made by hand, read with the reader's access, so
// someone who may not see a space's code sees none of them.
import type { ThingLink } from '../modules/contract'
import type { ChipTone } from '../ui'

export type CodeLink = { id: string; kind: 'pull_request' | 'repository'; title: string; href: string; status: string | null }

const CODE_KINDS = ['pull_request', 'repository']

/** Whether a linked thing is code, which has its own list. */
export function isCode(kind: string) {
  return CODE_KINDS.includes(kind)
}

/** The repositories and pull requests a thing says it is about, pull requests first. */
export function codeLinksOf(links: ThingLink[] | undefined): CodeLink[] {
  return (links ?? [])
    .filter((link) => link.kind === 'about' && link.direction === 'outgoing' && isCode(link.other.kind))
    .map((link) => ({
      id: link.other.id,
      kind: link.other.kind as CodeLink['kind'],
      title: link.other.title,
      href: link.other.href,
      status: link.other.status ?? null,
    }))
    .sort((a, b) => (a.kind === b.kind ? a.title.localeCompare(b.title) : a.kind === 'pull_request' ? -1 : 1))
}

const STATE_WORDS: Record<string, string> = { open: 'Open', draft: 'Draft', merged: 'Merged', closed: 'Closed', archived: 'Archived' }

export function stateWords(status: string | null) {
  return status ? (STATE_WORDS[status] ?? status) : null
}

export function stateTone(status: string | null): ChipTone {
  return status === 'merged' ? 'success' : status === 'open' ? 'agent' : 'muted'
}

export function kindWords(kind: CodeLink['kind']) {
  return kind === 'pull_request' ? 'Pull request' : 'Repository'
}

/** A link opens in the app when it is a path, and in a new tab otherwise. Only http(s) addresses are followed. */
export function outside(href: string) {
  return /^https?:\/\//i.test(href)
}
