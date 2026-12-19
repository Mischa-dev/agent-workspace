import { useId, useMemo, useState, type FormEvent } from 'react'
import { useNavigate } from 'react-router-dom'

import { useAuthenticatedSession } from '../auth/session'
import { createIdempotencyKey } from '../conversations/composerModel'
import { useProjectConversationSidebar } from '../conversations/hooks'
import type { ConversationActor, ConversationMessage } from '../conversations/types'
import { conversationTitle, useDirectOverview } from '../direct/api'
import { useProjectExperience } from '../experience/layout'
import { useWorkspaceProjects } from '../projects/hooks'
import { ActorTag, Avatar, Banner, Button, Checkbox, Dialog, Icon, SelectField, TextArea, TextField, actorKind, describeError, plainPreview, showToast } from '../ui'
import { createWorkItem } from '../work-items/api'
import { forwardMessage } from './api'
import { SHARED_CHARACTERS, sharedText } from './sharedText'
import '../styles/conversation.css'
import { here, spaceHref } from '../app/href'

type DestinationGroup = 'Direct messages' | 'Groups' | 'Channels'
type Destination = {
  id: string
  label: string
  group: DestinationGroup
  /** Who a DM is with, for its avatar; a channel or group has none. */
  with?: ConversationActor
  lastActivityAt?: string
}

const GROUP_ORDER: DestinationGroup[] = ['Direct messages', 'Groups', 'Channels']

/**
 * Forward a message to a DM, group or channel you can post in. Your DMs and
 * groups come first, most recent first, with your project's channels after
 * them, in one list you can type to narrow. By default the forward shares
 * the text with everyone there (AWD-323); unticked, it quotes it only for
 * people who can see where it was said.
 */
export function ForwardDialog({
  currentConversationId,
  currentProjectId,
  message,
  onClose,
}: {
  currentConversationId: string
  currentProjectId: string
  message: ConversationMessage
  onClose: () => void
}) {
  const session = useAuthenticatedSession()
  const navigate = useNavigate()
  const { projects: choices } = useWorkspaceProjects()
  const direct = useDirectOverview()
  const [projectId, setProjectId] = useState(() =>
    choices.some((project) => project.id === currentProjectId) ? currentProjectId : '',
  )
  const project = projectId || choices[0]?.id || ''
  const sidebar = useProjectConversationSidebar(project)
  const [target, setTarget] = useState('')
  const [search, setSearch] = useState('')
  const [comment, setComment] = useState('')
  const [shareText, setShareText] = useState(true)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const [key] = useState(createIdempotencyKey)
  const listName = useId()
  const shared = useMemo(() => sharedText(message.plainText), [message.plainText])

  const destinations = useMemo<Destination[]>(() => {
    const list: Destination[] = []
    const conversations = [...(direct.data?.conversations ?? [])].sort((a, b) => b.lastActivityAt.localeCompare(a.lastActivityAt))
    for (const conversation of conversations) {
      if (conversation.id === currentConversationId) continue
      const other = conversation.kind === 'dm' ? conversation.members.find((member) => member.id !== session.user.actorId) : undefined
      list.push({
        id: conversation.id,
        label: conversationTitle(conversation, session.user.actorId),
        group: conversation.kind === 'group' ? 'Groups' : 'Direct messages',
        ...(other ? { with: other } : {}),
        lastActivityAt: conversation.lastActivityAt,
      })
    }
    for (const channel of sidebar.data?.channels ?? []) {
      if (channel.archivedAt || channel.id === currentConversationId) continue
      list.push({ id: channel.id, label: `#${channel.name}`, group: 'Channels' })
    }
    return list
  }, [currentConversationId, direct.data?.conversations, session.user.actorId, sidebar.data?.channels])
  const query = search.trim().toLowerCase().replace(/^[#@]/, '')
  const shown = query
    ? destinations.filter(
        (destination) =>
          destination.label.toLowerCase().replace(/^#/, '').includes(query) ||
          Boolean(destination.with?.handle.toLowerCase().includes(query)),
      )
    : destinations
  const chosen = destinations.find((destination) => destination.id === target) ?? null

  const submit = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault()
    if (!chosen) {
      setError('Pick where to forward it.')
      return
    }
    setBusy(true)
    setError(null)
    try {
      await forwardMessage({ messageId: message.id, conversationId: chosen.id, text: comment, shareText, idempotencyKey: key })
      onClose()
      const href = chosen.group === 'Channels'
        ? spaceHref(project, `/channels/${encodeURIComponent(chosen.id)}`)
        : here(`/messages/${encodeURIComponent(chosen.id)}`)
      showToast({ tone: 'success', title: `Forwarded to ${chosen.label}`, action: { label: 'Open', onSelect: () => navigate(href) } })
    } catch (reason) {
      setError(describeError(reason).message)
    } finally {
      setBusy(false)
    }
  }

  return (
    <Dialog
      description="Pick a DM, group or channel. Your most recent conversations are first."
      dirty={Boolean(comment.trim())}
      footer={
        <>
          <Button onClick={onClose} variant="secondary">
            Cancel
          </Button>
          <Button busy={busy} disabled={!chosen} icon="send" type="submit" variant="primary">
            Forward
          </Button>
        </>
      }
      onClose={onClose}
      onSubmit={(event) => void submit(event)}
      open
      title="Forward message"
      width={480}
    >
      <blockquote className="aw-forward">
        <div className="aw-forward__meta">
          <span className="aw-forward__author">{message.author.displayName}</span>
        </div>
        {shareText ? (
          // Shared, the preview is exactly the text that goes there.
          <p className="aw-forward__text aw-forward__text--shared">{shared.text}</p>
        ) : (
          <p className="aw-forward__text">{plainPreview(message.plainText, 400)}</p>
        )}
      </blockquote>
      {shareText && shared.cut ? (
        <p className="aw-forward__cut">Only the first {SHARED_CHARACTERS.toLocaleString()} characters are shared.</p>
      ) : null}
      <TextField
        autoComplete="off"
        data-autofocus
        label="Forward to"
        onChange={(event) => setSearch(event.target.value)}
        placeholder="Search people, groups and channels"
        type="search"
        value={search}
      />
      <fieldset className="aw-dest" aria-label="Where to forward it">
        {shown.length === 0 ? (
          <p className="aw-dest__empty">
            {destinations.length === 0 ? 'No conversations to forward to yet.' : 'Nothing matches. Try another name.'}
          </p>
        ) : (
          GROUP_ORDER.map((group) => {
            const options = shown.filter((destination) => destination.group === group)
            if (!options.length) return null
            const projectName = choices.find((choice) => choice.id === project)?.name
            return (
              <div className="aw-dest__group" key={group} role="group" aria-label={group}>
                <div className="aw-dest__heading">{group === 'Channels' && projectName && choices.length > 1 ? `Channels in ${projectName}` : group}</div>
                {options.map((destination) => (
                  <label className={`aw-dest__row${destination.id === target ? ' is-selected' : ''}`} key={destination.id}>
                    <input
                      checked={destination.id === target}
                      className="aw-dest__radio"
                      name={listName}
                      onChange={() => setTarget(destination.id)}
                      type="radio"
                      value={destination.id}
                    />
                    {destination.with ? (
                      <Avatar
                        kind={actorKind(destination.with.kind)}
                        name={destination.with.displayName}
                        seed={destination.with.id}
                        size={24}
                        src={destination.with.avatarUrl ?? undefined}
                      />
                    ) : (
                      <span aria-hidden="true" className="aw-dest__glyph">
                        <Icon name={destination.group === 'Channels' ? 'hash' : 'users'} size={14} />
                      </span>
                    )}
                    <span className="aw-dest__label">{destination.label}</span>
                    {destination.with ? <ActorTag kind={actorKind(destination.with.kind)} /> : null}
                    {destination.id === target ? <Icon className="aw-dest__check" name="check" size={16} /> : null}
                  </label>
                ))}
              </div>
            )
          })
        )}
      </fieldset>
      {choices.length > 1 ? (
        <SelectField
          compact
          label="Channels from"
          onChange={(event) => {
            setProjectId(event.target.value)
            if (chosen?.group === 'Channels') setTarget('')
          }}
          value={project}
        >
          {choices.map((choice) => (
            <option key={choice.id} value={choice.id}>
              {choice.name}
            </option>
          ))}
        </SelectField>
      ) : null}
      <Checkbox
        checked={shareText}
        description={
          chosen
            ? `Everyone in ${chosen.label} can read the text, even if they can’t see where it was said. Unticked, only people who can see the original read it.`
            : 'Everyone there can read the text, even if they can’t see where it was said. Unticked, only people who can see the original read it.'
        }
        label="Share the message text"
        onChange={setShareText}
      />
      <TextArea
        label="Add a message (optional)"
        maxLength={4000}
        onChange={(event) => setComment(event.target.value)}
        rows={2}
        value={comment}
      />
      {error ? <Banner tone="danger">{error}</Banner> : null}
    </Dialog>
  )
}

function firstLine(text: string) {
  const line = text.split('\n').find((part) => part.trim()) ?? ''
  return line.trim().slice(0, 240)
}

/** Turn a message into a task in this project, linked back to the message. */
export function MessageTaskDialog({
  message,
  onClose,
  projectId,
}: {
  message: ConversationMessage
  onClose: () => void
  projectId: string
}) {
  const navigate = useNavigate()
  const experience = useProjectExperience(projectId)
  const task = experience.word('task')
  const [initial] = useState(() => ({
    title: firstLine(message.plainText),
    description: `From ${message.author.displayName}:\n\n> ${message.plainText.slice(0, 2_000).replace(/\n/g, '\n> ')}`,
  }))
  const [title, setTitle] = useState(initial.title)
  const [description, setDescription] = useState(initial.description)
  const [saySo, setSaySo] = useState(false)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const [key] = useState(createIdempotencyKey)

  const submit = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault()
    if (!title.trim()) return
    setBusy(true)
    setError(null)
    try {
      const item = await createWorkItem({
        projectId,
        title: title.trim(),
        description,
        priority: 'no_priority',
        sourceMessageId: message.id,
        saySo,
        idempotencyKey: key,
      })
      onClose()
      showToast({
        tone: 'success',
        title: experience.shows('tech.task_keys') ? `Created ${item.key}` : `${experience.label('task')} created`,
        action: { label: 'Open', onSelect: () => navigate(spaceHref(projectId, `/work-items/${encodeURIComponent(item.id)}`)) },
      })
    } catch (reason) {
      setError(describeError(reason).message)
    } finally {
      setBusy(false)
    }
  }

  return (
    <Dialog
      description={`The ${task} links back to this message.`}
      dirty={title !== initial.title || description !== initial.description}
      footer={
        <>
          <Button onClick={onClose} variant="secondary">
            Cancel
          </Button>
          <Button busy={busy} disabled={!title.trim()} type="submit" variant="primary">
            Create {task}
          </Button>
        </>
      }
      onClose={onClose}
      onSubmit={(event) => void submit(event)}
      open
      title={`New ${task} from this message`}
      width={520}
    >
      <TextField data-autofocus label="Title" maxLength={240} onChange={(event) => setTitle(event.target.value)} required value={title} />
      <TextArea label="Description" maxLength={100000} onChange={(event) => setDescription(event.target.value)} rows={5} value={description} />
      <Checkbox checked={saySo} label="Say so in the conversation" onChange={setSaySo} />
      {error ? <Banner tone="danger">{error}</Banner> : null}
    </Dialog>
  )
}
