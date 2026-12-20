/**
 * A board's frames (AWD-340): the named areas people jump to, link to and
 * present one after another. A frame is the engine's own element; this only
 * reads them.
 */

import { whiteboardPath } from './api'

/** A frame's address: the board's, with the frame it opens on. */
export function frameHref(whiteboardId: string, frameId: string) {
  return `${whiteboardPath(whiteboardId)}?frame=${encodeURIComponent(frameId)}`
}

/** One frame, as the panel and the presentation name it. */
export type BoardFrame = { id: string; name: string; x: number; y: number; width: number; height: number }

type FrameLike = { id: string; type: string; x: number; y: number; width: number; height: number; isDeleted?: boolean; name?: string | null }

/**
 * The live frames in reading order: top to bottom, then left to right, the
 * order the server reads a board's notes in. Frames whose tops are within a
 * third of the shorter one's height count as one row, so a row of frames
 * drawn by hand still reads left to right.
 */
export function framesOf(elements: readonly FrameLike[]): BoardFrame[] {
  const frames = elements
    .filter((element) => !element.isDeleted && (element.type === 'frame' || element.type === 'magicframe'))
    .map((frame) => ({ id: frame.id, name: frame.name?.trim() ?? '', x: frame.x, y: frame.y, width: frame.width, height: frame.height }))
    .sort((a, b) => a.y - b.y || a.x - b.x)
  const rows: BoardFrame[][] = []
  for (const frame of frames) {
    const row = rows[rows.length - 1]
    const first = row?.[0]
    if (first && frame.y - first.y <= Math.min(first.height, frame.height) / 3) row.push(frame)
    else rows.push([frame])
  }
  let unnamed = 0
  return rows
    .flatMap((row) => row.sort((a, b) => a.x - b.x))
    .map((frame) => {
      if (frame.name) return frame
      unnamed += 1
      return { ...frame, name: unnamed === 1 ? 'Frame' : `Frame ${unnamed}` }
    })
}

/** Whether two frame lists would draw the same panel. */
export function sameFrames(a: readonly BoardFrame[], b: readonly BoardFrame[]) {
  return (
    a.length === b.length &&
    a.every((frame, index) => {
      const other = b[index]
      return frame.id === other.id && frame.name === other.name && frame.x === other.x && frame.y === other.y && frame.width === other.width && frame.height === other.height
    })
  )
}

/** The frame before or after this one, staying on the first and the last. */
export function stepFrame(frames: readonly BoardFrame[], current: string | null, by: 1 | -1): BoardFrame | null {
  if (!frames.length) return null
  const index = frames.findIndex((frame) => frame.id === current)
  if (index < 0) return by > 0 ? frames[0] : frames[frames.length - 1]
  return frames[Math.min(frames.length - 1, Math.max(0, index + by))]
}
