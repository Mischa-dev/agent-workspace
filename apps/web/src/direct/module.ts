import type { WebModule } from '../modules/define'

export default {
  id: 'messages',
  shell: 'none',
  routes: [
    { path: '/messages', space: 'direct', page: () => import('./ChatsPage').then((module) => ({ default: module.ChatsPage })) },
    { path: '/messages/new', space: 'direct', page: () => import('./MessagesPage').then((module) => ({ default: module.MessagesPage })) },
    {
      path: '/messages/:conversationId',
      space: 'direct',
      page: () => import('./DirectConversationPage').then((module) => ({ default: module.DirectConversationPage })),
    },
    // A DM's own address (R20): the same list in every workspace, drawn in the current one's shell.
    {
      path: '/dm/:conversationId',
      space: 'direct',
      page: () => import('./DirectConversationPage').then((module) => ({ default: module.DirectConversationPage })),
    },
  ],
  palette: [
    { id: 'g:messages', space: 'workspace', rank: 60, label: 'Chats', icon: 'message', shortcut: 'G M', keywords: ['messages', 'dms', 'direct messages', 'groups'], path: '/messages' },
  ],
  shortcuts: [{ action: 'go-messages', key: 'm', label: 'Chats', path: '/messages', rank: 50 }],
  things: [{ kind: 'conversation', label: 'Conversation', icon: 'message' }],
} satisfies WebModule
