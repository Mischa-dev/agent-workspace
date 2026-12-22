import type { LiveHandler } from '../modules/define'
import { isOpKey } from '../realtime/liveDocuments'

/**
 * A board's voting or timer changed (AWD-340): every open copy of that
 * board reads them again, as itself, so each person sees their own votes
 * and the same countdown. The event names the board and nothing voted for.
 */
const facilitationChanged: LiveHandler = (queryClient, event) => {
  const whiteboardId = event.payload.whiteboardId ?? event.payload.whiteboard_id
  if (typeof whiteboardId !== 'string' || !whiteboardId) return
  void queryClient.invalidateQueries({
    predicate: (query) =>
      isOpKey(query.queryKey, 'whiteboard_facilitation_get') && (query.queryKey[3] as { whiteboardId?: unknown } | undefined)?.whiteboardId === whiteboardId,
  })
}

export default facilitationChanged
