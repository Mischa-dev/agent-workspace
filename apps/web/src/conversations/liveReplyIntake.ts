import { callOp } from '../api/ops'
import type { LiveStore } from '../realtime/liveStore'
import { hear, parseLiveFrame, parseSteps, setRight, type LiveFrame } from './liveReplies'

/** An answer with words missing is read again at most this often. */
const REREAD_MS = 1_000
/** How many frames wait for the next painted frame. */
const MAX_WAITING = 200

export type LiveReplyIntake = {
  /** A `reply.live` frame as it came; a malformed one is dropped. */
  hear: (wire: Record<string, unknown>) => void
  /** The connection was lost: what was missed isn't sent again, and the timeline has the answers so far. */
  reset: () => void
}

/**
 * Takes in agents' answers as they are written. Frames go in together, once a
 * painted frame. When words before one are missing (this browser came late,
 * or lost a frame) the whole answer is read again.
 *
 * Loaded with the first such frame, so a page where no agent is answering
 * doesn't pay for it.
 */
export function liveReplyIntake(live: LiveStore): LiveReplyIntake {
  let painting: number | undefined
  // What a read brings after a reset belongs to the connection before it.
  let since = 0
  const waiting: LiveFrame[] = []
  const reading = new Set<string>()

  const readWhole = (requestId: string) => {
    if (reading.has(requestId)) return
    reading.add(requestId)
    const mine = since
    callOp('reply_work_get', { requestId }, { retries: 0 })
      .then((work) => {
        if (mine !== since || work.status !== 'claimed') return
        live.update((state) => ({ ...state, replies: setRight(state.replies, { ...work, steps: parseSteps(work.steps) }, Date.now()) }))
      })
      // The next frame asks again; the finished answer comes as a message.
      .catch(() => undefined)
      .finally(() => window.setTimeout(() => reading.delete(requestId), REREAD_MS))
  }

  const stopPainting = () => {
    if (painting !== undefined) window.cancelAnimationFrame(painting)
    painting = undefined
  }

  const takeIn = () => {
    stopPainting()
    const frames = waiting.splice(0)
    const gaps = new Set<string>()
    live.update((state) => {
      let replies = state.replies
      for (const frame of frames) {
        const heard = hear(replies, frame, Date.now())
        replies = heard.replies
        if (heard.gap) gaps.add(frame.requestId)
        // Only words can close a gap in the words; a step or a line leaves it open.
        else if (frame.text) gaps.delete(frame.requestId)
      }
      return replies === state.replies ? state : { ...state, replies }
    })
    for (const requestId of gaps) readWhole(requestId)
  }

  return {
    hear(wire) {
      const frame = parseLiveFrame(wire)
      if (!frame) return
      waiting.push(frame)
      // A page in the background paints nothing: take them in anyway.
      if (waiting.length >= MAX_WAITING) takeIn()
      else painting ??= window.requestAnimationFrame(takeIn)
    },
    reset() {
      since += 1
      waiting.length = 0
      stopPainting()
      live.update((state) => (Object.keys(state.replies).length ? { ...state, replies: {} } : state))
    },
  }
}
