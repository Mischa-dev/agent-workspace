import type { SheetChange } from './api'

/**
 * A change as it is sent after this screen's earlier writes have landed.
 *
 * A change says which revision it was made against (`ifRevision`), and the
 * server refuses it when a cell it writes changed since. A write of this
 * screen's own that landed meanwhile would trip that, so the baseline moves
 * up over it:
 *
 * - one cell moves to the revision of this screen's last write to it;
 * - a block has one baseline for all its cells. It moves only when every
 *   revision between the old baseline and the new one was this screen's
 *   own. A revision someone else made in between may have changed a cell of
 *   the block this screen hasn't read yet, and a baseline past it would
 *   write over their change unseen: the block then goes as it was made, and
 *   the server answers that someone changed it first.
 *
 * `seenAt` is the newest revision this screen knows for a cell (read or
 * written); `mine` holds the revisions this screen's writes made.
 */
export function rebased(change: SheetChange, seenAt: (tab: string, row: number, column: number) => number, mine: ReadonlySet<number>): SheetChange {
  if (change.type === 'block' && change.ifRevision !== undefined) {
    let newest = change.ifRevision
    for (let rowOffset = 0; rowOffset < change.rows.length; rowOffset += 1) {
      for (let columnOffset = 0; columnOffset < change.rows[rowOffset].length; columnOffset += 1) {
        const seen = seenAt(change.tab, change.row + rowOffset, change.column + columnOffset)
        if (seen > change.ifRevision && !mine.has(seen)) return change
        newest = Math.max(newest, seen)
      }
    }
    for (let revision = change.ifRevision + 1; revision < newest; revision += 1) {
      if (!mine.has(revision)) return change
    }
    return newest === change.ifRevision ? change : { ...change, ifRevision: newest }
  }
  if (change.type !== 'cell' || change.ifRevision === undefined) return change
  const seen = seenAt(change.tab, change.row, change.column)
  return seen > change.ifRevision && mine.has(seen) ? { ...change, ifRevision: seen } : change
}
