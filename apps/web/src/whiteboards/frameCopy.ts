// "Keep a copy here" for a whiteboard's frame shown in a page (AWD-340):
// the frame as a picture, as the board has it now, on a light ground so it
// reads in either theme.
import { callOp } from '../api/ops'
import type { EmbedCopy, EmbedParams } from '../modules/define'

export default async function frameCopy(params: EmbedParams): Promise<EmbedCopy> {
  const whiteboardId = params.id ?? ''
  const frameId = params.frame ?? ''
  const board = await callOp('whiteboard_get', { whiteboardId, elementIds: [frameId] }, { retries: 0 })
  const frame = board.elements.find((element) => element.id === frameId && (element.type === 'frame' || element.type === 'magicframe'))
  if (!frame) throw new Error(`This frame was removed from ${board.whiteboard.title}.`)
  const drawn = await callOp('whiteboard_render', { whiteboardId, elementIds: [frameId], dark: false, format: 'svg' }, { retries: 0 })
  if (!drawn.svg) throw new Error('The frame couldn’t be drawn.')
  const name = frame.name?.trim() || 'Frame'
  return { kind: 'picture', from: `${name}, ${board.whiteboard.title}`, svg: drawn.svg, width: drawn.width, height: drawn.height, name: `${name}.png` }
}
