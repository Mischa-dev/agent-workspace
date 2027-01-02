import { useEffect, useId, useState } from 'react'

import { useLiveReply } from '../realtime/realtimeContext'
import { ActivityRow, ActorTag, Avatar, Button, Dots, Icon, actorKind, countLabel, describeError } from '../ui'
import { Markdown } from '../ui/markdown/Markdown'
import { RequestAsker, RequestCard } from '../pieces/RequestCard'
import { answerStyle, answerText } from '../pieces/requestModel'
import { titleBeside } from '../pieces/resultModel'
import { LiveSteps } from './AnswerSteps'
import { answerNow, workedFor } from './liveReplies'
import type { ConversationActor, ConversationRequest, ReplyRequest } from './types'
import './live.css'

/** How often the words shown catch up with the words written. */
const CATCH_UP_MS = 40

/**
 * Text that arrives in lumps, shown flowing: each beat shows a share of what
 * is left, so it keeps pace with any writer and is never far behind. Shown
 * at once to anyone who asked for less motion.
 */
function useFlowing(text: string) {
  // What was there when it opened is shown at once.
  const [shown, setShown] = useState(text.length)
  const calm = useState(
    () => typeof window.matchMedia !== 'function' || window.matchMedia('(prefers-reduced-motion: reduce)').matches,
  )[0]
  const behind = !calm && shown < text.length
  useEffect(() => {
    if (!behind) return
    const timer = window.setTimeout(() => {
      setShown((current) => Math.min(text.length, current + Math.max(3, Math.ceil((text.length - current) / 8))))
    }, CATCH_UP_MS)
    return () => window.clearTimeout(timer)
  }, [behind, shown, text])
  if (calm || shown >= text.length) return text
  // Never half of a character made of two units.
  const end = /[\uD800-\uDBFF]/.test(text[shown - 1] ?? '') ? shown - 1 : shown
  return text.slice(0, end)
}

/** Seconds since `from`, counted while shown. */
function useSeconds(from: string | null | undefined) {
  const [now, setNow] = useState(() => Date.now())
  useEffect(() => {
    if (!from) return
    const timer = window.setInterval(() => setNow(Date.now()), 1_000)
    return () => window.clearInterval(timer)
  }, [from])
  const start = from ? Date.parse(from) : Number.NaN
  return Number.isFinite(start) ? Math.max(0, (now - start) / 1_000) : null
}

const NOTHING_BESIDE: readonly AnswerInProgress[] = []

/** The words of an answer written beside the one its row is about. */
function WordsBeside({ request }: { request: AnswerInProgress }) {
  const heard = useLiveReply(request.id)
  const now = answerNow(
    { generation: request.generation ?? 0, draft: request.draft ?? null, progress: null, steps: [], stepCount: 0 },
    heard,
  )
  const words = useFlowing(request.because === 'joins_in' ? '' : now.text)
  return words ? <LiveWords words={words} /> : null
}

/** Not read out word by word: the finished message is announced. */
function LiveWords({ words }: { words: string }) {
  return (
    <div aria-live="off" className="aw-msg__body aw-live__words">
      <Markdown className="aw-content" source={words} />
    </div>
  )
}

/**
 * One row an agent, whatever number of messages it is answering here
 * (AWD-381): the request it last said something about leads.
 */
function byAgent(requests: readonly ReplyRequest[]) {
  const rows = new Map<string, ReplyRequest[]>()
  for (const request of requests) rows.set(request.agent.id, [...(rows.get(request.agent.id) ?? []), request])
  const told = (request: ReplyRequest) => (request.progressAt ? Date.parse(request.progressAt) : 0)
  return [...rows.values()].map((row) => row.reduce((lead, request) => (told(request) > told(lead) ? request : lead))).map((lead) => ({
    lead,
    beside: (rows.get(lead.agent.id) ?? []).filter((request) => request !== lead),
  }))
}

/** What a live answer needs to know of its request. */
export type AnswerInProgress = Pick<ReplyRequest, 'id' | 'agent' | 'generation' | 'draft' | 'progress' | 'steps' | 'stepCount' | 'claimedAt' | 'because'>

/**
 * One agent answering now: who it is, one line saying what it is doing,
 * that line's steps when opened, and its words as they are written. The
 * finished message takes its place.
 */
export function LiveAnswer({
  asks,
  beside = NOTHING_BESIDE,
  onStop,
  request,
  stepsOpen = false,
}: {
  /** It has a question open here: what it is doing is waiting. */
  asks: 'you' | 'someone' | null
  /** What else it answers here at the same time: in this row too, stopped with it. */
  beside?: readonly AnswerInProgress[]
  onStop?: (requestId: string) => Promise<unknown>
  request: AnswerInProgress
  /** Its steps show from the start, where someone came to watch. */
  stepsOpen?: boolean
}) {
  const heard = useLiveReply(request.id)
  const now = answerNow(
    {
      generation: request.generation ?? 0,
      draft: request.draft ?? null,
      progress: request.progress ?? null,
      steps: request.steps ?? [],
      stepCount: request.stepCount ?? 0,
    },
    heard,
  )
  // Nobody asked it by name, so it may still give way to someone who answers
  // first: that it is typing shows, what it is typing doesn't.
  const typing = request.because === 'joins_in' && Boolean(now.text)
  const words = useFlowing(typing ? '' : now.text)
  const seconds = useSeconds(request.claimedAt)
  const [open, setOpen] = useState(stepsOpen)
  const [stopping, setStopping] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const steps = useId()
  const { agent } = request
  const doing = asks === 'you' ? 'Needs your answer' : asks === 'someone' ? 'Waiting for an answer' : (now.doing ?? (typing ? 'Typing' : 'Working'))
  const facts = [seconds === null || seconds < 3 ? null : workedFor(seconds), now.stepCount ? countLabel(now.stepCount, 'step') : null].filter(Boolean)
  const line = (
    <>
      {asks ? <Icon name="circle-help" size={14} /> : <Dots />}
      <span className="aw-live__doing">{doing}</span>
      {facts.length ? <span className="aw-live__facts">{facts.join(' · ')}</span> : null}
    </>
  )
  return (
    <article aria-label={`${agent.displayName} is answering`} className="aw-msg aw-live" data-part="live-answer">
      <div className="aw-msg__gutter">
        <Avatar kind={actorKind(agent.kind)} name={agent.displayName} seed={agent.id} size={36} src={agent.avatarUrl} working={!asks} />
      </div>
      <div className="aw-msg__main">
        <div className="aw-msg__meta">
          <span className="aw-msg__author">{agent.displayName}</span>
          <ActorTag kind={actorKind(agent.kind)} />
        </div>
        {/* Outside the button, whose name would lose it. */}
        <span className="visually-hidden" role="status">
          {`${agent.displayName}: ${doing}`}
        </span>
        <div className="aw-live__line" data-part="live-status">
          {now.steps.length ? (
            <button aria-controls={steps} aria-expanded={open} className="aw-live__toggle" onClick={() => setOpen(!open)} type="button">
              {line}
              <Icon name={open ? 'chevron-down' : 'chevron-right'} size={14} />
            </button>
          ) : (
            <span className="aw-live__toggle">{line}</span>
          )}
          {onStop ? (
            <Button
              aria-label={`Stop ${agent.displayName}`}
              busy={stopping}
              icon="stop"
              onClick={() => {
                setStopping(true)
                setError(null)
                Promise.all([request, ...beside].map((each) => onStop(each.id)))
                  .catch((reason: unknown) => setError(`${agent.displayName} wasn’t stopped. ${describeError(reason).message}`))
                  .finally(() => setStopping(false))
              }}
              size="sm"
              variant="ghost"
            >
              Stop
            </Button>
          ) : null}
        </div>
        {error ? (
          <p className="aw-live__error" role="alert">
            {error}
          </p>
        ) : null}
        {open && now.steps.length ? (
          <div className="aw-live__steps" id={steps}>
            <LiveSteps requestId={request.id} steps={now.steps} total={now.stepCount} />
          </div>
        ) : null}
        {words ? <LiveWords words={words} /> : null}
        {beside.map((each) => (
          <WordsBeside key={each.id} request={each} />
        ))}
      </div>
    </article>
  )
}

/** A question waiting here, with who asks it. */
export function OpenQuestion({
  actor,
  onAnswered,
  request,
  said,
}: {
  actor: ConversationActor | null
  onAnswered: () => Promise<unknown>
  request: ConversationRequest
  /** Work to check: the words of the message right above, which holds it. */
  said?: string
}) {
  const name = actor?.displayName ?? 'Someone'
  return (
    <div className="aw-timeline__card aw-live__question">
      <RequestCard
        canAnswer={request.mayAnswer}
        // Right under the message that holds the work, whose it is has been said.
        heading={said === undefined ? <RequestAsker actor={{ kind: actorKind(actor?.kind ?? ''), name, seed: actor?.id ?? request.raisedBy }} kind={request.kind} /> : undefined}
        onAnswered={async () => {
          await onAnswered()
        }}
        onRefresh={onAnswered}
        request={{ ...request, title: titleBeside(request.title, said) }}
        titleAs="h3"
        variant={said === undefined ? 'card' : 'inline'}
        waitingNote="Waiting for the person asked."
      />
    </div>
  )
}

/** What became of a question, as one line where it was asked. */
export function SettledQuestion({ actors, request }: { actors: (id: string) => ConversationActor | null; request: ConversationRequest }) {
  const asker = actors(request.raisedBy)?.displayName ?? 'Someone'
  const by = request.answeredBy ? (actors(request.answeredBy)?.displayName ?? 'someone') : null
  const denied = answerStyle(request) === 'deny'
  if (request.kind === 'result' && request.status === 'answered' && answerStyle(request)) {
    return (
      <div data-part="settled-question">
        <ActivityRow actor={by ?? 'Someone'} compact createdAt={request.answeredAt ?? request.createdAt} icon={denied ? 'undo' : 'check'}>
          {denied ? 'sent back' : 'approved'} “{request.title}”
        </ActivityRow>
      </div>
    )
  }
  const became =
    request.status === 'answered' && request.answer
      ? `${answerText(request.answer)}${by ? `, by ${by}` : ''}`
      : request.status === 'expired'
        ? 'nobody answered in time'
        : request.status === 'superseded'
          ? 'asked again'
          : 'withdrawn'
  return (
    <div data-part="settled-question">
      <ActivityRow actor={asker} compact createdAt={request.answeredAt ?? request.createdAt} icon={request.status !== 'answered' ? 'circle-minus' : denied ? 'x' : 'check'}>
        {request.kind === 'result' ? 'handed in' : 'asked'} “{request.title}” · {became}
      </ActivityRow>
    </div>
  )
}

/** Everything agents are doing here now, after the messages: answers being written, then questions waiting. */
export function LiveAnswers({
  actors,
  onAnswered,
  onStop,
  questions,
  requests,
}: {
  actors: (id: string) => ConversationActor | null
  onAnswered: () => Promise<unknown>
  onStop?: (requestId: string) => Promise<unknown>
  questions: readonly ConversationRequest[]
  requests: readonly ReplyRequest[]
}) {
  return (
    <>
      {byAgent(requests).map(({ lead, beside }) => {
        const own = questions.filter((question) => question.raisedBy === lead.agent.id)
        return (
          <LiveAnswer
            asks={own.length ? (own.some((question) => question.mayAnswer) ? 'you' : 'someone') : null}
            beside={beside}
            key={lead.agent.id}
            onStop={onStop}
            request={lead}
          />
        )
      })}
      {questions.map((question) => (
        <OpenQuestion actor={actors(question.raisedBy)} key={question.id} onAnswered={onAnswered} request={question} />
      ))}
    </>
  )
}
