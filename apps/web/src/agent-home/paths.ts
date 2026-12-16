import { legacyPathOf } from '../app/href'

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
