import { useState, type FormEvent } from 'react'
import { useLocation, useNavigate } from 'react-router-dom'

import { callOp } from '../api/ops'
import { here } from '../app/href'
import { useWorkspaceId } from '../app/workspace'
import { useRefreshThreads, useThreads } from '../conversations/threadModel'
import { useDirectOverview } from '../direct/api'
import { useHomeExperience } from '../experience/layout'
import { agentHomeEntries } from '../modules/registry'
import { SidebarFrame, SidebarLink, SidebarSection } from '../shell/SidebarParts'
import { Banner, IconButton, ListSkeleton, TextField, describeError, type IconName } from '../ui'
import { ICON_NAMES } from './iconNames'
import { useAgentHome, usePinAgent } from './api'
import { agentHomePath, viewEntry } from './paths'
import './agentHome.css'

function iconOf(name: string | null | undefined): IconName {
  return name && (ICON_NAMES as readonly string[]).includes(name) ? (name as IconName) : 'panel-right'
}

/**
 * An agent's own nav in Messages: its chat, its side chats (named threads
 * in that chat), then Activity and whatever modules and the agent itself add.
 * The rail and the shell around it stay as they are.
 */
export function AgentHomeSidebar({
  agentId,
  entry,
  mobileOpen,
  onNavigate,
}: {
  agentId: string
  entry: string | null
  mobileOpen: boolean
  onNavigate: () => void
}) {
  const home = useAgentHome(agentId)
  const overview = useDirectOverview()
  const experience = useHomeExperience()
  const navigate = useNavigate()
  const location = useLocation()
  const pin = usePinAgent()
  const chatId = home.data?.chatId ?? ''
  const threads = useThreads(overview.data?.projectId ?? '', chatId)
  const openThread = new URLSearchParams(location.search).get('thread')
  const name = home.data?.agent.name ?? 'Agent'
  const entries = agentHomeEntries(experience)
  const views = home.data?.views ?? []
  const pinned = home.data?.pinned ?? false
  const sideChats = (threads.data ?? []).filter((thread) => !thread.archived)

  return (
    <SidebarFrame
      actions={
        <>
          <IconButton
            icon="arrow-left"
            label="All messages"
            onClick={() => {
              onNavigate()
              navigate(here('/messages'))
            }}
            side="bottom"
          />
          <IconButton
            disabled={pin.isPending}
            icon="bookmark"
            label={pinned ? `Unpin ${name}` : `Pin ${name} in Messages`}
            onClick={() => pin.mutate({ agentId, pinned: !pinned })}
            pressed={pinned}
            side="bottom"
          />
        </>
      }
      id="project-sidebar"
      label={`${name} navigation`}
      mobileOpen={mobileOpen}
      title={name}
    >
      {home.isPending ? (
        <div className="aw-sidebar__skeleton">
          <ListSkeleton label="Loading" rows={3} />
        </div>
      ) : null}
      {home.isError ? (
        <Banner className="aw-sidebar__note" onRetry={() => void home.refetch()} tone="danger">
          This agent’s home didn’t load. {describeError(home.error).message}
        </Banner>
      ) : null}
      {pin.isError ? (
        <Banner className="aw-sidebar__note" tone="danger">
          {describeError(pin.error).message}
        </Banner>
      ) : null}
      <ul className="aw-section__list">
        <SidebarLink
          active={entry === null && !openThread}
          icon="message"
          label="Chat"
          onNavigate={onNavigate}
          to={here(agentHomePath(agentId))}
        />
      </ul>
      {chatId ? <SideChats agentId={agentId} chatId={chatId} entry={entry} onNavigate={onNavigate} openThread={openThread} threads={sideChats} /> : null}
      {entries.length || views.length ? (
        <ul className="aw-section__list">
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
              icon={iconOf(view.icon)}
              key={view.key}
              label={view.label}
              onNavigate={onNavigate}
              to={here(agentHomePath(agentId, viewEntry(view.key)))}
            />
          ))}
        </ul>
      ) : null}
    </SidebarFrame>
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
    <SidebarSection addLabel="New side chat" label="Side chats" onAdd={() => setAdding(true)}>
      {adding ? (
        <li className="aw-agent-home__new" key="new">
          <form onSubmit={(event) => void start(event)}>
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
          {error ? <p className="aw-sidebar__note" role="alert">{error}</p> : null}
        </li>
      ) : null}
      {threads.map((thread) => (
        <SidebarLink
          active={entry === null && openThread === thread.id}
          icon="messages"
          keep={thread.unread || openThread === thread.id}
          key={thread.id}
          label={thread.name}
          onNavigate={onNavigate}
          to={`${here(agentHomePath(agentId))}?thread=${encodeURIComponent(thread.id)}`}
          unread={thread.unread}
        />
      ))}
      {threads.length === 0 && !adding ? (
        <li className="aw-sidebar__note" key="none">
          Start one to talk about something on the side.
        </li>
      ) : null}
    </SidebarSection>
  )
}
