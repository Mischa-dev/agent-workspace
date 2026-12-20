import { fileKeys } from '../../files/keys'
import { conversation, linksOfMessage, payloadId, search, type Handler } from './touches'

// Attached links' events (AWD-339). A task's or page's links are refetched
// by the holder the event names; a link taken off a message refreshes that
// conversation, where the message shows it.

const linksChanged: Handler = (event) => {
  const taskId = payloadId(event, 'taskId', 'task_id')
  if (taskId) return [{ id: `links:task:${taskId}`, filters: { queryKey: fileKeys.links('task', taskId) } }, search]
  const pageId = payloadId(event, 'pageId', 'page_id')
  if (pageId) return [{ id: `links:page:${pageId}`, filters: { queryKey: fileKeys.links('page', pageId) } }, search]
  const messageId = payloadId(event, 'messageId', 'message_id')
  if (messageId && event.conversationId) return [conversation(event.projectId, event.conversationId), linksOfMessage(messageId), search]
  return []
}

/** A comment on a task may carry links, which its Attachments list beside the task's own. */
const commentCreated: Handler = (event) => {
  const subjectId = payloadId(event, 'subjectId', 'subject_id')
  if (event.payload.subject !== 'task' || !subjectId) return []
  return [{ id: `links:task:${subjectId}`, filters: { queryKey: fileKeys.links('task', subjectId) } }]
}

export const linkHandlers: Record<string, Handler> = {
  'comment.created': commentCreated,
  'link_attachment.added': linksChanged,
  'link_attachment.removed': linksChanged,
}
