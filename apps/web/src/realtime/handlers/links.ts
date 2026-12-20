import { fileKeys } from '../../files/keys'
import { conversation, openTaskLinks, payloadId, search, type Handler } from './touches'

// Attached links' events (AWD-339). A task's or page's links are refetched
// by the holder the event names; a link taken off a message refreshes that
// conversation, where the message shows it.

const linksChanged: Handler = (event) => {
  const taskId = payloadId(event, 'taskId', 'task_id')
  if (taskId) return [{ id: `links:task:${taskId}`, filters: { queryKey: fileKeys.links('task', taskId) } }, search]
  const pageId = payloadId(event, 'pageId', 'page_id')
  if (pageId) return [{ id: `links:page:${pageId}`, filters: { queryKey: fileKeys.links('page', pageId) } }, search]
  const messageId = payloadId(event, 'messageId', 'message_id')
  if (messageId && event.conversationId) return [conversation(event.projectId, event.conversationId), openTaskLinks, search]
  return []
}

export const linkHandlers: Record<string, Handler> = {
  'link_attachment.added': linksChanged,
  'link_attachment.removed': linksChanged,
}
