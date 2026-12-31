import { useMemo, useState, type ReactNode } from 'react'

import { isConnectionError } from '../app/localDrafts'
import { SegmentedControl } from '../ui'
import { stopReplyRequest } from './api'
import type { ComposerSubmission } from './composerModel'
import { LiveAnswers, OpenQuestion, SettledQuestion } from './LiveAnswers'
import { answeringHere, groupReplyRequests, interimWork } from './replyStatusModel'
import type { ConversationActor, ConversationRequest, ConversationTimelineEntry, ConversationTimelinePage, HeardAgent, ReplyRequest, WhileWorking } from './types'
import './live.css'

/** A line that stands among the messages, by when it happened. */
export type TimelineNote = { id: string; at: string; node: ReactNode }

const NO_REQUESTS: ReplyRequest[] = []
const NOBODY: HeardAgent[] = []
const NO_QUESTIONS: ConversationRequest[] = []

type Mode = WhileWorking | 'stop'

const later = (one: string, other: string | undefined) => (other && Date.parse(other) > Date.parse(one) ? other : one)

/**
 * Everything a conversation shows of the agents in it (AWD-350), the same
 * in a DM, a group, a channel and a thread: answers as they are written,
 * questions with their answers as buttons, one status an agent, and how a
 * message sent while one works reaches it.
 */
export function useAgentTalk({
  canPost,
  conversationId,
  entries,
  openThreadId,
  page,
  refetch,
  send,
  showsAnswers,
  showsModes,
  showsSeen,
  stops = true,
}: {
  canPost: boolean
  conversationId: string
  entries: readonly ConversationTimelineEntry[]
  /** The thread open beside this channel already shows its own live answers. */
  openThreadId?: string | null
  page: Pick<ConversationTimelinePage, 'replyRequests' | 'requests' | 'heard'> | null | undefined
  refetch: () => Promise<unknown>
  send: (submission: ComposerSubmission, source?: 'queue') => Promise<void>
  /** Layout part `talk.live_answers`. */
  showsAnswers: boolean
  /** Layout part `talk.while_working`. */
  showsModes: boolean
  /** Layout part `talk.seen_by`. */
  showsSeen: boolean
  /** Off where one Stop ends the whole round (a casual group). */
  stops?: boolean
}) {
  const [chosen, setChosen] = useState<{ conversationId: string; mode: Mode } | null>(null)
  const replyRequests = page?.replyRequests ?? NO_REQUESTS
  const requests = page?.requests ?? NO_QUESTIONS

  const actors = useMemo(() => {
    const known = new Map<string, ConversationActor>()
    for (const request of requests) for (const actor of [request.raiser, request.answerer]) if (actor) known.set(actor.id, actor)
    for (const request of replyRequests) known.set(request.agent.id, request.agent)
    for (const entry of entries) if (entry.message) known.set(entry.message.author.id, entry.message.author)
    return (id: string) => known.get(id) ?? null
  }, [entries, replyRequests, requests])

  const working = useMemo(() => replyRequests.filter((request) => answeringHere(request, conversationId)), [conversationId, replyRequests])
  const requestsByMessage = useMemo(() => {
    if (!showsAnswers) return groupReplyRequests(replyRequests)
    // Keep the summary and Stop under the original message only while
    // the live answer isn't already on screen here or in its open thread.
    return groupReplyRequests(replyRequests.filter((request) =>
      !answeringHere(request, conversationId) && !(openThreadId && answeringHere(request, openThreadId)),
    ))
  }, [conversationId, openThreadId, replyRequests, showsAnswers])
  const heard = page?.heard ?? NOBODY
  // Only the latest message says who heard it, and only while nobody answered.
  const seen = useMemo(() => {
    const latest = entries.filter((entry) => entry.message && !entry.message.removed).at(-1)?.message?.id
    if (!showsSeen || !latest || replyRequests.some((request) => request.messageId === latest && request.status === 'replied')) return null
    const agents = heard.filter((agent) => agent.messageId === latest)
    return agents.length ? { messageId: latest, agents } : null
  }, [entries, replyRequests, showsSeen, heard])
  // A run's requests are shown with its run (ApprovalCard).
  const open = useMemo(() => requests.filter((request) => request.status === 'open' && !request.runId), [requests])
  // Work to check stands under the message that holds it, once that is loaded.
  const said = useMemo(() => {
    const wanted = new Set(open.flatMap((request) => (request.messageId ? [request.messageId] : [])))
    return new Map(entries.flatMap(({ message }) => (message && wanted.has(message.id) && !message.removed ? [[message.id, { words: message.plainText, at: message.createdAt }] as const] : [])))
  }, [entries, open])
  const questions = useMemo(() => open.filter((request) => !request.messageId || !said.has(request.messageId)), [open, said])
  const notes = useMemo<TimelineNote[]>(
    () =>
      requests
        .filter((request) => request.status !== 'open' && !request.runId)
        .map((request) => ({
          id: request.id,
          at: request.answeredAt ?? request.createdAt,
          node: <SettledQuestion actors={actors} request={request} />,
        }))
        .concat(
          open
            .filter((request) => request.messageId && said.has(request.messageId))
            .map((request) => ({
              id: request.id,
              // Raised while the answer was still being written, it stands under it all the same.
              at: later(request.createdAt, said.get(request.messageId ?? '')?.at),
              node: <OpenQuestion actor={actors(request.raisedBy)} onAnswered={refetch} request={request} said={said.get(request.messageId ?? '')?.words} />,
            })),
        )
        .sort((left, right) => Date.parse(left.at) - Date.parse(right.at)),
    [actors, open, refetch, requests, said],
  )

  const stop = (requestId: string) => stopReplyRequest(requestId).then(refetch)
  // What is written in a channel meanwhile is a message of its own there: the
  // choice is for a place where it reaches the work.
  const steered = working.filter((request) => !request.threadId || request.threadId === conversationId)
  const choosing = showsModes && canPost && steered.length > 0
  const mode: Mode = choosing && chosen?.conversationId === conversationId ? chosen.mode : 'steer'
  const names = [...new Set(steered.map((request) => request.agent.displayName))]
  const who = names.length === 1 ? names[0] : `${names.length} agents`

  const submit = async (submission: ComposerSubmission, source?: 'queue') => {
    // One waiting for the connection says how it was meant when it was written.
    if (source === 'queue' || !choosing) return send(submission, source)
    // One message is meant that way; what is typed next is told at once.
    setChosen(null)
    try {
      if (mode === 'stop') for (const request of steered) await stopReplyRequest(request.id)
      await send(submission, source)
    } catch (error) {
      // Back in the box, it is still meant that way. One kept for the
      // connection carries that itself.
      if (!isConnectionError(error)) setChosen(chosen)
      throw error
    }
  }

  return {
    /** Rows after the messages: answers being written, then questions waiting. */
    live: (
      <LiveAnswers
        actors={actors}
        onAnswered={refetch}
        onStop={canPost && stops ? stop : undefined}
        questions={questions}
        requests={showsAnswers ? working : NO_REQUESTS}
      />
    ),
    /** Changes when a row is added or goes. */
    liveKey: `${showsAnswers ? working.map((request) => request.id).join() : ''}:${open.map((question) => question.id).join()}`,
    /** Settled questions, for `TimelineEntries`. */
    notes,
    /** The newest interim notes leave the activity indicator to the answer. */
    interim: interimWork(entries.at(-1)?.message, replyRequests, conversationId, showsAnswers),
    /** The latest message and who heard it, until someone answers. */
    seen,
    /** Statuses under the messages they're about. */
    requestsByMessage,
    submit,
    /** For the message box: goes with each message, kept with one that waits for the connection. */
    whileWorking: choosing && mode !== 'stop' ? mode : undefined,
    /** Above the message box while an agent works here. */
    toolbar: choosing ? (
      <div className="aw-while" data-part="while-working">
        <span className="aw-while__label">While {who} work{names.length === 1 ? 's' : ''}</span>
        <SegmentedControl<Mode>
          label={`How your message reaches ${who}`}
          onChange={(next) => setChosen({ conversationId, mode: next })}
          options={[
            { value: 'steer', label: 'Tell it now' },
            { value: 'queue', label: 'Do next' },
            { value: 'stop', label: 'Stop and send' },
          ]}
          value={mode}
        />
      </div>
    ) : null,
  }
}
