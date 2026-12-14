import type { DropTarget } from '../ui/useBoardDrag'

/** Search in reading order without wrapping. Browsing can skip empty
 * columns, while moving a card skips places it cannot be dropped. */
export function boardNeighbor<T extends { key: string }>(
  entries: readonly T[],
  current: string,
  key: string,
  accepts: (entry: T) => boolean = () => true,
): T | undefined {
  const start = entries.findIndex((entry) => entry.key === current)
  if (start < 0) return
  const step = key === 'ArrowUp' || key === 'ArrowLeft' ? -1 : 1
  for (let index = start + step; entries[index]; index += step) {
    if (accepts(entries[index])) return entries[index]
  }
}

/** A carried card takes an insertion slot, including after the last card.
 * The count excludes the card itself. Cross a lane at its top or bottom. */
export function boardDropStep<C extends { key: string }>(
  target: DropTarget,
  key: string,
  columns: readonly C[],
  lanes: readonly { key: string }[],
  acceptsColumn: (column: C) => boolean,
  acceptsLane: (laneKey: string) => boolean,
  count: (column: C, laneKey: string) => number,
): DropTarget | undefined {
  if (key === 'ArrowLeft' || key === 'ArrowRight') {
    const next = boardNeighbor(columns, target.columnKey, key, acceptsColumn)
    if (!next) return
    return { ...target, columnKey: next.key, index: Math.min(target.index, count(next, target.laneKey)) }
  }
  const column = columns.find((entry) => entry.key === target.columnKey)
  if (!column || (key !== 'ArrowUp' && key !== 'ArrowDown')) return
  const index = target.index + (key === 'ArrowDown' ? 1 : -1)
  if (index >= 0 && index <= count(column, target.laneKey)) return { ...target, index }
  const lane = boardNeighbor(lanes, target.laneKey, key, (entry) => acceptsLane(entry.key))
  if (lane) return { ...target, laneKey: lane.key, index: index < 0 ? count(column, lane.key) : 0 }
}
