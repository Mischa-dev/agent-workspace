import type { DocKind } from './docsModel'

/** Up to this many lines of a page fit its picture. */
const LINES = 9

/** A page's first lines, as headings, list items and text, without the marks Markdown writes them with. */
function firstLines(markdown: string) {
  return markdown
    .split('\n')
    .map((line) => line.trim())
    .filter((line) => line && !/^([-*_=|: ]{3,}|```.*|<.*>)$/.test(line))
    .slice(0, LINES)
    .map((line) => {
      const heading = /^#{1,6}\s+/.test(line)
      const item = /^([-*+]|\d+[.)])\s+/.test(line)
      const text = line
        .replace(/^(#{1,6}|[-*+]|\d+[.)]|>)\s+/, '')
        .replace(/^\[[ x]\]\s+/i, '')
        .replace(/!?\[([^\]]*)\]\([^)]*\)/g, '$1')
        .replace(/[*_`~|]+/g, ' ')
        .trim()
      return { kind: heading ? 'head' : item ? 'item' : 'text', text }
    })
    .filter((line) => line.text)
}

const CELLS = Array.from({ length: 24 }, (_, index) => index)
const BARS = [46, 72, 58, 88, 64, 96]

/** A small picture of a document: how a page starts, or the shape of any other kind. */
export function DocThumb({ excerpt, kind }: { excerpt?: string | null; kind: DocKind }) {
  const lines = kind === 'page' && excerpt ? firstLines(excerpt) : []
  return (
    <span aria-hidden="true" className={`aw-thumb is-${kind}`} data-part="doc-thumb">
      {kind === 'page' ? (
        <span className="aw-thumb__paper">
          {lines.length ? lines.map((line, index) => <span className={`is-${line.kind}`} key={index}>{line.text}</span>) : <span className="is-text">Empty page</span>}
        </span>
      ) : kind === 'sheet' ? (
        <span className="aw-thumb__grid">
          {CELLS.map((cell) => (
            <i key={cell} />
          ))}
        </span>
      ) : kind === 'whiteboard' ? (
        <svg viewBox="0 0 160 90">
          <path d="M52 30H76M104 45V62M62 71H34V46" />
          <rect height="22" rx="4" width="40" x="12" y="19" />
          <rect className="is-lit" height="30" rx="4" width="50" x="78" y="15" />
          <rect height="20" rx="10" width="56" x="64" y="62" />
        </svg>
      ) : kind === 'dashboard' ? (
        <span className="aw-thumb__bars">
          {BARS.map((height) => (
            <i key={height} style={{ height: `${height}%` }} />
          ))}
        </span>
      ) : (
        <span className="aw-thumb__cards">
          {CELLS.slice(0, 6).map((cell) => (
            <i key={cell} />
          ))}
        </span>
      )}
    </span>
  )
}
