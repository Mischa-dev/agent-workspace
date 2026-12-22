import { here } from '../app/href'
import { conversationTitle, useDirectOverview, type DirectConversation } from '../direct/api'
import { actorKind } from '../ui'
import { SidebarLink, SidebarSection } from './SidebarParts'

/** How many chats the sidebar keeps; the Chats page has them all. */
const RECENT = 7

/**
 * The chats you were last in, newest first, each with its face. One you
 * haven't read, or whose agent is working for you, stays listed however many
 * came after it.
 */
export function SidebarChats({ onNavigate, viewerId }: { onNavigate: () => void; viewerId: string }) {
  const overview = useDirectOverview()
  const conversations = overview.data?.conversations ?? []
  if (!conversations.length) return null
  const waiting = (conversation: DirectConversation) => (conversation.unread && !conversation.muted) || conversation.working.length > 0
  const shown = conversations.filter((conversation, index) => index < RECENT || waiting(conversation))
  return (
    <SidebarSection label="Messages">
      {shown.map((conversation) => {
        const other = conversation.members.find((member) => member.id !== viewerId)
        const unread = conversation.unread && !conversation.muted
        const working = conversation.working.length > 0
        return (
          <SidebarLink
            attention={working ? 'working' : undefined}
            attentionLabel={working ? 'working' : undefined}
            avatar={conversation.kind === 'dm' && other ? { name: other.displayName, kind: actorKind(other.kind), seed: other.id, live: true } : undefined}
            badge={unread && conversation.unreadMessages > 0 ? conversation.unreadMessages : undefined}
            badgeLabel={`${conversation.unreadMessages} unread`}
            icon={conversation.kind === 'group' ? 'users' : 'message'}
            keep={unread || working}
            key={conversation.id}
            label={conversationTitle(conversation, viewerId)}
            onNavigate={onNavigate}
            to={here(`/messages/${encodeURIComponent(conversation.id)}`)}
            unread={unread}
          />
        )
      })}
    </SidebarSection>
  )
}
