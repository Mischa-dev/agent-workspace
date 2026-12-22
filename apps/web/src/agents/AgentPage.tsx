import { lazy, Suspense, useState, type FormEvent } from 'react'
import { useQuery } from '@tanstack/react-query'
import { Link, useParams } from 'react-router-dom'

import { here } from '../app/href'
import { hrefFor } from '../app/thingHref'
import { useWorkspaceId } from '../app/workspace'
import { useDirectOverview } from '../direct/api'
import { useHomeExperience } from '../experience/layout'
import { opQuery, useOp, type OpOutput } from '../api/ops'
import { AgentProjectSetup } from '../external-agents/AgentProjectSetup'
import { AgentStartCall } from '../external-agents/AgentStartCall'
import { useShellPage } from '../shell/shellStore'
import {
  ActorTag,
  Avatar,
  Banner,
  Button,
  ButtonLink,
  ErrorState,
  Icon,
  PageHeader,
  PageSkeleton,
  Row,
  RowList,
  Section,
  StatusChip,
  TextArea,
  describeError,
  formatFullDate,
  formatRelative,
  showToast,
} from '../ui'
import { AgentReach } from './AgentReach'
import { BECAUSE_WORDS, STATUS_WORDS } from './replyWords'
import './agents.css'

const ConnectionCheck = lazy(() => import('./ConnectionCheck').then((module) => ({ default: module.ConnectionCheck })))

type Settings = OpOutput<'agent_settings_get'>
type SpeaksUp = 'when_asked' | 'joins_in' | 'only_when_tagged'
type WhoCanAsk = 'anyone' | 'people' | 'owner'

const SPEAKS_UP: { value: SpeaksUp; label: string; description: string }[] = [
  {
    value: 'when_asked',
    label: 'When asked',
    description: 'Answers DMs, mentions, groups it is in, and threads it is already working in. The usual choice.',
  },
  {
    value: 'joins_in',
    label: 'Joins in',
    description: 'Also hears new messages in the channels of projects it works in, and speaks up when it has something useful.',
  },
  {
    value: 'only_when_tagged',
    label: 'Only when tagged',
    description: 'Only answers DMs and messages that name it. Quietest; good for agents that cost a lot to run.',
  },
]

const WHO_CAN_ASK: { value: WhoCanAsk; label: string; description: string }[] = [
  { value: 'anyone', label: 'People and agents', description: 'Anyone who can see the conversation, including other agents.' },
  { value: 'people', label: 'Only people', description: 'Other agents can’t ask it for anything; people can.' },
  { value: 'owner', label: 'Only who manages it', description: 'Only you and anyone else who manages it.' },
]

const MAX_INSTRUCTIONS = 1500

/**
 * One page per agent (AWD-338): everything about how it is asked and how
 * it is reached, in one place, in plain words. Anyone in the workspace can
 * read it; only the agent itself and whoever manages it can change it.
 */
export function AgentPage() {
  const { accountId = '' } = useParams()
  const workspaceId = useWorkspaceId() ?? undefined
  const settings = useQuery({ ...opQuery('agent_settings_get', { agent: accountId }, { workspaceId }), enabled: Boolean(accountId) })
  useShellPage({ mainClassName: 'aw-main--page' })

  return (
    <div className="aw-page aw-agentpage">
      <Link className="aw-agentpage__back" to={here('/messages/agents')}>
        <Icon name="arrow-left" size={14} /> Agents
      </Link>
      {settings.isPending ? (
        <PageSkeleton />
      ) : settings.isError ? (
        <ErrorState error={settings.error} onRetry={() => void settings.refetch()} title="This agent didn’t load" />
      ) : (
        <AgentDetails settings={settings.data} />
      )}
    </div>
  )
}

function AgentDetails({ settings }: { settings: Settings }) {
  const name = settings.displayName
  const experience = useHomeExperience()
  const startCallShown = experience.shows('workspace.start_calls')
  const chat = useDirectOverview().data?.conversations.find(
    (conversation) => conversation.kind === 'dm' && conversation.members.some((member) => member.id === settings.agent),
  )
  return (
    <>
      <PageHeader
        actions={
          <ButtonLink
            icon="message"
            to={here(chat ? `/messages/${encodeURIComponent(chat.id)}` : `/messages/new?to=${encodeURIComponent(settings.agent)}`)}
            variant="primary"
          >
            Message
          </ButtonLink>
        }
        mark={<Avatar kind="agent" name={name} seed={settings.agent} size={48} />}
        title={name}
      >
        <span className="aw-agentpage__sub">
          <ActorTag kind="agent" /> @{settings.handle}
          <AgentReach lastSeenAt={settings.lastSeenAt} reach={settings.reach} />
          {settings.waiting ? (
            <span>
              {settings.waiting === 1 ? '1 request waiting' : `${settings.waiting} requests waiting`}
            </span>
          ) : null}
        </span>
      </PageHeader>
      {settings.reach === 'offline' || settings.reach === 'never_connected' ? (
        <Banner title={settings.reach === 'offline' ? `${name} isn’t running.` : `${name} has never connected.`} tone="warning">
          {settings.reach === 'offline'
            ? 'Nothing here can wake it, so what you send waits until it’s started again.'
            : 'What you send waits until it’s set up.'}
        </Banner>
      ) : null}
      {!settings.takesRequests ? (
        <Banner tone="info">{name} doesn’t take reply requests, so nobody asks it. It can still read and post.</Banner>
      ) : null}
      {/* A save elsewhere (another tab, the agent itself) starts the form afresh. */}
      <div className="aw-agentpage__columns">
        <div>
          <SettingsForm key={`${settings.agent}:${settings.version}`} settings={settings} />
          {settings.canEdit && startCallShown ? (
            <Section
              description={`For an agent that only runs when it’s called: the address the workspace calls whenever ${name} is asked or given a task.`}
              title="Start call"
            >
              <AgentStartCall accountId={settings.agent} name={name} />
            </Section>
          ) : null}
        </div>
        <div>
          {settings.canEdit && experience.shows('workspace.agent_connection') ? (
            <Section title="Connection">
              <Suspense fallback={null}>
                <ConnectionCheck accountId={settings.agent} name={name} />
              </Suspense>
            </Section>
          ) : null}
          <RecentAsks settings={settings} />
          {settings.canEdit ? <WorksIn accountId={settings.agent} name={name} setupShown={startCallShown} /> : null}
        </div>
      </div>
    </>
  )
}

function ChoiceList<T extends string>({
  disabled,
  legend,
  name,
  onChange,
  options,
  value,
}: {
  disabled: boolean
  legend: string
  name: string
  onChange: (value: T) => void
  options: { value: T; label: string; description: string }[]
  value: T
}) {
  return (
    <fieldset className="aw-choices aw-agentpage__choices" disabled={disabled}>
      <legend className="aw-sr-only">{legend}</legend>
      {options.map((option) => (
        <label className="aw-agentpage__choice" key={option.value}>
          <input checked={option.value === value} name={name} onChange={() => onChange(option.value)} type="radio" value={option.value} />
          <span className="aw-agentpage__choice-text">
            <strong>{option.label}</strong>
            <span>{option.description}</span>
          </span>
        </label>
      ))}
    </fieldset>
  )
}

function SettingsForm({ settings }: { settings: Settings }) {
  const workspaceId = useWorkspaceId() ?? undefined
  const [speaksUp, setSpeaksUp] = useState(settings.speaksUp as SpeaksUp)
  const [whoCanAsk, setWhoCanAsk] = useState(settings.whoCanAsk as WhoCanAsk)
  const [instructions, setInstructions] = useState(settings.instructions ?? '')
  const [error, setError] = useState<string | null>(null)
  const save = useOp('agent_settings_set', {
    workspaceId,
    invalidates: ['agent_settings_get'],
    onSuccess: () => showToast({ tone: 'success', title: `${settings.displayName}’s settings saved` }),
  })
  const editable = settings.canEdit
  const changed =
    speaksUp !== settings.speaksUp || whoCanAsk !== settings.whoCanAsk || (editable && instructions !== (settings.instructions ?? ''))
  const tooLong = instructions.length > MAX_INSTRUCTIONS

  const submit = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault()
    if (!changed || tooLong) return
    setError(null)
    save.mutate(
      { agent: settings.agent, expectedVersion: settings.version, speaksUp, whoCanAsk, instructions },
      { onError: (reason) => setError(`The settings weren’t saved. ${describeError(reason).message}`) },
    )
  }

  const disabled = !editable || save.isPending
  return (
    <form className="aw-agentpage__form" onSubmit={submit}>
      <Section description="When it answers without being called on by name." title="Speaks up">
        <ChoiceList disabled={disabled} legend="Speaks up" name="speaks-up" onChange={setSpeaksUp} options={SPEAKS_UP} value={speaksUp} />
      </Section>
      <Section description="Who can ask it for a reply. Everyone can still read what it writes." title="Who can ask">
        <ChoiceList disabled={disabled} legend="Who can ask" name="who-can-ask" onChange={setWhoCanAsk} options={WHO_CAN_ASK} value={whoCanAsk} />
      </Section>
      {editable ? (
        <Section description="Given to it every time it picks up a request. Only you and whoever manages it see these." title="Instructions">
          <TextArea
            disabled={disabled}
            error={tooLong ? `Keep it under ${MAX_INSTRUCTIONS} characters.` : undefined}
            hint={`${instructions.length} of ${MAX_INSTRUCTIONS}`}
            id="agent-instructions"
            label="What to tell it"
            onChange={(event) => setInstructions(event.target.value)}
            placeholder="For example: keep answers short, and ask before opening a pull request."
            rows={4}
            value={instructions}
          />
        </Section>
      ) : null}
      {error ? <Banner tone="danger">{error}</Banner> : null}
      {editable ? (
        changed || save.isPending ? (
          <div className="aw-card__actions aw-agentpage__save">
            <Button busy={save.isPending} disabled={!changed || tooLong} type="submit" variant="primary">
              Save
            </Button>
            <Button
              disabled={save.isPending}
              onClick={() => {
                setSpeaksUp(settings.speaksUp as SpeaksUp)
                setWhoCanAsk(settings.whoCanAsk as WhoCanAsk)
                setInstructions(settings.instructions ?? '')
              }}
              variant="ghost"
            >
              Undo changes
            </Button>
          </div>
        ) : null
      ) : (
        <p className="aw-quiet">Only {settings.displayName} and whoever manages it can change these.</p>
      )}
    </form>
  )
}

/**
 * The projects it is in, each with what its work there needs. That setup
 * belongs to start calls (layout part `workspace.start_calls`): without
 * them, only the projects' names.
 */
function WorksIn({ accountId, name, setupShown }: { accountId: string; name: string; setupShown: boolean }) {
  const workspaceId = useWorkspaceId() ?? undefined
  const scope = useQuery(opQuery('agent_scope_get', { account: accountId }, { workspaceId }))
  const projects = scope.data?.spaces.filter((space) => space.kind === 'project') ?? []
  return (
    <Section
      description={`Every agent can be messaged directly. In a project it also takes tasks and answers in its channels.`}
      title="Works in"
    >
      {scope.isError ? (
        <ErrorState error={scope.error} onRetry={() => void scope.refetch()} title="Its projects didn’t load" />
      ) : !scope.data ? null : projects.length ? (
        <div className="aw-agentpage__projects">
          {projects.map((space) =>
            setupShown ? (
              <AgentProjectSetup accountId={accountId} key={space.spaceId} name={name} projectId={space.spaceId} projectName={space.name} />
            ) : (
              <p key={space.spaceId}>{space.name}</p>
            ),
          )}
        </div>
      ) : (
        <p className="aw-quiet">
          {name} isn’t in any project yet. Add it from a project’s members to let it take tasks there.
        </p>
      )}
    </Section>
  )
}

type RecentAsk = Settings['recent'][number]

/** Where a request was made: a thread or channel in its space, or the DM or group. */
function askHref(ask: RecentAsk): string {
  if (ask.spaceId && ask.threadId) return hrefFor({ kind: 'thread', id: ask.threadId, spaceId: ask.spaceId })
  if (ask.spaceId && ask.conversationKind === 'thread') return hrefFor({ kind: 'thread', id: ask.conversationId, spaceId: ask.spaceId })
  if (ask.spaceId) return hrefFor({ kind: 'channel', id: ask.conversationId, spaceId: ask.spaceId })
  return hrefFor({ kind: 'conversation', id: ask.conversationId })
}

function RecentAsks({ settings }: { settings: Settings }) {
  if (!settings.recent.length) {
    return (
      <Section title="Recently asked">
        <p className="aw-quiet">Nobody has asked {settings.displayName} anything yet.</p>
      </Section>
    )
  }
  return (
    <Section description="The latest times it was asked for a reply, and what came of it." title="Recently asked">
      <RowList label="Recently asked">
        {settings.recent.map((ask) => (
          <Row
            key={ask.requestId}
            meta={
              <span title={formatFullDate(ask.createdAt)}>
                {[
                  ask.askedBecause && ask.conversationKind !== 'dm' ? (BECAUSE_WORDS[ask.askedBecause] ?? ask.askedBecause) : null,
                  ask.required ? 'needs an answer' : 'optional',
                  formatRelative(ask.createdAt),
                ]
                  .filter(Boolean)
                  .join(' · ')}
              </span>
            }
            title={
              <Link className="aw-row__link" to={askHref(ask)}>
                {ask.conversationName ?? (ask.conversationKind === 'dm' ? 'Direct message' : 'Conversation')}
              </Link>
            }
            actions={
              <StatusChip tone={ask.status === 'replied' ? 'success' : ask.status === 'pending' || ask.status === 'claimed' ? 'agent' : 'muted'}>
                {STATUS_WORDS[ask.status] ?? ask.status}
              </StatusChip>
            }
          />
        ))}
      </RowList>
    </Section>
  )
}
