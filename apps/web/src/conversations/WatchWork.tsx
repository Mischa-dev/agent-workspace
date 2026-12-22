import { useId, useState, type FormEvent } from 'react'
import { useQuery, useQueryClient } from '@tanstack/react-query'
import { Link } from 'react-router-dom'

import { callOp, opPrefix, opQuery } from '../api/ops'
import { queryKeys } from '../api/queryKeys'
import { useWorkspaceId } from '../app/workspace'
import { Attachments } from '../files/Attachments'
import { LinkAttachments } from '../files/LinkAttachments'
import { normalizeFiles, normalizeLinks } from '../files/model'
import { RequestReview } from '../pieces/RequestReview'
import { Avatar, Button, Dots, Icon, TextArea, actorKind, countLabel, describeError } from '../ui'
import { getConversationMessage, stopReplyRequest } from './api'
import { LiveAnswer } from './LiveAnswers'
import { MessageContent } from './MessageContent'
import { parseSteps, workedFor } from './liveReplies'
import { answersWhere, LOOK_AGAIN_MS, useDoing, type WorkingAnswer } from './working'
import type { ConversationActor } from './types'
import './watch.css'

/** Tells an agent something while it works: a message where it is answering, taken in now. */
function TellIt({ answer }: { answer: WorkingAnswer }) {
  const [text, setText] = useState('')
  const [busy, setBusy] = useState(false)
  const [note, setNote] = useState<{ tone: 'done' | 'failed'; text: string } | null>(null)
  const send = async () => {
    const words = text.trim()
    if (!words || busy) return
    setBusy(true)
    setNote(null)
    // Anywhere but a DM, naming the agent is what makes the message its own.
    const content = {
      version: 1,
      nodes: [...(answer.conversationKind === 'dm' ? [] : [{ type: 'mention' as const, actorId: answer.agent.id }]), { type: 'text' as const, text: answer.conversationKind === 'dm' ? words : ` ${words}` }],
    }
    try {
      if (answer.task && answer.conversationKind === 'comments') await callOp('task_comment_create', { taskId: answer.task.id, content })
      else await callOp('message_send', { conversationId: answer.conversationId, content, whileWorking: 'steer' })
      setText('')
      setNote({ tone: 'done', text: `Sent to ${answer.agent.name}.` })
    } catch (reason) {
      setNote({ tone: 'failed', text: `That wasn’t sent. ${describeError(reason).message}` })
    } finally {
      setBusy(false)
    }
  }
  return (
    <form
      className="aw-watch__tell"
      onSubmit={(event: FormEvent) => {
        event.preventDefault()
        void send()
      }}
    >
      <TextArea
        label={`Tell ${answer.agent.name} something`}
        maxLength={4000}
        onChange={(event) => setText(event.target.value)}
        onKeyDown={(event) => {
          // Enter sends, Shift+Enter starts a new line, as in the composer.
          if (event.key === 'Enter' && !event.shiftKey && !event.nativeEvent.isComposing) {
            event.preventDefault()
            void send()
          }
        }}
        placeholder="It takes this in while it works"
        readOnly={busy}
        rows={1}
        value={text}
      />
      <Button busy={busy} disabled={!text.trim()} icon="send" type="submit" variant="secondary">
        Send
      </Button>
      <p className={note?.tone === 'failed' ? 'aw-watch__note is-failed' : 'aw-watch__note'} role="status">
        {note?.text}
      </p>
    </form>
  )
}

/** What an agent asked, or handed in, where it is answering, for whoever may answer it. */
function useItsRequests(answer: WorkingAnswer, enabled: boolean) {
  const workspaceId = useWorkspaceId() ?? undefined
  const requests = useQuery({ ...opQuery('request_list', { limit: 50 }, { workspaceId }), enabled, refetchInterval: LOOK_AGAIN_MS })
  return (requests.data?.requests ?? []).filter((request) => request.raisedBy === answer.agent.id && request.conversationId === answer.conversationId)
}

/**
 * An agent's work as it happens, watched from anywhere: what it was asked,
 * its steps, its words as they are written, what it needs from you, and a
 * way to tell it something or stop it. When it is done, its answer stays.
 * `opens` is off where a button to the conversation stands beside it.
 */
export function WatchWork({ answer, opens = true }: { answer: WorkingAnswer; opens?: boolean }) {
  const workspaceId = useWorkspaceId() ?? undefined
  const client = useQueryClient()
  const work = useQuery({
    ...opQuery('reply_work_get', { requestId: answer.requestId }, { workspaceId }),
    // Frames bring the rest; this notices the end, should no event say so.
    refetchInterval: (query) => (query.state.data && query.state.data.status !== 'claimed' ? false : 5_000),
    retry: 1,
  })
  const working = !work.data || (work.data.status === 'claimed' && work.data.generation >= answer.generation)
  const replied = work.data?.replyMessageId ?? null
  const requests = useItsRequests(answer, answer.waiting || !working)
  // While it works, its questions; once it is done, the work it handed in with the answer.
  const cards = requests.filter((request) => (working ? request.kind !== 'result' : replied !== null && request.messageId === replied))
  const look = () => {
    void client.invalidateQueries({ queryKey: opPrefix('working_list', workspaceId) })
    void client.invalidateQueries({ queryKey: opPrefix('request_list', workspaceId) })
    void work.refetch()
  }
  return (
    <div className="aw-watch" data-part="watch-work">
      <p className="aw-watch__asked">
        <strong>{answer.asked.by}</strong> asked
        <q>{answer.asked.text}</q>
      </p>
      {work.isError && !work.data ? (
        <p className="aw-watch__note" role="status">
          This work isn’t here any more. <Link to={answer.href}>Open where it was asked</Link>
        </p>
      ) : working ? (
        <>
          <LiveAnswer
            asks={answer.waiting ? 'someone' : null}
            onStop={
              answer.mayPost
                ? async (requestId) => {
                    await stopReplyRequest(requestId)
                    look()
                  }
                : undefined
            }
            request={{
              id: answer.requestId,
              agent: { id: answer.agent.id, displayName: answer.agent.name, handle: answer.agent.handle, kind: answer.agent.kind as ConversationActor['kind'], avatarUrl: null },
              generation: work.data?.generation ?? answer.generation,
              draft: work.data?.draft ?? null,
              progress: work.data?.progress ?? answer.progress ?? null,
              steps: parseSteps(work.data?.steps),
              stepCount: work.data?.stepCount ?? answer.stepCount,
              claimedAt: answer.startedAt,
            }}
            stepsOpen
          />
          {cards.map((request) => (
            <RequestReview key={request.id} onAnswered={look} summary={request} titleAs="h3" />
          ))}
          {answer.mayPost ? <TellIt answer={answer} /> : null}
        </>
      ) : (
        <>
          <Finished answer={answer} opens={opens} messageId={replied} steps={work.data?.stepCount ?? 0} until={work.data?.endedAt ?? null} />
          {cards.length
            ? cards.map((request) => <RequestReview key={request.id} onAnswered={look} summary={request} titleAs="h3" />)
            : replied && <TheAnswer conversationId={answer.conversationId} messageId={replied} />}
        </>
      )}
    </div>
  )
}

/** The finished answer, read right here. */
function TheAnswer({ conversationId, messageId }: { conversationId: string; messageId: string }) {
  const answer = useQuery({ queryKey: queryKeys.finishedAnswer(conversationId, messageId), queryFn: () => getConversationMessage(conversationId, messageId), retry: false })
  const message = answer.data?.message
  // Where it can't be read here, the link above leads to it.
  if (!message || message.removed) return null
  return (
    <div className="aw-watch__answer">
      <MessageContent
        actors={message.mentionedActors ?? []}
        content={message.content}
        fallbackPlainText={message.plainText}
        workItems={message.referencedWorkItems ?? []}
      />
      <Attachments files={normalizeFiles(message.attachments)} />
      <LinkAttachments links={normalizeLinks(message.links)} />
    </div>
  )
}

/** What came of it: how long it took, and where the answer is. */
function Finished({ answer, messageId, opens, steps, until }: { answer: WorkingAnswer; opens: boolean; messageId: string | null; steps: number; until: string | null }) {
  const seconds = until ? Math.max(0, (Date.parse(until) - Date.parse(answer.startedAt)) / 1_000) : null
  return (
    <p className="aw-watch__done" role="status">
      <Icon name={messageId ? 'check' : 'circle-minus'} size={16} />
      <span>
        {messageId ? `${answer.agent.name} answered` : `${answer.agent.name} stopped without an answer`}
        {seconds !== null && Number.isFinite(seconds) ? ` after ${workedFor(seconds)}` : ''}
        {steps ? `, ${countLabel(steps, 'step')}` : ''}.
      </span>
      {opens ? <Link to={answer.href}>{messageId ? 'Open the answer' : 'Open where it was asked'}</Link> : null}
    </p>
  )
}

/**
 * One agent at work, as a line that opens into its live view. The place it
 * works stays one press away.
 */
export function WorkingRow({ answer, open, onToggle, where = true }: { answer: WorkingAnswer; open: boolean; onToggle: () => void; where?: boolean }) {
  const doing = useDoing(answer)
  const id = useId()
  return (
    <div className={open ? 'aw-working is-open' : 'aw-working'} data-part="working-row">
      <div className="aw-working__line">
        <button aria-controls={id} aria-expanded={open} aria-label={`${[answer.agent.name, where ? answersWhere(answer) : ''].filter(Boolean).join(' ')}: ${doing}`} className="aw-working__toggle" onClick={onToggle} type="button">
          <Avatar kind={actorKind(answer.agent.kind)} name={answer.agent.name} seed={answer.agent.id} size={28} working={!answer.waiting} />
          <span className="aw-working__words">
            <span className="aw-working__who">
              <strong>{answer.agent.name}</strong>
              {where ? <span> {answersWhere(answer)}</span> : null}
            </span>
            <span className={answer.waiting ? 'aw-working__doing is-waiting' : 'aw-working__doing'}>
              {answer.waiting ? <Icon name="circle-help" size={14} /> : <Dots />}
              {doing}
            </span>
          </span>
          <Icon name={open ? 'chevron-down' : 'chevron-right'} size={16} />
        </button>
        <Link aria-label={`Open where ${answer.agent.name} is answering`} className="aw-working__open" to={answer.href}>
          Open
        </Link>
      </div>
      {open ? (
        <div className="aw-working__watch" id={id}>
          <WatchWork answer={answer} />
        </div>
      ) : null}
    </div>
  )
}

/**
 * Agents answering now, each opening in place. One being watched stays when
 * it finishes, showing what came of it, until it is closed.
 */
export function WorkingRows({ answers, where }: { answers: readonly WorkingAnswer[]; where?: boolean }) {
  const [watched, setWatched] = useState<WorkingAnswer | null>(null)
  const listed = watched && !answers.some((answer) => answer.requestId === watched.requestId) ? [watched, ...answers] : answers
  return listed.map((answer) => (
    <WorkingRow
      answer={answer}
      key={answer.requestId}
      onToggle={() => setWatched(watched?.requestId === answer.requestId ? null : answer)}
      open={watched?.requestId === answer.requestId}
      where={where}
    />
  ))
}
