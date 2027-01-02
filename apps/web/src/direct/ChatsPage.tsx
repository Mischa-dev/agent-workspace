import { memo, useState } from 'react'
import { Link, Navigate, useSearchParams } from 'react-router-dom'

import { here } from '../app/href'
import { useAuthenticatedSession } from '../auth/session'
import { useHomeExperience } from '../experience/layout'
import { useShellPage } from '../shell/shellStore'
import {
  Avatar,
  AvatarStack,
  Badge,
  ButtonLink,
  Dots,
  EmptyState,
  ErrorState,
  Icon,
  ListSkeleton,
  PageHeader,
  SegmentedControl,
  TextField,
  actorKind,
  formatFullDate,
  formatRelativeShort,
} from '../ui'
import { conversationTitle, useDirectOverview, type DirectConversation } from './api'
import './chats.css'

type Only = 'all' | 'unread' | 'agents' | 'people'

const isUnread = (chat: DirectConversation) => chat.unread && !chat.muted

/** What was last said, and by whom unless it is plain from the row. */
function lastLine(chat: DirectConversation, viewerId: string) {
  if (!chat.last) return chat.kind === 'group' ? chat.members.map((member) => member.displayName).join(', ') : 'No messages yet'
  const { authorId, text } = chat.last
  const author = authorId === viewerId ? 'You' : chat.kind === 'group' ? chat.members.find((member) => member.id === authorId)?.displayName : null
  return author ? `${author}: ${text}` : text
}

// A filter change can leave many of the same chats on screen.
const ChatRow = memo(function ChatRow({ chat, viewerId, to, when }: { chat: DirectConversation; viewerId: string; to: string; when: string }) {
  const others = chat.members.filter((member) => member.id !== viewerId)
  const other = chat.kind === 'dm' ? others[0] : undefined
  const unread = isUnread(chat)
  const working = chat.working.map((id) => chat.members.find((member) => member.id === id)?.displayName).filter(Boolean)
  return (
    <li>
      <Link className={unread ? 'aw-chatrow is-unread' : 'aw-chatrow'} data-part="chat-row" to={to}>
        {other ? (
          <Avatar kind={actorKind(other.kind)} name={other.displayName} seed={other.id} showPresence size={36} working={working.length > 0} />
        ) : (
          <span className="aw-chats__group">
            <AvatarStack max={2} people={others.map((member) => ({ id: member.id, name: member.displayName, kind: actorKind(member.kind) }))} size={24} />
          </span>
        )}
        <span className="aw-chats__words">
          <strong>
            {unread ? <span className="visually-hidden">Unread: </span> : null}
            {conversationTitle(chat, viewerId)}
            {chat.muted ? <span className="aw-chats__muted">Muted</span> : null}
          </strong>
          {working.length ? (
            <span className="aw-chats__working">
              {chat.kind === 'group' ? `${working.join(' and ')} ${working.length > 1 ? 'are' : 'is'} answering` : 'Answering you'} <Dots />
            </span>
          ) : (
            <span>{lastLine(chat, viewerId)}</span>
          )}
        </span>
        <span className="aw-chats__end">
          <time dateTime={chat.lastActivityAt} title={formatFullDate(chat.lastActivityAt)}>
            {when}
          </time>
          {unread && chat.unreadMessages > 0 ? <Badge count={chat.unreadMessages} label={`${chat.unreadMessages} unread`} /> : null}
        </span>
      </Link>
    </li>
  )
})

/** Every chat you are in, newest first, with what was last said in each. */
export function ChatsPage() {
  const viewerId = useAuthenticatedSession().user.actorId
  const overview = useDirectOverview()
  const agentsOn = useHomeExperience().moduleOn('agents')
  const [params] = useSearchParams()
  const [only, setOnly] = useState<Only>('all')
  const [find, setFind] = useState('')
  useShellPage({ mainClassName: 'aw-main--page' })
  // Links from before chats had their own list named who a new message was to.
  if (params.has('to')) return <Navigate replace to={here(`/messages/new?${params.toString()}`)} />

  const all = overview.data?.conversations ?? []
  const words = find.trim().toLowerCase()
  const withAgent = (chat: DirectConversation) => chat.members.some((member) => actorKind(member.kind) === 'agent')
  const shown = all.filter(
    (chat) =>
      (only === 'all' || (only === 'unread' ? isUnread(chat) : only === 'agents' ? withAgent(chat) : !withAgent(chat))) &&
      (!words || [conversationTitle(chat, viewerId), chat.last?.text ?? '', ...chat.members.map((member) => `${member.displayName} ${member.handle}`)].some((text) => text.toLowerCase().includes(words))),
  )
  const start = overview.data?.capabilities.startConversation ? (
    <ButtonLink icon="compose" to={here('/messages/new')} variant="primary">
      New message
    </ButtonLink>
  ) : null

  return (
    <div className="aw-page aw-page--reading aw-chats">
      <PageHeader actions={start} title="Chats" />
      {all.length ? (
        <div className="aw-chats__tools">
          <TextField
            compact
            aria-label="Find a chat"
            onChange={(event) => setFind(event.target.value)}
            placeholder="Find a chat"
            prefix={<Icon name="search" size={16} />}
            type="search"
            value={find}
          />
          <SegmentedControl
            label="Which chats"
            onChange={setOnly}
            options={[
              { label: 'All', value: 'all' },
              { label: 'Unread', value: 'unread' },
              ...(agentsOn ? ([{ label: 'Agents', value: 'agents' }, { label: 'People', value: 'people' }] as const) : []),
            ]}
            value={only}
          />
        </div>
      ) : null}
      {overview.isPending ? <ListSkeleton avatars label="Loading your chats" rows={6} /> : null}
      {overview.isError ? <ErrorState error={overview.error} onRetry={() => void overview.refetch()} title="Your chats didn’t load" /> : null}
      {overview.isSuccess && !all.length ? (
        <EmptyState action={start} icon="message" title="No chats yet">
          {agentsOn ? 'Message a person or an agent, or start a group with several.' : 'Message someone, or start a group with several people.'}
        </EmptyState>
      ) : null}
      {all.length && !shown.length ? (
        <EmptyState icon="search" title={only === 'unread' && !words ? 'You’re all caught up' : 'No chats match'}>
          {only === 'unread' && !words ? 'Nothing here is waiting to be read.' : 'Try another name or a word from the chat.'}
        </EmptyState>
      ) : null}
      {shown.length ? (
        <ul aria-label="Your chats" className="aw-chats__list">
          {shown.map((chat) => (
            <ChatRow
              chat={chat}
              key={chat.id}
              to={here(`/messages/${encodeURIComponent(chat.id)}`)}
              viewerId={viewerId}
              when={formatRelativeShort(chat.lastActivityAt)}
            />
          ))}
        </ul>
      ) : null}
    </div>
  )
}
