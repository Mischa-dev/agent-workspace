import type { ReactNode } from 'react'

import { plainPreview, withEllipses } from './text'

const START = '\u0001'
const STOP = '\u0002'

/** What search wrote, as plain text, with the words that matched (wrapped in `**` by the server) marked. */
export function MarkedText({ limit = 320, text }: { limit?: number; text: string }) {
  // A table's row reads as its cells, without the bars between them.
  const cells = text.split('|').length > 3 ? text.replace(/\s*(?:\|[\s|]*)+/g, ' · ') : text
  const plain = withEllipses(plainPreview(cells.replace(/\*\*([\s\S]*?)\*\*/g, `${START}$1${STOP}`), limit))
  const parts: ReactNode[] = []
  for (const [index, part] of plain.split(new RegExp(`(${START}[^${STOP}]*${STOP})`)).entries()) {
    if (!part) continue
    if (part.startsWith(START)) parts.push(<mark key={index}>{part.slice(1, -1)}</mark>)
    else parts.push(part.replaceAll(START, '').replaceAll(STOP, ''))
  }
  return <>{parts}</>
}
