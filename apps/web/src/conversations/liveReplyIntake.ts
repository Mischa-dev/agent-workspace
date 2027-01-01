import { callOp } from '../api/ops'
import type { LiveStore } from '../realtime/liveStore'
import { hear, parseLiveFrame, parseSteps, setRight, type LiveFrame } from './liveReplies'

/** An answer with words missing is read again at most this often. */
const REREAD_MS = 1_000
/** How many frames wait for the next painted frame. */
const MAX_WAITING = 200

type Repair = { controller: AbortController; again: boolean; timer?: number }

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
  const waiting: LiveFrame[] = []
  const reading = new Map<string, Repair>()

  const readWhole = (requestId: string) => {
    const pending = reading.get(requestId)
    if (pending) {
      // Another gap while reading or cooling down may be the last frame.
      // Remember one read for it even if the writer goes quiet.
      pending.again = true
      return
    }
    const repair: Repair = { controller: new AbortController(), again: false }
    reading.set(requestId, repair)
    const { signal } = repair.controller
    const whenAsked = live.get().replies[requestId]
    callOp('reply_work_get', { requestId }, { retries: 0, signal })
      .then((work) => {
        if (signal.aborted || work.status !== 'claimed') return
        const answer = { ...work, steps: parseSteps(work.steps) }
        live.update((state) => ({ ...state, replies: setRight(state.replies, answer, Date.now(), whenAsked) }))
      })
      // The next gap asks again. The finished answer comes as a message.
      .catch(() => undefined)
      .finally(() => {
        if (reading.get(requestId) !== repair) return
        repair.timer = window.setTimeout(() => {
          reading.delete(requestId)
          if (repair.again) readWhole(requestId)
        }, REREAD_MS)
      })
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
        if (heard.replies === replies) continue // A late frame from a previous claim.
        replies = heard.replies
        if (heard.gap) gaps.add(frame.requestId)
        else if (frame.text) {
          // These words fill the gap. A slower read must not put the old
          // draft back. A step or a status line leaves the gap open.
          gaps.delete(frame.requestId)
          const pending = reading.get(frame.requestId)
          if (pending) {
            pending.again = false
            pending.controller.abort()
          }
        }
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
      for (const pending of reading.values()) {
        pending.controller.abort()
        window.clearTimeout(pending.timer)
      }
      reading.clear()
      waiting.length = 0
      stopPainting()
      live.update((state) => (Object.keys(state.replies).length ? { ...state, replies: {} } : state))
    },
  }
}
