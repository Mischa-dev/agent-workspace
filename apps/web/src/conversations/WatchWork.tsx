import { useId, useState, type FormEvent } from 'react'
import { useQuery, useQueryClient } from '@tanstack/react-query'
import { Link } from 'react-router-dom'

import { callOp, opPrefix, opQuery } from '../api/ops'
import { useWorkspaceId } from '../app/workspace'
import { RequestReview } from '../pieces/RequestReview'
import { Avatar, Button, Dots, Icon, TextArea, actorKind, countLabel, describeError } from '../ui'
import { stopReplyRequest } from './api'
import { LiveAnswer } from './LiveAnswers'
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

/** The questions an agent asked where it is answering, for whoever may answer them. */
function ItsQuestions({ answer, onAnswered }: { answer: WorkingAnswer; onAnswered: () => void }) {
  const workspaceId = useWorkspaceId() ?? undefined
  const requests = useQuery({ ...opQuery('request_list', { limit: 50 }, { workspaceId }), refetchInterval: LOOK_AGAIN_MS })
  const own = (requests.data?.requests ?? []).filter((request) => request.raisedBy === answer.agent.id && request.conversationId === answer.conversationId)
  return own.map((request) => (
    <RequestReview
      key={request.id}
      onAnswered={onAnswered}
      summary={request}
      titleAs="h3"
    />
  ))
}

/**
 * An agent's work as it happens, watched from anywhere: what it was asked,
 * its steps, its words as they are written, what it needs from you, and a
 * way to tell it something or stop it. When it is done, its answer stays.
 */
export function WatchWork({ answer }: { answer: WorkingAnswer }) {
  const workspaceId = useWorkspaceId() ?? undefined
  const client = useQueryClient()
  const work = useQuery({
    ...opQuery('reply_work_get', { requestId: answer.requestId }, { workspaceId }),
    // Frames bring the rest; this notices the end, should no event say so.
    refetchInterval: (query) => (query.state.data && query.state.data.status !== 'claimed' ? false : 5_000),
    retry: 1,
  })
  const working = !work.data || (work.data.status === 'claimed' && work.data.generation >= answer.generation)
  const look = () => {
    void client.invalidateQueries({ queryKey: opPrefix('working_list', workspaceId) })
    void client.invalidateQueries({ queryKey: opPrefix('request_list', workspaceId) })
    void work.refetch()
  }
  return (
    <div className="aw-watch" data-part="watch-work">
      <p className="aw-watch__asked">
        <strong>{answer.asked.by}</strong> asked {answersWhere(answer)}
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
          {answer.waiting ? <ItsQuestions answer={answer} onAnswered={look} /> : null}
          {answer.mayPost ? <TellIt answer={answer} /> : null}
        </>
      ) : (
        <Finished answer={answer} messageId={work.data?.replyMessageId ?? null} steps={work.data?.stepCount ?? 0} until={work.data?.endedAt ?? null} />
      )}
    </div>
  )
}

/** What came of it: how long it took, and where the answer is. */
function Finished({ answer, messageId, steps, until }: { answer: WorkingAnswer; messageId: string | null; steps: number; until: string | null }) {
  const seconds = until ? Math.max(0, (Date.parse(until) - Date.parse(answer.startedAt)) / 1_000) : null
  return (
    <p className="aw-watch__done" role="status">
      <Icon name={messageId ? 'check' : 'circle-minus'} size={16} />
      <span>
        {messageId ? `${answer.agent.name} answered` : `${answer.agent.name} stopped without an answer`}
        {seconds !== null && Number.isFinite(seconds) ? ` after ${workedFor(seconds)}` : ''}
        {steps ? `, ${countLabel(steps, 'step')}` : ''}.
      </span>
      <Link to={answer.href}>{messageId ? 'Read the answer' : 'Open where it was asked'}</Link>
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
