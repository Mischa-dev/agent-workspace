// Whiteboards' query keys, apart from their API so the live connection can name them
// without loading it (W1.2).

import type { LinkTargetKind } from './api'

export const whiteboardKeys = {
  all: ['whiteboards'] as const,
  list: (filters: Record<string, unknown>) => ['whiteboards', 'list', filters] as const,
  detail: (id: string) => ['whiteboards', 'detail', id] as const,
  /** The scene the canvas loads once. */
  scene: (id: string) => ['whiteboard-scene', id] as const,
  linked: (kind: LinkTargetKind, targetId: string) => ['whiteboards', 'linked', kind, targetId] as const,
  /** One frame's name and picture, as a page shows it (AWD-340). */
  frame: (id: string, frameId: string, dark: boolean) => ['whiteboards', 'frame', id, frameId, dark] as const,
  /** Who in a space can be asked about part of a board (C1.31). */
  askable: (spaceId: string) => ['whiteboards', 'askable', spaceId] as const,
}
