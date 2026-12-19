import { legacyPathOf } from '../app/href'
import { hrefFor } from '../app/thingHref'

// Where an agent's home is: `/messages/agent/<agentId>` and its entries
// below it. Pure, so the Messages sidebar can tell without loading the home.

/** The agent whose home this address is in, and the entry open there (null for its chat). */
export function agentHomeAt(pathname: string): { agentId: string; entry: string | null } | null {
  const path = legacyPathOf(pathname)
  const match = /^\/messages\/agent\/([^/]+)(?:\/([^/]+))?\/?$/.exec(path)
  if (!match) return null
  try {
    return { agentId: decodeURIComponent(match[1]), entry: match[2] ? decodeURIComponent(match[2]) : null }
  } catch {
    return null
  }
}

/** An agent's home, or one entry in it, from the workspace's root. */
export function agentHomePath(agentId: string, entry?: string): string {
  const base = `/messages/agent/${encodeURIComponent(agentId)}`
  return entry ? `${base}/${encodeURIComponent(entry)}` : base
}

/** A declared view's entry id: views share the address space with module entries. */
export function viewEntry(key: string): string {
  return `view-${key}`
}

/**
 * Where a conversation opens: a channel or thread in its space, or a DM or
 * group, with a thread under one open beside it.
 */
export function conversationHref(conversation: { id: string; kind?: string | null; spaceId?: string | null; parentId?: string | null }): string {
  if (conversation.spaceId) {
    return hrefFor({ kind: conversation.kind === 'thread' ? 'thread' : 'channel', id: conversation.id, spaceId: conversation.spaceId })
  }
  if (conversation.kind === 'thread' && conversation.parentId) {
    return `${hrefFor({ kind: 'conversation', id: conversation.parentId })}?thread=${encodeURIComponent(conversation.id)}`
  }
  return hrefFor({ kind: 'conversation', id: conversation.id })
}
