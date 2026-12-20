// What changed between two versions of a page, for someone reading the
// history: the page as blocks (paragraphs, headings, lists, tables, fenced
// code), each one the same, added, removed, or changed with the words that
// differ. Compared as the Markdown each version was saved as.

export type WordPart = { kind: 'same' | 'added' | 'removed'; text: string }

export type BlockChange =
  | { kind: 'same'; text: string }
  | { kind: 'added'; text: string }
  | { kind: 'removed'; text: string }
  | { kind: 'changed'; before: string; after: string; words: WordPart[] }

/** Past this many cells a comparison is answered coarsely instead of exactly: a page is read, not waited for. */
const MAX_CELLS = 4_000_000

/** A version's top-level blocks: runs of lines between blank lines, a fenced code block kept whole. */
export function splitBlocks(markdown: string): string[] {
  const blocks: string[] = []
  let current: string[] = []
  let fence: string | null = null
  const close = () => {
    if (current.length) blocks.push(current.join('\n'))
    current = []
  }
  for (const line of markdown.replace(/\r\n?/g, '\n').split('\n')) {
    const mark = /^\s{0,3}(`{3,}|~{3,})/.exec(line)?.[1] ?? null
    if (fence) {
      current.push(line)
      if (mark && mark[0] === fence[0] && mark.length >= fence.length && line.trim() === mark) {
        fence = null
        close()
      }
      continue
    }
    if (mark) {
      close()
      fence = mark
      current.push(line)
      continue
    }
    if (line.trim() === '') close()
    else current.push(line.replace(/\s+$/, ''))
  }
  close()
  return blocks
}

/**
 * The longest run of items two lists share, in order, as pairs of indexes.
 * What both start and end with is matched first, so two versions that
 * differ in one place cost almost nothing.
 */
function common<T>(before: readonly T[], after: readonly T[]): Array<[number, number]> | null {
  let start = 0
  while (start < before.length && start < after.length && before[start] === after[start]) start += 1
  let endBefore = before.length
  let endAfter = after.length
  while (endBefore > start && endAfter > start && before[endBefore - 1] === after[endAfter - 1]) {
    endBefore -= 1
    endAfter -= 1
  }
  const rows = endBefore - start
  const columns = endAfter - start
  if (rows * columns > MAX_CELLS) return null
  const pairs: Array<[number, number]> = []
  for (let index = 0; index < start; index += 1) pairs.push([index, index])
  if (rows > 0 && columns > 0) {
    const width = columns + 1
    const lengths = new Uint32Array((rows + 1) * width)
    for (let row = rows - 1; row >= 0; row -= 1) {
      for (let column = columns - 1; column >= 0; column -= 1) {
        lengths[row * width + column] =
          before[start + row] === after[start + column]
            ? lengths[(row + 1) * width + column + 1] + 1
            : Math.max(lengths[(row + 1) * width + column], lengths[row * width + column + 1])
      }
    }
    let row = 0
    let column = 0
    while (row < rows && column < columns) {
      if (before[start + row] === after[start + column]) {
        pairs.push([start + row, start + column])
        row += 1
        column += 1
      } else if (lengths[(row + 1) * width + column] >= lengths[row * width + column + 1]) row += 1
      else column += 1
    }
  }
  for (let offset = 0; endBefore + offset < before.length; offset += 1) pairs.push([endBefore + offset, endAfter + offset])
  return pairs
}

/** Words and the spaces between them, so the parts put back together are the text. */
const wordsOf = (text: string) => text.match(/\s+|[^\s\p{L}\p{N}]|[\p{L}\p{N}]+/gu) ?? []

/** The words two texts share and the ones only one has, in reading order, neighbours of a kind joined. */
export function diffWords(before: string, after: string): WordPart[] {
  const left = wordsOf(before)
  const right = wordsOf(after)
  const pairs = common(left, right)
  if (!pairs) {
    return [
      { kind: 'removed', text: before },
      { kind: 'added', text: after },
    ]
  }
  const parts: WordPart[] = []
  const push = (kind: WordPart['kind'], text: string) => {
    if (!text) return
    const last = parts[parts.length - 1]
    if (last?.kind === kind) last.text += text
    else parts.push({ kind, text })
  }
  let a = 0
  let b = 0
  for (const [x, y] of [...pairs, [left.length, right.length] as [number, number]]) {
    push('removed', left.slice(a, x).join(''))
    push('added', right.slice(b, y).join(''))
    if (x < left.length) push('same', left[x])
    a = x + 1
    b = y + 1
  }
  return parts
}

/** How much of the shorter text's wording the two share, from 0 to 1. */
function alike(before: string, after: string): number {
  const left = new Set(before.toLowerCase().match(/[\p{L}\p{N}]+/gu) ?? [])
  const right = new Set(after.toLowerCase().match(/[\p{L}\p{N}]+/gu) ?? [])
  if (!left.size || !right.size) return 0
  let shared = 0
  for (const word of left) if (right.has(word)) shared += 1
  return shared / Math.min(left.size, right.size)
}

/** A removed block and the added one that took its place read as one changed block when half their words agree. */
const SAME_BLOCK = 0.5

/** Every block of `after` and every block only `before` had, in the order a reader meets them. */
export function diffBlocks(beforeMarkdown: string, afterMarkdown: string): BlockChange[] {
  const before = splitBlocks(beforeMarkdown)
  const after = splitBlocks(afterMarkdown)
  const pairs = common(before, after) ?? []
  const changes: BlockChange[] = []
  let a = 0
  let b = 0
  for (const [x, y] of [...pairs, [before.length, after.length] as [number, number]]) {
    const removed = before.slice(a, x)
    const added = after.slice(b, y)
    // Blocks rewritten in place pair up in order; what is left over was only taken out or only put in.
    let taken = 0
    for (const text of removed) {
      const partner = added[taken]
      if (partner !== undefined && alike(text, partner) >= SAME_BLOCK) {
        changes.push({ kind: 'changed', before: text, after: partner, words: diffWords(text, partner) })
        taken += 1
      } else changes.push({ kind: 'removed', text })
    }
    for (const text of added.slice(taken)) changes.push({ kind: 'added', text })
    if (x < before.length) changes.push({ kind: 'same', text: before[x] })
    a = x + 1
    b = y + 1
  }
  return changes
}

export type ChangeGroup = { kind: 'changes'; changes: Exclude<BlockChange, { kind: 'same' }>[] } | { kind: 'same'; count: number; first: string }

/** The changes with each stretch of untouched blocks folded into one line, so a long page shows only what moved. */
export function foldSame(changes: BlockChange[]): ChangeGroup[] {
  const groups: ChangeGroup[] = []
  for (const change of changes) {
    const last = groups[groups.length - 1]
    if (change.kind === 'same') {
      if (last?.kind === 'same') last.count += 1
      else groups.push({ kind: 'same', count: 1, first: change.text })
    } else if (last?.kind === 'changes') last.changes.push(change)
    else groups.push({ kind: 'changes', changes: [change] })
  }
  return groups
}

/** How many blocks were added, removed and changed. */
export function tally(changes: BlockChange[]) {
  const count = (kind: BlockChange['kind']) => changes.filter((change) => change.kind === kind).length
  return { added: count('added'), removed: count('removed'), changed: count('changed') }
}
