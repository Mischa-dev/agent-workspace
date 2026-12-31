// An agent's answer while it is being written (AWD-350): its words, the
// steps of the work behind it, and one line saying what it is doing. The
// server sends small `reply.live` frames; this puts them together. A frame
// says where its words go, so one that was lost shows as a gap and the whole
// answer is read again (`reply_work_get`).

import { isSafeMessageText } from './messageContentModel'

export type StepState = 'running' | 'done' | 'failed'

/** One step of an agent's work. `detail` comes only with `reply_work_get`. */
export type LiveStep = {
  id: string
  title: string
  kind: string | null
  state: StepState
  at: string
  endedAt: string | null
  detail?: string | null
}

export type LiveFrame = {
  conversationId: string
  requestId: string
  agentId: string
  generation: number
  /** Words that stand at `at` (UTF-16 units) from now on, replacing what was there to the end. */
  text: { at: number; words: string } | null
  /** What it says it is doing; undefined when the frame doesn't say. */
  progress?: string
  stepCount: number | null
  steps: LiveStep[]
}

/** What this browser has heard about one request since it connected. */
export type LiveReply = {
  requestId: string
  /** Which of its claims this is: a higher one starts over. */
  generation: number
  /** The answer so far; null until its words are known from the start. */
  text: string | null
  progress: string | null
  steps: LiveStep[]
  stepCount: number
  /** What came last: words, or a step or line. */
  latest: 'words' | 'work'
  heardAt: number
}

/** By request. */
export type LiveReplies = Record<string, LiveReply>
export const NO_REPLIES: LiveReplies = {}

const MAX_STEPS = 200
const MAX_REPLIES = 40
const STATES = new Set<unknown>(['running', 'done', 'failed'])
const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i

const record = (value: unknown): Record<string, unknown> =>
  value && typeof value === 'object' && !Array.isArray(value) ? (value as Record<string, unknown>) : {}
const line = (value: unknown, most: number) => (typeof value === 'string' && value.length > 0 && isSafeMessageText(value) ? value.slice(0, most) : null)
const count = (value: unknown) => (typeof value === 'number' && Number.isSafeInteger(value) && value >= 0 ? value : null)

export function parseStep(value: unknown): LiveStep | null {
  const step = record(value)
  const id = line(step.id, 100)
  const title = line(step.title, 200)
  if (!id || !title || !STATES.has(step.state) || typeof step.at !== 'string') return null
  const detail = line(step.detail, 2_000)
  return {
    id,
    title,
    kind: line(step.kind, 40),
    state: step.state as StepState,
    at: step.at,
    endedAt: typeof step.endedAt === 'string' ? step.endedAt : null,
    ...(detail ? { detail } : {}),
  }
}

export function parseSteps(value: unknown): LiveStep[] {
  return Array.isArray(value) ? value.map(parseStep).filter((step): step is LiveStep => step !== null) : []
}

/** A `reply.live` frame, checked; null for a malformed one. */
export function parseLiveFrame(wire: Record<string, unknown>): LiveFrame | null {
  const id = (value: unknown) => (typeof value === 'string' && UUID.test(value) ? value.toLowerCase() : null)
  const conversationId = id(wire.conversationId)
  const requestId = id(wire.requestId)
  const agentId = id(wire.agentId)
  const generation = count(wire.generation)
  if (!conversationId || !requestId || !agentId || generation === null) return null
  let text: LiveFrame['text'] = null
  if (wire.text !== undefined && wire.text !== null) {
    const at = count(record(wire.text).at)
    const words = record(wire.text).words
    if (at === null || typeof words !== 'string' || !isSafeMessageText(words)) return null
    text = { at, words }
  }
  const progress = line(wire.progress, 200)
  return {
    conversationId,
    requestId,
    agentId,
    generation,
    text,
    ...(progress ? { progress } : {}),
    stepCount: count(wire.stepCount),
    steps: parseSteps(wire.steps),
  }
}

/** Steps with the changed ones put in place and the new ones added. */
export function withSteps(steps: LiveStep[], changed: readonly LiveStep[]): LiveStep[] {
  if (!changed.length) return steps
  const next = [...steps]
  for (const step of changed) {
    const index = next.findIndex((known) => known.id === step.id)
    if (index < 0) next.push(step)
    else next[index] = { ...next[index], ...step }
  }
  return next.length > MAX_STEPS ? next.slice(-MAX_STEPS) : next
}

/** What was heard, with one frame more. `gap` when words before it are missing. */
export function hear(replies: LiveReplies, frame: LiveFrame, now: number): { replies: LiveReplies; gap: boolean } {
  const known = replies[frame.requestId]
  if (known && known.generation > frame.generation) return { replies, gap: false }
  const before: LiveReply =
    known?.generation === frame.generation
      ? known
      : { requestId: frame.requestId, generation: frame.generation, text: null, progress: null, steps: [], stepCount: 0, latest: 'work', heardAt: now }
  const steps = withSteps(before.steps, frame.steps)
  const next: LiveReply = {
    ...before,
    progress: frame.progress ?? before.progress,
    steps,
    stepCount: Math.max(frame.stepCount ?? before.stepCount, steps.length),
    latest: frame.text ? 'words' : 'work',
    heardAt: now,
  }
  let gap = false
  if (frame.text) {
    const text = before.text ?? ''
    if (frame.text.at <= text.length) next.text = text.slice(0, frame.text.at) + frame.text.words
    else gap = true
  }
  return { replies: keepRecent({ ...replies, [frame.requestId]: next }), gap }
}

/** What was heard, set right by the whole answer as the server has it now. */
export function setRight(
  replies: LiveReplies,
  work: { requestId: string; generation: number; draft?: string | null; progress?: string | null; steps: LiveStep[]; stepCount: number },
  now: number,
  whenAsked?: LiveReply,
): LiveReplies {
  const known = replies[work.requestId]
  if (known && known.generation > work.generation) return replies
  // A draft read can take longer than a step. Only overlay changes heard
  // during the read. withSteps keeps unchanged steps by reference.
  const newer = whenAsked && known?.generation === work.generation && known !== whenAsked ? known : undefined
  const changed = newer?.steps.filter((step) => !whenAsked?.steps.includes(step)) ?? []
  return keepRecent({
    ...replies,
    [work.requestId]: {
      requestId: work.requestId,
      generation: work.generation,
      text: work.draft ?? '',
      progress: newer && newer.progress !== whenAsked?.progress ? newer.progress : work.progress ?? null,
      steps: withSteps(work.steps, changed),
      stepCount: Math.max(work.stepCount, newer?.stepCount ?? 0),
      latest: known?.generation === work.generation ? known.latest : 'work',
      heardAt: now,
    },
  })
}

/** The answers heard from last; older ones are over, and their messages are in. */
function keepRecent(replies: LiveReplies): LiveReplies {
  const ids = Object.keys(replies)
  if (ids.length <= MAX_REPLIES) return replies
  const next = { ...replies }
  for (const id of ids.sort((left, right) => replies[left].heardAt - replies[right].heardAt).slice(0, ids.length - MAX_REPLIES)) delete next[id]
  return next
}

/** What the timeline knows of an answer being written, for a page opened midway. */
export type AnswerSoFar = {
  generation: number
  draft: string | null
  progress: string | null
  steps: LiveStep[]
  stepCount: number
}

export type AnswerNow = {
  text: string
  /** The one line: what it is doing now. */
  doing: string | null
  steps: LiveStep[]
  stepCount: number
}

/** The answer as it stands: what the timeline had, with what was heard since. */
export function answerNow(known: AnswerSoFar, heard: LiveReply | undefined): AnswerNow {
  const live = heard && heard.generation >= known.generation ? heard : undefined
  const same = live?.generation === known.generation
  const base = live && !same ? { draft: null, progress: null, steps: [], stepCount: 0 } : known
  const steps = live ? withSteps(base.steps, live.steps) : base.steps
  const text = live?.text ?? base.draft ?? ''
  const running = [...steps].reverse().find((step) => step.state === 'running')
  const progress = live?.progress ?? base.progress
  // Once it writes with nothing else going on, the last line is old news. A
  // plain line is a step of its own that nothing says is over (`line-`).
  const busy = running && !running.id.startsWith('line-')
  const writing = Boolean(text) && !busy && (live ? live.latest === 'words' : true)
  return {
    text,
    doing: writing ? 'Writing' : (progress ?? running?.title ?? null),
    steps,
    stepCount: Math.max(live?.stepCount ?? 0, base.stepCount, steps.length),
  }
}

/** "8s", "2m", "1h 5m": how long work took. */
export function workedFor(seconds: number) {
  const whole = Math.max(0, Math.round(seconds))
  if (whole < 60) return `${Math.max(1, whole)}s`
  const minutes = Math.round(whole / 60)
  if (minutes < 60) return `${minutes}m`
  const hours = Math.floor(minutes / 60)
  return minutes % 60 ? `${hours}h ${minutes % 60}m` : `${hours}h`
}
