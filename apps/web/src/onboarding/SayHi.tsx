import { useEffect, useRef, useState, type FormEvent, type KeyboardEvent } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'

import { ConnectionCheck } from '../agents/ConnectionCheck'
import { opQuery } from '../api/ops'
import { here } from '../app/href'
import { useAuthenticatedSession } from '../auth/session'
import { getConversationTimeline, sendConversationMessage } from '../conversations/api'
import { buildMessageContent } from '../conversations/composerModel'
import { markConversationSeen } from '../conversations/sidebarApi'
import { MessageContent } from '../conversations/MessageContent'
import { describeReplyRequest } from '../conversations/replyStatusModel'
import type { ConversationMessage } from '../conversations/types'
import { directQueryKey, openDm } from '../direct/api'
import { Avatar, Button, ButtonLink, TextArea, describeError } from '../ui'
import { useCoarsePointer } from '../ui/useCoarsePointer'
import { onboardingKeys, type FirstAgent, type Onboarding } from './api'
import type { Later } from './FirstAgentStep'

/** What to say when nothing better comes to mind. */
const HELLO = 'Hi! What can you help me with here?'
/** How long an answer may take before the page says what it's waiting on. */
const PATIENCE_MS = 15_000
/** How much of the conversation shows here; the rest is in the chat. */
const SHOWN = 6

/**
 * Step three: say something to the agent and read its answer, in your real
 * chat with it. Whatever keeps the answer from coming is said right here.
 */
export function SayHi({ agent, done, later, onboarding }: { agent: FirstAgent; done: boolean; later: Later; onboarding: Onboarding }) {
  const { user } = useAuthenticatedSession()
  const queryClient = useQueryClient()
  const workspaceId = onboarding.organizationId
  const coarse = useCoarsePointer()
  const box = useRef<HTMLTextAreaElement>(null)
  const [words, setWords] = useState(HELLO)
  const [opened, setOpened] = useState<string | null>(null)
  const conversationId = opened ?? agent.conversationId
  // One message, one send: trying again reuses it.
  const [requestId, setRequestId] = useState(() => crypto.randomUUID())
  const timelineKey = [...onboardingKeys.workspace(workspaceId), 'hello', conversationId] as const
  const timeline = useQuery({
    queryKey: timelineKey,
    queryFn: () => getConversationTimeline(conversationId as string, undefined, 20),
    enabled: Boolean(conversationId),
    refetchInterval: (query) => (query.state.data && answeredIn(messagesOf(query.state.data.entries), user.actorId, agent.accountId) ? 15_000 : 2_500),
  })
  const teammates = useQuery({ ...opQuery('teammate_list', {}, { workspaceId }), enabled: Boolean(agent.teammate), staleTime: 60_000 })
  const starters = teammates.data?.teammates.find((teammate) => teammate.id === agent.teammate)?.starters ?? []

  const messages = messagesOf(timeline.data?.entries ?? [])
  const mine = messages.some((message) => message.author.id === user.actorId)
  const answered = answeredIn(messages, user.actorId, agent.accountId)
  const asked = timeline.data?.replyRequests.filter((request) => request.agent.id === agent.accountId).at(-1)
  const lastMine = messages.filter((message) => message.author.id === user.actorId).at(-1)
  const slow = Boolean(lastMine) && !answered && timeline.dataUpdatedAt - Date.parse(lastMine?.createdAt ?? '') > PATIENCE_MS

  // The step ticks once the server has seen the answer too.
  useEffect(() => {
    if (answered && !done) void queryClient.invalidateQueries({ queryKey: onboardingKeys.workspace(workspaceId), exact: true })
  }, [answered, done, queryClient, workspaceId])

  // Read here is read: the first answer isn't news again on Home.
  const seen = answered ? Math.max(...(timeline.data?.entries ?? []).map((entry) => entry.sequence)) : 0
  useEffect(() => {
    if (conversationId && seen) void markConversationSeen({ conversationId, highestSeenSequence: seen }).catch(() => undefined)
  }, [conversationId, seen])

  const send = useMutation({
    mutationFn: async () => {
      const content = buildMessageContent(words, [])
      if (!content) return null
      const id = conversationId ?? (await openDm(agent.accountId, workspaceId))
      await sendConversationMessage({ conversationId: id, kind: 'dm', content, idempotencyKey: requestId, attachments: [] })
      return id
    },
    onSuccess: async (id) => {
      if (!id) return
      setOpened(id)
      setWords('')
      setRequestId(crypto.randomUUID())
      await queryClient.invalidateQueries({ queryKey: [...onboardingKeys.workspace(workspaceId), 'hello'] })
      void queryClient.invalidateQueries({ queryKey: directQueryKey })
    },
  })
  const submit = (event?: FormEvent) => {
    event?.preventDefault()
    if (words.trim() && !send.isPending) send.mutate()
  }
  const onKeyDown = (event: KeyboardEvent<HTMLTextAreaElement>) => {
    if (event.key === 'Enter' && !event.shiftKey && !event.nativeEvent.isComposing && !coarse) {
      event.preventDefault()
      submit()
    }
  }

  return (
    <>
      <div className="aw-onboarding__who">
        <Avatar kind="agent" name={agent.name} seed={agent.accountId} size={56} working={asked?.status === 'claimed'} />
        <div>
          <h2 className="aw-onboarding__title" id="onboarding-step-title">
            {answered ? `${agent.name} answered` : `Say hi to ${agent.name}`}
          </h2>
          <span className="aw-onboarding__handle">@{agent.handle}</span>
        </div>
      </div>
      {messages.length ? (
        <ol aria-label={`You and ${agent.name}`} aria-live="polite" className="aw-hello" data-part="first-chat">
          {messages.slice(-SHOWN).map((message) => (
            <li className="aw-hello__message" data-mine={message.author.id === user.actorId || undefined} key={message.id}>
              <Avatar
                kind={message.author.id === user.actorId ? 'person' : 'agent'}
                name={message.author.displayName}
                seed={message.author.id}
                size={32}
              />
              <div className="aw-hello__body">
                <strong className="aw-hello__name">{message.author.displayName}</strong>
                <MessageContent
                  actors={message.mentionedActors}
                  content={message.content}
                  fallbackPlainText={message.plainText}
                  viewerId={user.actorId}
                  workItems={message.referencedWorkItems}
                />
              </div>
            </li>
          ))}
          {mine && !answered ? (
            <li className="aw-hello__waiting">{asked ? describeReplyRequest(asked) : `Waiting for ${agent.name} to reply`}</li>
          ) : null}
        </ol>
      ) : null}
      {slow && asked?.status !== 'claimed' ? <ConnectionCheck accountId={agent.accountId} name={agent.name} /> : null}
      {mine ? (
        <div className="aw-onboarding__actions">
          <ButtonLink to={here(`/messages/${encodeURIComponent(conversationId ?? '')}`)} variant={answered ? 'primary' : 'secondary'}>
            Open the chat
          </ButtonLink>
          {answered || done ? null : (
            <Button busy={later.busy} onClick={() => later.onLater('hello')} variant="ghost">
              Later
            </Button>
          )}
        </div>
      ) : (
        <form className="aw-onboarding__form" onSubmit={submit}>
          {starters.length ? (
            <div aria-label="Things to say" className="aw-hello__starters" role="group">
              {starters.map((starter) => (
                <Button
                  key={starter}
                  onClick={() => {
                    setWords(starter)
                    box.current?.focus()
                  }}
                  size="sm"
                >
                  {starter}
                </Button>
              ))}
            </div>
          ) : null}
          <TextArea
            disabled={send.isPending}
            error={send.isError ? `It wasn’t sent. ${describeError(send.error).message}` : undefined}
            id="first-hello"
            label={`Message ${agent.name}`}
            onChange={(event) => setWords(event.target.value)}
            onKeyDown={onKeyDown}
            ref={box}
            rows={2}
            value={words}
          />
          <div className="aw-onboarding__actions">
            <Button busy={send.isPending} disabled={!words.trim()} icon="send" type="submit" variant="primary">
              Send
            </Button>
            {done ? null : (
              <Button busy={later.busy} onClick={() => later.onLater('hello')} variant="ghost">
                Later
              </Button>
            )}
          </div>
        </form>
      )}
    </>
  )
}

/** The messages people and agents wrote, oldest first, without working notes or removed ones. */
function messagesOf(entries: { message: ConversationMessage | null; sequence: number }[]) {
  return [...entries]
    .sort((left, right) => left.sequence - right.sequence)
    .map((entry) => entry.message)
    .filter((message): message is ConversationMessage => Boolean(message) && !message?.removed && !message?.note && !message?.interim)
}

/** Whether the agent has said something after something you said. */
function answeredIn(messages: ConversationMessage[], you: string, agent: string) {
  const first = messages.findIndex((message) => message.author.id === you)
  return first >= 0 && messages.slice(first + 1).some((message) => message.author.id === agent)
}
