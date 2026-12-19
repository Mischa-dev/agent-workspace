import type { IconName } from '../ui'

/** The icons an agent may name for a view it declares; any other name draws the plain one. */
export const ICON_NAMES = [
  'activity', 'board', 'bookmark', 'bot', 'branch', 'chart', 'checklist', 'clock', 'compose', 'folder', 'hash',
  'home', 'inbox', 'info', 'key', 'layers', 'link', 'list', 'lock', 'message', 'messages', 'palette', 'panel-right',
  'pencil', 'whiteboard', 'play', 'pull-request', 'repo', 'search', 'settings', 'shield-check', 'star', 'table',
  'terminal', 'users', 'work',
] as const satisfies readonly IconName[]
