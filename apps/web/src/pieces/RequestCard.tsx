import { useEffect, useLayoutEffect, useRef, useState, type ReactNode } from 'react'

import { callOp, newRequestId } from '../api/ops'
import type { RequestRespondOutput } from '../api/generated/operations'
import { toastError } from '../app/toastError'
import { Avatar, Banner, Button, Decision, StatusChip, TextArea, eventLabel, type ActorKind } from '../ui'
import { Markdown } from '../ui/markdown'
import { keepReplyInView } from '../ui/keepReplyInView'
import { useTextareaHeight } from '../ui/useTextareaHeight'
import type { HandedIn } from './resultModel'
import { ResultChanges, ResultPreview } from './ResultWork'
import { requestChanged, settledText, type RequestAnswer, type RequestCardData } from './requestModel'
import './request.css'

export type { RequestAnswer, RequestCardData } from './requestModel'

/** Who asked, where the request is shown apart from its original message. */
export function RequestAsker({ actor, kind }: { actor: { name: string; seed: string; kind: ActorKind }; kind: string }) {
  return (
    <span className="aw-request__asker">
      <Avatar kind={actor.kind} name={actor.name} seed={actor.seed} size={24} />
      <span>{actor.name} · {eventLabel(kind)}</span>
    </span>
  )
}

const isApprove = (option: { id: string; style?: string | null }) => (option.style ?? option.id) === 'approve'
const isDeny = (option: { id: string; style?: string | null }) => (option.style ?? option.id) === 'deny'

type RequestProps<Receipt extends RequestCardData> = {
  request: RequestCardData
  heading?: ReactNode
  titleAs?: 'h2' | 'h3' | 'h4'
  canAnswer: boolean
  onAnswered?: (request: Receipt) => void | Promise<void>
  onRefresh?: () => Promise<unknown>
  /** `card` stands on its own (a thread, a run); `inline` sits inside something that already frames it (an inbox item). */
  variant?: 'card' | 'inline'
  waitingNote?: string
  /** Work to check, where the message that holds it isn't on screen. */
  work?: HandedIn | null
}

/**
 * A request for an answer (W1.24): pick one of its answers or type your own.
 * One piece for the inbox, a thread, a run's page and a task. It answers
 * through `request_respond` with one request id per answer (a retry is
 * answered once), then `onAnswered` hears the request as it is now. Once
 * settled it says what became of it; an answer is final.
 *
 * `heading` names who asks (an agent's name and mark); `canAnswer` is false
 * for someone the request doesn't ask, who sees it waiting.
 */
export function RequestCard(props: RequestProps<RequestRespondOutput>) {
  return (
    <RequestView
      {...props}
      respond={(answer, requestId) => callOp('request_respond', { requestId: props.request.id, ...answer }, { requestId })}
    />
  )
}

/** The pieces gallery supplies its own answer so a sample can never make a real request. */
export function RequestView<Receipt extends RequestCardData>({
  request: source,
  respond,
  heading,
  titleAs,
  canAnswer,
  onAnswered,
  onRefresh,
  variant = 'card',
  waitingNote = 'Waiting for a reply from the person or agent asked.',
  work,
}: RequestProps<Receipt> & {
  respond: (answer: RequestAnswer, requestId: string) => Promise<Receipt>
}) {
  const [text, setText] = useState('')
  const [busy, setBusy] = useState<string | null>(null)
  const [receipt, setReceipt] = useState<Receipt | null>(null)
  const request = source.status === 'open' && receipt?.id === source.id ? receipt : source
  const form = useRef<HTMLFormElement>(null)
  const confirmation = useRef<HTMLDivElement>(null)
  const sender = useRef<HTMLElement | null>(null)
  // One request id per answer, kept across a retry of the same answer.
  const pending = useRef<{ signature: string; id: string } | null>(null)
  const open = request.status === 'open'
  const result = request.kind === 'result'
  const question = request.kind !== 'approval' && !result
  const typed = text.trim()
  // With answers offered, writing your own is one press away.
  const [writing, setWriting] = useState(false)
  const reply = useRef<HTMLDivElement>(null)
  const input = useRef<HTMLTextAreaElement>(null)
  const mayWrite = open && canAnswer && (request.allowText || !request.options.length)
  // Work sent back without a word can't be put right: the words come first.
  const sendsBack = result && request.allowText ? request.options.find(isDeny) : undefined
  const allowsText = mayWrite && (writing || Boolean(text) || !request.options.length)
  const write = () => {
    setWriting(true)
    window.requestAnimationFrame(() => input.current?.focus())
  }
  useTextareaHeight(input, allowsText ? text : null)
  useEffect(() => keepReplyInView(input.current, reply.current), [allowsText])

  useLayoutEffect(() => {
    if (!sender.current || (busy && open)) return
    // Disabling the button can leave focus on the document. Respect a
    // reader who has already moved on while the request was in flight.
    if (document.activeElement === document.body || document.activeElement === sender.current) {
      const target = open ? sender.current : confirmation.current
      target?.focus()
    }
    sender.current = null
  }, [busy, open])

  const send = async (key: string, answer: RequestAnswer) => {
    if (busy || !open || !canAnswer) return
    const signature = JSON.stringify([request.id, answer.optionId, answer.text])
    if (pending.current?.signature !== signature) pending.current = { signature, id: newRequestId() }
    const active = document.activeElement
    sender.current = active instanceof HTMLElement && form.current?.contains(active) ? active : null
    setBusy(key)
    let answered: Receipt
    try {
      answered = await respond(answer, pending.current.id)
    } catch (reason) {
      toastError('Your answer wasn’t sent', reason)
      if (requestChanged(reason)) {
        await onRefresh?.().catch((error: unknown) => toastError('This request didn’t refresh', error))
      }
      return
    } finally {
      setBusy(null)
    }
    pending.current = null
    setText('')
    setReceipt(answered)
    try {
      await onAnswered?.(answered)
    } catch (error) {
      toastError('Your answer was sent, but this view didn’t refresh', error)
    }
  }

  const body = open ? (
    canAnswer ? (
      <form
        className="aw-request__form"
        data-part="request-form"
        onSubmit={(event) => {
          event.preventDefault()
          if (typed) void send('text', sendsBack ? { optionId: sendsBack.id, text: typed } : { text: typed })
        }}
        ref={form}
      >
        {request.options.length && !(sendsBack && allowsText) ? (
          <div aria-label={question ? 'Suggested answers' : 'Answers'} className="aw-request__options" data-part="request-options" role="group">
            {/* An offered answer is an answer: it sends straight away, with any words typed. */}
            {request.options.map((option, index) => (
              <Button
                busy={busy === `option:${option.id}`}
                data-request-approve={isApprove(option) || undefined}
                disabled={busy !== null}
                key={option.id}
                onClick={() => {
                  if (option === sendsBack) write()
                  else void send(`option:${option.id}`, typed ? { optionId: option.id, text: typed } : { optionId: option.id })
                }}
                type="button"
                variant={option === sendsBack ? 'secondary' : isDeny(option) ? 'danger' : isApprove(option) || index === 0 ? 'primary' : 'secondary'}
              >
                {option.label}
              </Button>
            ))}
            {mayWrite && !allowsText && !sendsBack ? (
              <Button
                disabled={busy !== null}
                onClick={write}
                type="button"
                variant="ghost"
              >
                {question ? 'Something else…' : 'Add a note…'}
              </Button>
            ) : null}
          </div>
        ) : null}
        {allowsText ? (
          <div className="aw-request__reply" ref={reply}>
            <TextArea
              disabled={busy !== null}
              hint={request.options.length && !sendsBack ? 'Choosing an answer sends your note too.' : undefined}
              label={sendsBack ? 'What should change?' : request.options.length ? 'Or answer in your own words' : 'Your answer'}
              maxLength={4000}
              onChange={(event) => setText(event.target.value)}
              onKeyDown={(event) => {
                if (event.key === 'Enter' && (event.metaKey || event.ctrlKey) && typed && !event.nativeEvent.isComposing && !event.repeat) {
                  event.preventDefault()
                  form.current?.requestSubmit()
                }
              }}
              ref={input}
              rows={request.options.length ? 1 : 3}
              value={text}
            />
            {sendsBack ? (
              <div className="aw-request__options aw-request__sendback">
                <Button busy={busy === 'text'} disabled={busy !== null || !typed} type="submit" variant="primary">
                  {sendsBack.label}
                </Button>
                <Button
                  disabled={busy !== null}
                  onClick={() => {
                    setWriting(false)
                    setText('')
                  }}
                  type="button"
                  variant="ghost"
                >
                  Cancel
                </Button>
              </div>
            ) : (
              <Button busy={busy === 'text'} disabled={busy !== null || !typed} icon="send" type="submit" variant={request.options.length ? 'secondary' : 'primary'}>
                Send
              </Button>
            )}
          </div>
        ) : null}
      </form>
    ) : (
      <p className="aw-request__note">{waitingNote}</p>
    )
  ) : (
    <Banner ref={confirmation} tabIndex={-1} tone={request.status === 'answered' ? 'success' : 'info'}>
      {settledText(request)}
    </Banner>
  )

  return (
    <Decision
      aria-busy={busy !== null}
      attention={open && canAnswer}
      className={result ? 'aw-request aw-result' : 'aw-request'}
      context={heading}
      data-part="request-card"
      data-status={request.status}
      status={
        variant === 'card' && open && canAnswer ? (
          <StatusChip icon={result ? 'checklist' : question ? 'circle-help' : 'shield-check'} tone="warning">
            {result ? 'Ready to check' : 'Needs you'}
          </StatusChip>
        ) : null
      }
      title={request.title}
      titleAs={titleAs}
    >
      {result ? <ResultChanges changes={request.changes ?? []} /> : null}
      {work ? <ResultPreview title={request.title} work={work} /> : null}
      {request.detail && request.detail !== request.title ? <Markdown className="aw-request__detail" source={request.detail} /> : null}
      {body}
    </Decision>
  )
}
