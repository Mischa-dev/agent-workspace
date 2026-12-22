import { here } from '../app/href'
import { useEffect, useId, useMemo, useRef, useState, type KeyboardEvent } from 'react'
import { useQueryClient } from '@tanstack/react-query'
import { useNavigate, useSearchParams } from 'react-router-dom'

import { useAuthenticatedSession } from '../auth/session'
import { useHomeExperience } from '../experience/layout'
import { sendConversationMessage } from '../conversations/api'
import { ConversationHeader } from '../conversations/ConversationHeader'
import type { ComposerSubmission } from '../conversations/composerModel'
import { StructuredComposer } from '../conversations/StructuredComposer'
import { PendingMessages } from '../conversations/Timeline'
import type { ConversationActor } from '../conversations/types'
import { ExternalAgentSettings } from '../external-agents/ExternalAgentSettings'
import { useProjects } from '../projects/hooks'
import { useShellPage } from '../shell/shellStore'
import {
  ActorTag,
  Avatar,
  Banner,
  ButtonLink,
  ConversationIntro,
  EmptyState,
  ErrorState,
  Icon,
  ListSkeleton,
  PageHeader,
  SelectField,
  TextField,
  actorKind,
  describeError,
} from '../ui'
import AgentDirectory from './AgentDirectory'
import { createGroup, directQueryKey, openDm, useDirectOverview } from './api'
import '../styles/pages.css'

function listNames(names: string[]) {
  if (names.length <= 1) return names.join('')
  return `${names.slice(0, -1).join(', ')} and ${names[names.length - 1]}`
}

/**
 * New message, as an empty chat: pick who it's to in the To bar, type in the
 * box at the bottom, and sending starts the DM (or the group) with that first
 * message. An existing DM is reused.
 */
export function MessagesPage() {
  const session = useAuthenticatedSession()
  const overview = useDirectOverview()
  // Where Agents is off, nothing here offers or talks about them (W1.39).
  const agentsOn = useHomeExperience().moduleOn('agents')
  const manageAgents = agentsOn && Boolean(overview.data?.capabilities.manageAgents)
  const queryClient = useQueryClient()
  const navigate = useNavigate()
  const [searchParams] = useSearchParams()
  const listId = useId()
  const toInput = useRef<HTMLInputElement>(null)
  const groupKey = useRef(crypto.randomUUID())
  // A conversation made by a send whose message then failed: sending again goes there.
  const started = useRef<{ key: string; conversationId: string } | null>(null)
  const [selected, setSelected] = useState<string[]>(() => {
    const to = searchParams.get('to')
    return to ? [to] : []
  })
  const [query, setQuery] = useState('')
  const [listOpen, setListOpen] = useState(false)
  const [active, setActive] = useState(0)
  // Arrowed to a name: Enter picks it even with nothing typed.
  const [browsing, setBrowsing] = useState(false)
  const [groupName, setGroupName] = useState('')
  // The first message while it starts the conversation, shown dimmed as in any chat. The box is locked meanwhile.
  const [sending, setSending] = useState<ComposerSubmission[]>([])
  const people = useMemo(() => overview.data?.people ?? [], [overview.data?.people])
  const chosen = selected.map((id) => people.find((person) => person.id === id)).filter((person): person is ConversationActor => Boolean(person))
  const needle = query.trim().toLowerCase()
  const matches = people.filter(
    (person) =>
      !selected.includes(person.id) &&
      (!needle || person.displayName.toLowerCase().includes(needle) || person.handle.toLowerCase().includes(needle)),
  )
  const activeIndex = Math.min(active, Math.max(matches.length - 1, 0))
  const existing =
    chosen.length === 1
      ? overview.data?.conversations.find(
          (conversation) => conversation.kind === 'dm' && conversation.members.some((member) => member.id === chosen[0].id),
        )
      : undefined

  // Ready to type a name, with a mouse or trackpad; on a touch screen it would pop the keyboard up.
  const ready = Boolean(overview.data && people.length)
  useEffect(() => {
    if (ready && window.matchMedia?.('(pointer: fine)').matches) toInput.current?.focus()
  }, [ready])

  const changeSelection = (next: string[]) => {
    setSelected(next)
    groupKey.current = crypto.randomUUID()
  }
  const pick = (person: ConversationActor) => {
    changeSelection([...selected, person.id])
    setQuery('')
    setActive(0)
    setBrowsing(false)
    toInput.current?.focus()
  }
  const unpick = (id: string) => {
    changeSelection(selected.filter((candidate) => candidate !== id))
    toInput.current?.focus()
  }

  const onToKeyDown = (event: KeyboardEvent<HTMLInputElement>) => {
    if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
      event.preventDefault()
      setListOpen(true)
      setBrowsing(true)
      if (!matches.length) return
      const step = event.key === 'ArrowDown' ? 1 : -1
      setActive((activeIndex + step + matches.length) % matches.length)
    } else if (event.key === 'Enter') {
      event.preventDefault()
      // With nothing typed, Enter goes on to the message once someone is picked.
      const match = needle || browsing || !chosen.length ? matches[activeIndex] : undefined
      if (match) pick(match)
      else if (chosen.length) document.querySelector<HTMLTextAreaElement>('.aw-newchat__composer textarea')?.focus()
    } else if (event.key === 'Backspace' && !query && selected.length) {
      unpick(selected[selected.length - 1])
    } else if (event.key === 'Escape' && listOpen) {
      event.preventDefault()
      setListOpen(false)
    }
  }

  const send = async (submission: ComposerSubmission) => {
    if (!chosen.length) throw new Error('Add someone in To first.')
    setSending((current) => [...current, submission])
    try {
      await start(submission)
    } finally {
      setSending((current) => current.filter((item) => item.idempotencyKey !== submission.idempotencyKey))
    }
  }

  const start = async (submission: ComposerSubmission) => {
    const isGroup = chosen.length > 1
    const memberIds = chosen.map((person) => person.id)
    const key = isGroup ? `group:${[...memberIds].sort().join(',')}:${groupName.trim()}` : `dm:${memberIds[0]}`
    let conversationId = started.current?.key === key ? started.current.conversationId : null
    if (!conversationId) {
      try {
        conversationId = isGroup
          ? await createGroup({ name: groupName, memberIds, idempotencyKey: groupKey.current, workspaceId: overview.data?.organizationId })
          : await openDm(memberIds[0], overview.data?.organizationId)
      } catch (reason) {
        throw new Error(`The conversation didn’t start. ${describeError(reason).message}`, { cause: reason })
      }
      started.current = { key, conversationId }
    }
    await sendConversationMessage({ conversationId, kind: isGroup ? 'group' : 'dm', ...submission })
    // `started` stays set until the page goes: a second message sent before then joins the same conversation.
    await queryClient.invalidateQueries({ queryKey: directQueryKey })
    navigate(here(`/messages/${encodeURIComponent(conversationId)}`))
  }

  // Agents from different projects can share a handle; each needs its own @token here (mentions carry the actor's ID).
  const mentionable = chosen.map((person) =>
    chosen.some((other) => other.id !== person.id && other.handle === person.handle)
      ? { ...person, handle: `${person.handle}-${person.id.replace(/-/g, '').slice(-4)}` }
      : person,
  )
  const names = chosen.map((person) => person.displayName)
  const only = chosen.length === 1 ? chosen[0] : null
  const onlyKind = only ? actorKind(only.kind) : 'person'
  const showList = listOpen && (matches.length > 0 || Boolean(needle))

  useShellPage({ mainClassName: 'aw-main--conversation' })
  return (
    <>
      <ConversationHeader icon="compose" title="New message" />
      {overview.isError ? (
        <ErrorState error={overview.error} onRetry={() => void overview.refetch()} title="Messages didn’t load" />
      ) : null}
      {overview.data && people.length > 0 ? (
        <div className="aw-newchat__to">
          <label className="aw-newchat__label" htmlFor={`${listId}-input`}>
            To
          </label>
          <div className="aw-newchat__field">
            {chosen.map((person) => (
              <button
                aria-label={`Remove ${person.displayName}`}
                className="aw-newchat__chip"
                key={person.id}
                onClick={() => unpick(person.id)}
                type="button"
              >
                <Avatar kind={actorKind(person.kind)} name={person.displayName} seed={person.id} size={20} />
                {person.displayName}
                <Icon name="x" size={14} />
              </button>
            ))}
            <input
              aria-activedescendant={showList && matches[activeIndex] ? `${listId}-${matches[activeIndex].id}` : undefined}
              aria-autocomplete="list"
              aria-controls={`${listId}-list`}
              aria-expanded={showList}
              autoComplete="off"
              className="aw-newchat__input"
              id={`${listId}-input`}
              onBlur={() => setListOpen(false)}
              onChange={(event) => {
                setQuery(event.target.value)
                setActive(0)
                setListOpen(true)
              }}
              onFocus={() => setListOpen(true)}
              onKeyDown={onToKeyDown}
              placeholder={chosen.length ? 'Add someone else' : 'Type a name'}
              ref={toInput}
              role="combobox"
              spellCheck={false}
              value={query}
            />
          </div>
          {showList ? (
            <ul aria-label={agentsOn ? 'People and agents' : 'People'} className="aw-newchat__list" id={`${listId}-list`} role="listbox">
              {matches.length === 0 ? (
                <li className="aw-newchat__none" role="presentation">
                  No one matches “{query.trim()}”.
                </li>
              ) : null}
              {matches.map((person, index) => {
                const kind = actorKind(person.kind)
                return (
                  <li
                    aria-selected={index === activeIndex}
                    className="aw-newchat__option"
                    id={`${listId}-${person.id}`}
                    key={person.id}
                    onClick={() => pick(person)}
                    onMouseDown={(event) => event.preventDefault()}
                    onMouseEnter={() => setActive(index)}
                    role="option"
                  >
                    <Avatar kind={kind} name={person.displayName} seed={person.id} showPresence size={28} />
                    <span className="aw-newchat__name">{person.displayName}</span>
                    <ActorTag kind={kind} />
                    <span className="aw-newchat__handle">@{person.handle}</span>
                  </li>
                )
              })}
            </ul>
          ) : null}
        </div>
      ) : null}
      <div className="aw-newchat__body">
        {overview.isPending ? <ListSkeleton label="Loading people" rows={2} avatars /> : null}
        {overview.data && people.length === 0 ? (
          <EmptyState
            action={
              manageAgents ? (
                <ButtonLink icon="bot" to={here('/messages/agents?manage=1')} variant="primary">
                  Add an agent
                </ButtonLink>
              ) : undefined
            }
            icon="users"
            title="No one to message yet"
          >
            {!agentsOn
              ? 'People in your workspaces show up here once they join.'
              : manageAgents
                ? 'Add an agent to start. Each one gets its own identity and shows up here.'
                : 'Ask your workspace owner to add an agent. Each one gets its own identity and shows up here.'}
          </EmptyState>
        ) : null}
        {overview.data && people.length > 0 ? (
          only ? (
            <ConversationIntro
              actions={
                existing ? (
                  <ButtonLink to={here(`/messages/${encodeURIComponent(existing.id)}`)} variant="ghost">
                    Open the conversation
                  </ButtonLink>
                ) : undefined
              }
              mark={<Avatar kind={onlyKind} name={only.displayName} seed={only.id} size={36} />}
              title={
                <>
                  {only.displayName}
                  <ActorTag kind={onlyKind} />
                </>
              }
            >
              {existing
                ? `You already have a conversation with ${only.displayName}. Your message goes there.`
                : onlyKind === 'agent'
                  ? `Your first message starts the conversation and asks ${only.displayName} for a reply.`
                  : `Your first message starts your conversation with ${only.displayName}. Only the two of you can see it.`}
            </ConversationIntro>
          ) : chosen.length > 1 ? (
            <ConversationIntro icon="users" title={`A group with ${listNames(names)}`}>
              Your first message starts the group.{agentsOn ? ' Agents answer when they’re asked or mentioned.' : ''}
            </ConversationIntro>
          ) : (
            <ConversationIntro icon="compose" title="New message">
              Choose {agentsOn ? 'one person or agent' : 'one person'} for a direct message, or several for a group.
            </ConversationIntro>
          )
        ) : null}
        <PendingMessages entries={[]} items={sending} viewer={{ actorId: session.user.actorId, displayName: session.user.displayName }} />
        {chosen.length > 1 ? (
          <div className="aw-newchat__group">
            <TextField
              hint="Leave it blank to name the group after its members."
              id="group-name"
              label="Group name (optional)"
              maxLength={120}
              onChange={(event) => {
                setGroupName(event.target.value)
                groupKey.current = crypto.randomUUID()
              }}
              value={groupName}
            />
          </div>
        ) : null}
      </div>
      {overview.data && people.length > 0 ? (
        <StructuredComposer
          className="aw-newchat__composer"
          // One message starts the conversation; the box waits until it has, then the conversation opens.
          disabled={sending.length > 0}
          label={only ? `Message ${only.displayName}` : chosen.length ? `Message ${listNames(names)}` : 'Message'}
          onSubmit={send}
          placeholder={only ? `Message ${only.displayName}` : chosen.length ? `Message ${listNames(names)}` : 'Write a message'}
          searchActors={async (text) => {
            const lowered = text.trim().toLowerCase()
            return mentionable.filter(
              (person) => !lowered || person.handle.toLowerCase().includes(lowered) || person.displayName.toLowerCase().includes(lowered),
            )
          }}
        />
      ) : null}
    </>
  )
}

/** Add agents and choose where each works. Every agent can be messaged; a project adds its tasks and channels. */
export function AgentsPage() {
  const overview = useDirectOverview()
  const projects = useProjects()
  const queryClient = useQueryClient()
  const [params] = useSearchParams()
  const directory = useHomeExperience().shows('workspace.agent_directory')
  const [place, setPlace] = useState<string | null>(null)
  // A token on screen, or a change on its way, belongs to the place it was made in.
  const [placeHeld, setPlaceHeld] = useState(false)
  const manage = Boolean(overview.data?.capabilities.manageAgents)
  const settings = manage && (!directory || params.has('manage'))
  // Switching back to the directory keeps this page mounted.
  useEffect(() => {
    if (settings) return () => void queryClient.invalidateQueries({ queryKey: directQueryKey })
  }, [queryClient, settings])
  const spaceId = overview.data?.workspaceSpaceId ?? ''
  const places = [
    { id: spaceId, name: 'The workspace' },
    ...(projects.data?.projects ?? [])
      .filter((project) => project.organizationId === overview.data?.organizationId && !project.archivedAt && project.capabilities.manage)
      .map((project) => ({ id: project.id, name: project.name })),
  ]
  const shown = places.some((candidate) => candidate.id === place) ? (place ?? spaceId) : spaceId
  useShellPage({ mainClassName: 'aw-main--page' })
  return (
    <>
      <div className="aw-page">
        <PageHeader title={settings ? 'Manage agents' : 'Agents'}
          actions={manage && directory && !placeHeld ? (
            <ButtonLink icon={settings ? 'arrow-left' : 'settings'} to={here(settings ? '/messages/agents' : '/messages/agents?manage=1')}>
              {settings ? 'Directory' : 'Manage agents'}
            </ButtonLink>
          ) : null} />
        {settings ? (
          <>
            {places.length > 1 ? (
              <div className="aw-agentplace">
                <SelectField
                  disabled={placeHeld}
                  hint={
                    placeHeld
                      ? 'Finish with the agent below first.'
                      : 'Every agent can be messaged directly. Pick a project when it should also work there, in its tasks and channels.'
                  }
                  id="agent-place"
                  label="Where they work"
                  onChange={(event) => setPlace(event.target.value)}
                  value={shown}
                >
                  {places.map((candidate) => (
                    <option key={candidate.id} value={candidate.id}>
                      {candidate.name}
                    </option>
                  ))}
                </SelectField>
              </div>
            ) : null}
            <ExternalAgentSettings key={shown} onBusy={setPlaceHeld} projectId={shown} />
          </>
        ) : overview.isError ? (
          <ErrorState error={overview.error} onRetry={() => void overview.refetch()} title="Agents didn’t load" />
        ) : overview.data && directory ? (
          <AgentDirectory key={overview.data.organizationId} overview={overview.data} />
        ) : overview.data ? (
          <Banner tone="info">The agent directory is hidden in this layout.</Banner>
        ) : overview.isPending ? (
          <ListSkeleton label="Loading agents" rows={2} avatars />
        ) : null}
      </div>
    </>
  )
}
