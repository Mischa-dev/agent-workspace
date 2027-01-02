import { useState, type FormEvent } from 'react'
import { useLocation, useNavigate } from 'react-router-dom'

import { callOp } from '../api/ops'
import { here } from '../app/href'
import { useWorkspaceId } from '../app/workspace'
import { useRefreshThreads, useThreads } from '../conversations/threadModel'
import { useDirectOverview } from '../direct/api'
import { useHomeExperience } from '../experience/layout'
import { agentHomeEntries } from '../modules/registry'
import { SidebarLink, SidebarSection } from '../shell/SidebarParts'
import { Banner, Icon, TextField, describeError } from '../ui'
import { useAgentHome, usePinAgent, usePinnedAgents } from './api'
import { agentHomeAt, agentHomePath, viewEntry } from './paths'
import './agentHome.css'

/**
 * The agents you pinned, in the one sidebar. The agent whose home you are
 * in unfolds there, as the project you are in does: its chat, its side
 * chats (named threads in that chat), then Activity and whatever modules
 * and the agent itself add. An agent you haven't pinned shows while you
 * are in its home, with a way to pin it.
 */
export default function SidebarAgentHomes({ onNavigate }: { onNavigate: () => void }) {
  const location = useLocation()
  const at = agentHomeAt(location.pathname)
  const pins = usePinnedAgents()
  const pinned: { agentId: string; name: string | null }[] = pins.data?.agents ?? []
  const openId = at?.agentId ?? null
  const shown = openId && !pinned.some((agent) => agent.agentId === openId) ? [{ agentId: openId, name: null }, ...pinned] : pinned
  if (!shown.length) return null
  return (
    <SidebarSection label="Pinned agents">
      {shown.flatMap((agent) => {
        const open = agent.agentId === openId
        const row = (
          <AgentRow
            active={false}
            agentId={agent.agentId}
            key={agent.agentId}
            keep={open}
            name={agent.name}
            onNavigate={onNavigate}
          />
        )
        return open && at ? [row, <AgentHomeRows agentId={agent.agentId} entry={at.entry} key={`${agent.agentId}:home`} keep onNavigate={onNavigate} />] : [row]
      })}
    </SidebarSection>
  )
}

function AgentRow({ active, agentId, keep, name, onNavigate }: { active: boolean; agentId: string; keep: boolean; name: string | null; onNavigate: () => void }) {
  // An agent not pinned shows only while its home is open; its name comes with the home.
  const home = useAgentHome(name === null ? agentId : '')
  const label = name ?? home.data?.agent.name ?? 'Agent'
  return (
    <SidebarLink
      active={active}
      avatar={{ name: label, kind: 'agent', seed: agentId }}
      keep={keep}
      label={label}
      onNavigate={onNavigate}
      to={here(agentHomePath(agentId))}
    />
  )
}

/** What the open agent's home holds, as rows under its name. */
function AgentHomeRows({ agentId, entry, onNavigate }: { agentId: string; entry: string | null; keep: boolean; onNavigate: () => void }) {
  const home = useAgentHome(agentId)
  const overview = useDirectOverview()
  const experience = useHomeExperience()
  const location = useLocation()
  const pin = usePinAgent()
  const chatId = home.data?.chatId ?? ''
  const threads = useThreads(overview.data?.projectId ?? '', chatId)
  const openThread = new URLSearchParams(location.search).get('thread')
  const name = home.data?.agent.name ?? 'this agent'
  const entries = agentHomeEntries(experience)
  const views = home.data?.views ?? []
  const pinned = home.data?.pinned ?? false
  const sideChats = (threads.data ?? []).filter((thread) => !thread.archived)
  return (
    <li className="aw-agent-home__tree">
      <ul aria-label={`${name}’s home`} className="aw-section__list aw-tree__places">
        {home.isError ? (
          <li>
            <Banner className="aw-sidebar__note" onRetry={() => void home.refetch()} tone="danger">
              This agent’s home didn’t load. {describeError(home.error).message}
            </Banner>
          </li>
        ) : null}
        <SidebarLink
          active={entry === null && !openThread}
          icon="message"
          label="Chat"
          onNavigate={onNavigate}
          to={here(agentHomePath(agentId))}
        />
        {chatId ? <SideChats agentId={agentId} chatId={chatId} entry={entry} onNavigate={onNavigate} openThread={openThread} threads={sideChats} /> : null}
        {entries.map((registered) => (
          <SidebarLink
            active={entry === registered.id}
            icon={registered.icon}
            key={`${registered.module}:${registered.id}`}
            label={registered.label}
            onNavigate={onNavigate}
            to={here(agentHomePath(agentId, registered.id))}
          />
        ))}
        {views.map((view) => (
          <SidebarLink
            active={entry === viewEntry(view.key)}
            icon="layers"
            key={view.key}
            label={view.label}
            onNavigate={onNavigate}
            to={here(agentHomePath(agentId, viewEntry(view.key)))}
          />
        ))}
        {home.data ? (
          <li>
            <button className="aw-item aw-agent-home__action" disabled={pin.isPending} onClick={() => pin.mutate({ agentId, pinned: !pinned })} type="button">
              <span className="aw-item__lead">
                <Icon name="bookmark" />
              </span>
              {pinned ? `Unpin ${name}` : `Pin ${name}`}
            </button>
            {pin.isError ? <p className="aw-sidebar__note" role="alert">{describeError(pin.error).message}</p> : null}
          </li>
        ) : null}
      </ul>
    </li>
  )
}

function SideChats({
  agentId,
  chatId,
  entry,
  onNavigate,
  openThread,
  threads,
}: {
  agentId: string
  chatId: string
  entry: string | null
  onNavigate: () => void
  openThread: string | null
  threads: { id: string; name: string; unread: boolean }[]
}) {
  const [adding, setAdding] = useState(false)
  const [name, setName] = useState('')
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  const navigate = useNavigate()
  const refreshThreads = useRefreshThreads()
  const workspaceId = useWorkspaceId()

  const start = async (event: FormEvent) => {
    event.preventDefault()
    const trimmed = name.trim()
    if (!trimmed) return
    setBusy(true)
    setError(null)
    try {
      const thread = await callOp('thread_start', { conversationId: chatId, name: trimmed }, { workspaceId: workspaceId ?? undefined })
      await refreshThreads(chatId)
      setAdding(false)
      setName('')
      onNavigate()
      navigate(`${here(agentHomePath(agentId))}?thread=${encodeURIComponent(thread.id)}`)
    } catch (reason) {
      setError(describeError(reason).message)
    } finally {
      setBusy(false)
    }
  }

  return (
    <>
      {threads.map((thread) => (
        <SidebarLink
          active={entry === null && openThread === thread.id}
          key={thread.id}
          label={thread.name}
          nested
          onNavigate={onNavigate}
          to={`${here(agentHomePath(agentId))}?thread=${encodeURIComponent(thread.id)}`}
          unread={thread.unread}
        />
      ))}
      <li>
        {adding ? (
          <form className="aw-agent-home__new" onSubmit={(event) => void start(event)}>
            <TextField
              aria-label="Side chat name"
              autoFocus
              disabled={busy}
              maxLength={120}
              onBlur={() => {
                if (!name.trim()) setAdding(false)
              }}
              onChange={(event) => setName(event.target.value)}
              onKeyDown={(event) => {
                if (event.key === 'Escape') {
                  setAdding(false)
                  setName('')
                }
              }}
              placeholder="What is it about?"
              value={name}
            />
          </form>
        ) : (
          <button className="aw-item aw-item--nested aw-agent-home__action" onClick={() => setAdding(true)} type="button">
            New side chat
          </button>
        )}
        {error ? <p className="aw-sidebar__note" role="alert">{error}</p> : null}
      </li>
    </>
  )
}
