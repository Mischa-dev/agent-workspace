import { plainPreview } from '../ui'

/** How much of a page the server sends (`left(…, 240)` in memory.rs): one this long was cut there. */
const EXCERPT = 240

/**
 * The Markdown blocks in a page's one-line start. A number only opens a list
 * item where a list would have it (1, then 2, then 3), so "review (Nov 3) went
 * well" and "due Nov 4. Then" stay whole.
 */
function splitBlocks(line: string) {
  const blocks: string[] = []
  let from = 0
  let next = /^\s*1[.)]\s/.test(line) ? 2 : 1
  for (const match of line.matchAll(/\s+(?=(?:#{1,6}|[-*+]|(\d+)[.)]|>)\s)/g)) {
    if (match[1] !== undefined) {
      const number = Number(match[1])
      if (number !== 1 && number !== next) continue
      next = number + 1
    }
    blocks.push(line.slice(from, match.index))
    from = match.index + match[0].length
  }
  return [...blocks, line.slice(from)]
}

/**
 * A page's excerpt as plain words. The server sends the start of the page on
 * one line, so the breaks go back in where a Markdown block starts (a
 * heading, list item or quote) for the markers to drop out, and a link the
 * cut ended inside keeps its words. A page that opens with its own title as
 * a heading doesn't say it twice: only a heading, and only the title as
 * whole words, so "API" stays on a page that starts "APIs must…".
 */
export function excerptText(excerpt: string, title = '') {
  const whole = excerpt.replace(/\[([^\]]*)\]\([^)]*$/, '$1').replace(/\[([^\]]*)$/, '$1')
  const blocks = splitBlocks(whole)
    .map((block) => plainPreview(block))
    .filter(Boolean)
  const name = title.trim().toLowerCase()
  const first = blocks[0]
  if (name && first && /^\s*#{1,6}\s/.test(whole) && first.toLowerCase().startsWith(name) && !/^[\p{L}\p{N}]/u.test(first.slice(name.length))) {
    blocks[0] = first.slice(name.length).trimStart()
  }
  const text = plainPreview(blocks.filter(Boolean).join(' · '), EXCERPT)
  return excerpt.length < EXCERPT || text.endsWith('…') ? text : `${text.replace(/[\s·]*\S*$/, '')}…`
}
