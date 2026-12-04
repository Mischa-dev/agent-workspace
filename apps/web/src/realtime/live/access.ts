import type { QueryClient, QueryKey } from '@tanstack/react-query'

import { queryKeys } from '../../api/queryKeys'
import { refreshMemoryCaches } from '../../conversations/liveMessages'
import type { AccessSets } from './protocol'

const LISTS = new Set(['navigation', 'conversation-sidebar', 'channel-list'])
const inSpace = (key: QueryKey, spaceId: string) => key[0] === 'project' && key[1] === spaceId
const listsConversations = (key: QueryKey) => key[0] === 'project' && typeof key[2] === 'string' && LISTS.has(key[2])

/**
 * What one ticket lets a connection hear that the one before didn't, and
 * what it no longer does.
 */
export function accessBetween(before: AccessSets, now: AccessSets): { added: AccessSets; removed: AccessSets } {
  const beyond = (ids: string[], other: string[]) => {
    const known = new Set(other)
    return ids.filter((id) => !known.has(id))
  }
  const sets = (from: AccessSets, other: AccessSets): AccessSets => ({
    workspaces: beyond(from.workspaces, other.workspaces),
    spaces: beyond(from.spaces, other.spaces),
    conversations: beyond(from.conversations, other.conversations),
  })
  return { added: sets(now, before), removed: sets(before, now) }
}

/**
 * What a connection may hear changed (its new ticket names other things
 * than its last): someone
 * joined or left a space, a private conversation or a workspace. What was
 * lost leaves the cache at once, so nothing it said stays on screen (an open
 * page asks again and is told no); the
 * rail and the lists that name spaces and conversations refetch. Nothing
 * else does: the events that follow say what changed.
 */
export function accessChanged(queryClient: QueryClient, change: { added: AccessSets; removed: AccessSets }) {
  const { added, removed } = change
  // Reset, not removed: a page showing it still holds its query, so it must
  // lose the data and ask again (and be told no), not keep what it had.
  for (const spaceId of removed.spaces) void queryClient.resetQueries({ predicate: (query) => inSpace(query.queryKey, spaceId) })
  for (const conversationId of removed.conversations) {
    void queryClient.resetQueries({ predicate: (query) => query.queryKey.includes(conversationId) })
  }
  const any = (sets: AccessSets) => sets.workspaces.length + sets.spaces.length + sets.conversations.length > 0
  if (!any(added) && !any(removed)) return
  void queryClient.invalidateQueries({ queryKey: queryKeys.projects })
  void queryClient.invalidateQueries({ queryKey: queryKeys.direct })
  if (added.workspaces.length || removed.workspaces.length) void queryClient.invalidateQueries({ queryKey: queryKeys.session })
  if (added.conversations.length || removed.conversations.length) {
    void queryClient.invalidateQueries({ predicate: (query) => listsConversations(query.queryKey) })
  }
  // Search results, pins and decisions may quote what was lost.
  if (removed.conversations.length || removed.spaces.length) refreshMemoryCaches(queryClient)
}
