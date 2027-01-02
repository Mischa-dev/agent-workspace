import type { InboxNotification } from './api'
import type { IconName } from '../ui'

/** The icon each notification kind shows on its row and preview. */
export const KIND_ICON: Record<string, IconName> = {
  mention: 'at-sign',
  comment_mention: 'at-sign',
  conversation_message: 'message',
  direct_message: 'message',
  thread_reply: 'message',
  keyword: 'search',
  connection_problem: 'circle-alert',
  agent_unresponsive: 'bot',
  server_problem: 'triangle-alert',
  server_update: 'arrow-up',
  server_updated: 'circle-check',
  account_retired: 'bot',
  budget_warning: 'activity',
  thing_update: 'activity',
  reminder: 'clock',
  scheduled_send_failed: 'circle-alert',
  form_paused: 'circle-alert',
  assigned: 'work',
  request_raised: 'circle-help',
  request_answered: 'circle-check',
  run_waiting: 'clock',
  run_completed: 'circle-check',
  run_failed: 'circle-alert',
  checks_failed: 'triangle-alert',
  review_requested: 'pull-request',
  task_changed: 'work',
  capacity_reset_soon: 'clock',
  capacity_high_usage: 'activity',
  capacity_limit_reached: 'circle-alert',
  capacity_reset_credit: 'retry',
}

/** Kinds that report something going wrong, drawn in the danger colour. */
export const FAILURE_KINDS = new Set([
  'scheduled_send_failed',
  'run_failed',
  'checks_failed',
  'capacity_limit_reached',
  'connection_problem',
  'server_problem',
])

/** Keep group names and other context, only shortening the stock DM title. */
export function notificationTitle(item: InboxNotification) {
  return item.kind === 'direct_message' && item.actor && item.title === `${item.actor.name} messaged you`
    ? item.actor.name
    : item.title
}

/** Whether a notification's preview only says its title or its subject again. */
export function saysNothingNew(preview: string, item: Pick<InboxNotification, 'title' | 'subject'>) {
  return !preview || item.title.includes(preview) || Boolean(item.subject.title?.includes(preview))
}
