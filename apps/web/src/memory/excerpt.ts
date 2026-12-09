import { plainPreview } from '../ui'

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
  const blocks = whole
    .split(/\s+(?=(?:#{1,6}|[-*+]|\d+[.)]|>)\s)/)
    .map((block) => plainPreview(block))
    .filter(Boolean)
  const name = title.trim().toLowerCase()
  const first = blocks[0]
  if (name && first && /^\s*#{1,6}\s/.test(whole) && first.toLowerCase().startsWith(name) && !/^[\p{L}\p{N}]/u.test(first.slice(name.length))) {
    blocks[0] = first.slice(name.length).trimStart()
  }
  return plainPreview(blocks.filter(Boolean).join(' · '), 240)
}
