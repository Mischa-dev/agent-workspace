import { useState, type FormEvent } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { Link } from 'react-router-dom'

import { ConnectionCheck } from '../agents/ConnectionCheck'
import { useAssistant } from '../agents/assistant'
import { useConnectionCheck } from '../agents/useConnectionCheck'
import { callOp, opQuery } from '../api/ops'
import { queryKeys } from '../api/queryKeys'
import { getDirectOverview, directQueryKey } from '../direct/api'
import { createExternalAgentSetupLink, listExternalAgents, listSetupRecipes, setupMessage } from '../external-agents/api'
import { OneTimeValue } from '../settings/OneTimeValue'
import { workspaceSettingsHref } from '../settings/paths'
import { Avatar, Banner, Button, ErrorState, Icon, ListSkeleton, SelectField, TextField, describeError, formatTime } from '../ui'
import { onboardingKeys, type FirstAgent, type Onboarding } from './api'

export type Later = { busy: boolean; onLater: (step: 'agent' | 'hello') => void }

/** What someone pastes into the agent's app: shown once, and only here. */
type Message = { accountId: string; app: string; text: string; expiresAt: string }

/** Where the agent runs when nobody has to install anything. */
const HERE = 'here'
/** The choice that isn't one of the ready-made ones. */
const OWN = 'own'

const HANDLE = /^[a-z0-9][a-z0-9_-]{1,31}$/

/** A handle to start from: "Code Helper" becomes "code-helper". */
function handleFor(name: string) {
  return name
    .trim()
    .toLowerCase()
    .replace(/[^a-z0-9_]+/g, '-')
    .replace(/^[^a-z0-9]+|-+$/g, '')
    .slice(0, 32)
}

/** A one-time message that hands the agent its token, for the app it runs in. */
async function newMessage(workspaceId: string, accountId: string, app: string): Promise<Message> {
  const { workspaceSpaceId } = await getDirectOverview(workspaceId)
  const { connections } = await listExternalAgents(workspaceSpaceId)
  const connection = connections.find((candidate) => candidate.actorId === accountId && candidate.status === 'active')
  if (!connection) throw new Error('Make its setup message from the agent’s settings.')
  const { setupLink } = await createExternalAgentSetupLink(workspaceSpaceId, connection.id, connection.version, app)
  if (!setupLink) throw new Error('No setup message was made. Try again.')
  return { accountId, app, text: setupMessage(connection.handle, setupLink.url), expiresAt: setupLink.expiresAt }
}

/**
 * Step two: bring in an agent. Pick one that comes with a job or name your
 * own, say where it runs, and paste one message there. The step ticks
 * itself when the agent connects.
 */
export function FirstAgentStep({
  agent,
  later,
  onboarding,
  onMade,
  onNext,
}: {
  /** The agent the path is about, once there is one. */
  agent: FirstAgent | null
  later: Later
  onboarding: Onboarding
  onMade: (agent: FirstAgent) => void
  onNext: () => void
}) {
  const [message, setMessage] = useState<Message | null>(null)
  const [another, setAnother] = useState(false)
  if (agent && !another) {
    return (
      <Arriving
        agent={agent}
        later={later}
        message={message?.accountId === agent.accountId ? message : null}
        onAnother={onboarding.canAddAgents ? () => setAnother(true) : undefined}
        onMessage={setMessage}
        onNext={onNext}
        organizationId={onboarding.organizationId}
      />
    )
  }
  if (!onboarding.canAddAgents) {
    return (
      <>
        <h2 className="aw-onboarding__title" id="onboarding-step-title">
          Your first agent
        </h2>
        <p className="aw-onboarding__says">Nobody has added an agent here yet. Ask a workspace admin to add one; it shows up here when they do.</p>
        <div className="aw-onboarding__actions">
          <Button busy={later.busy} onClick={() => later.onLater('agent')}>
            Go on without one
          </Button>
        </div>
      </>
    )
  }
  return (
    <PickAgent
      later={later}
      onMade={(made, itsMessage) => {
        if (made) onMade(made)
        setMessage(itsMessage)
        setAnother(false)
      }}
      onboarding={onboarding}
    />
  )
}

function PickAgent({
  later,
  onMade,
  onboarding,
}: {
  later: Later
  onMade: (made: FirstAgent | null, message: Message | null) => void
  onboarding: Onboarding
}) {
  const workspaceId = onboarding.organizationId
  const queryClient = useQueryClient()
  const teammates = useQuery({ ...opQuery('teammate_list', {}, { workspaceId }), staleTime: 60_000 })
  const recipes = useQuery({
    queryKey: queryKeys.agentRecipes(workspaceId),
    queryFn: () => listSetupRecipes(workspaceId),
    staleTime: Infinity,
  })
  const assistant = useAssistant()
  // The workspace's own model runs an agent with nothing to install, so it leads when it's there.
  const hosted = assistant.data?.ready && assistant.data.hostId ? { host: assistant.data.hostId, offerId: assistant.data.offerId } : null
  const [picked, setPicked] = useState<string | null>(null)
  const [typedName, setTypedName] = useState('')
  const [typedHandle, setTypedHandle] = useState<string | null>(null)
  const [typedPlace, setPlace] = useState<string | null>(null)
  // One request for this form: trying again after an unclear answer finds the agent the first try made.
  const [requestId] = useState(() => crypto.randomUUID())
  const apps = recipes.data ?? []
  const place = typedPlace ?? (hosted ? HERE : (apps[0]?.id ?? 'other'))
  const choice = picked ?? teammates.data?.teammates[0]?.id ?? OWN
  const teammate = teammates.data?.teammates.find((candidate) => candidate.id === choice) ?? null
  const name = teammate ? teammate.name : typedName.trim()
  const handle = teammate ? teammate.handle : (typedHandle ?? handleFor(typedName))
  const ready = Boolean(name) && HANDLE.test(handle)

  const add = useMutation({
    mutationFn: async (): Promise<{ accountId?: string | null; message: Message | null }> => {
      const as = teammate ? { teammate: teammate.id } : {}
      if (place === HERE && hosted) {
        const { accountId } = await callOp('agent_offer_start', { ...hosted, name, ...as }, { workspaceId, requestId })
        return { accountId, message: null }
      }
      const made = await callOp('agent_create', { displayName: name, handle, ...as }, { workspaceId, requestId })
      return { accountId: made.accountId, message: await newMessage(workspaceId, made.accountId, place) }
    },
    onSuccess: async ({ accountId, message }) => {
      await queryClient.invalidateQueries({ queryKey: onboardingKeys.workspace(workspaceId) })
      onMade(accountId ? { accountId, name, handle, teammate: teammate?.id ?? null, connected: false, conversationId: null } : null, message)
    },
    // The agent may be made even when its message wasn't; the path shows it if so.
    onError: () => void queryClient.invalidateQueries({ queryKey: onboardingKeys.workspace(workspaceId) }),
    onSettled: () => void queryClient.invalidateQueries({ queryKey: directQueryKey }),
  })
  const submit = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault()
    if (ready && !add.isPending) add.mutate()
  }

  if (teammates.isPending || assistant.isPending || recipes.isPending) return <ListSkeleton avatars label="Loading agents" rows={4} />
  if (teammates.isError) {
    return <ErrorState error={teammates.error} onRetry={() => void teammates.refetch()} title="The agents didn’t load" />
  }
  return (
    <form className="aw-onboarding__form" onSubmit={submit}>
      <h2 className="aw-onboarding__title" id="onboarding-step-title">
        Your first agent
      </h2>
      <fieldset className="aw-pick" data-part="agent-picker" disabled={add.isPending}>
        <legend className="aw-sr-only">Which agent</legend>
        {teammates.data.teammates.map((candidate) => (
          <label className="aw-pick__one" key={candidate.id}>
            <input checked={choice === candidate.id} name="first-agent" onChange={() => setPicked(candidate.id)} type="radio" />
            <Avatar kind="agent" name={candidate.name} seed={candidate.id} size={40} />
            <span className="aw-pick__words">
              <strong>{candidate.name}</strong>
              <span>{candidate.summary}</span>
            </span>
          </label>
        ))}
        <label className="aw-pick__one">
          <input checked={choice === OWN} name="first-agent" onChange={() => setPicked(OWN)} type="radio" />
          <span aria-hidden="true" className="aw-pick__blank">
            <Icon name="plus" size={18} />
          </span>
          <span className="aw-pick__words">
            <strong>One of my own</strong>
            <span>An agent you already run, or a new one with a job you give it later.</span>
          </span>
        </label>
      </fieldset>
      {choice === OWN ? (
        <div className="aw-onboarding__pair">
          <TextField
            disabled={add.isPending}
            id="first-agent-name"
            label="Its name"
            maxLength={80}
            onChange={(event) => setTypedName(event.target.value)}
            placeholder="e.g. Mara"
            required
            value={typedName}
          />
          <TextField
            disabled={add.isPending}
            error={handle && !HANDLE.test(handle) ? 'Use 2 to 32 lowercase letters, digits, - or _.' : undefined}
            hint="What people type to mention it."
            id="first-agent-handle"
            label="Handle"
            maxLength={32}
            onChange={(event) => setTypedHandle(event.target.value.toLowerCase())}
            prefix="@"
            required
            spellCheck={false}
            value={handle}
          />
        </div>
      ) : null}
      <SelectField
        disabled={add.isPending}
        hint={place === HERE ? 'It starts right away, with nothing to install.' : 'You get one message to paste there. The agent does the rest.'}
        id="first-agent-place"
        label="Where it runs"
        onChange={(event) => setPlace(event.target.value)}
        value={place}
      >
        {hosted ? <option value={HERE}>Here, on this workspace’s model</option> : null}
        {apps.map((app) => (
          <option key={app.id} value={app.id}>
            {app.title}
          </option>
        ))}
        {apps.length ? null : <option value="other">Another app</option>}
      </SelectField>
      {!hosted && onboarding.canManageWorkspace ? (
        <p className="aw-onboarding__says">
          No app to run it in?{' '}
          <Link to={`${workspaceSettingsHref('runs')}#suggestions`}>Give this workspace a model</Link> and it runs here instead.
        </p>
      ) : null}
      {add.isError ? <Banner tone="danger">{`${name} wasn’t added. ${describeError(add.error).message}`}</Banner> : null}
      <div className="aw-onboarding__actions">
        <Button busy={add.isPending} disabled={!ready} type="submit" variant="primary">
          {name ? `Add ${name}` : 'Add agent'}
        </Button>
        <Button busy={later.busy} onClick={() => later.onLater('agent')} variant="ghost">
          Later
        </Button>
      </div>
    </form>
  )
}

/** The agent is made and hasn't answered yet: its one-time message, and what it's waiting for. */
function Arriving({
  agent,
  later,
  message,
  onAnother,
  onMessage,
  onNext,
  organizationId,
}: {
  agent: FirstAgent
  later: Later
  message: Message | null
  onAnother?: () => void
  onMessage: (message: Message | null) => void
  onNext: () => void
  organizationId: string
}) {
  const recipes = useQuery({
    queryKey: queryKeys.agentRecipes(organizationId),
    queryFn: () => listSetupRecipes(organizationId),
    staleTime: Infinity,
  })
  const [picked, setPicked] = useState<string | null>(null)
  const [asking, setAsking] = useState(false)
  // One just added isn't the one the server names while another is connected, so its own check says when it is in.
  const reach = useConnectionCheck(agent.accountId).data?.reach
  const connected = agent.connected || Boolean(reach && reach !== 'never_connected' && reach !== 'off')
  const app = picked ?? recipes.data?.[0]?.id ?? 'other'
  const place = message && message.app !== 'other' ? recipes.data?.find((recipe) => recipe.id === message.app)?.title : null
  const make = useMutation({
    mutationFn: () => newMessage(organizationId, agent.accountId, app),
    onSuccess: (made) => {
      setAsking(false)
      onMessage(made)
    },
  })
  return (
    <>
      <div className="aw-onboarding__who">
        <Avatar kind="agent" name={agent.name} seed={agent.accountId} size={56} />
        <div>
          <h2 className="aw-onboarding__title" id="onboarding-step-title">
            {connected ? `${agent.name} is connected` : `Connect ${agent.name}`}
          </h2>
          <span className="aw-onboarding__handle">@{agent.handle}</span>
        </div>
      </div>
      {!connected && message ? (
        <OneTimeValue
          copyLabel="Copy message"
          icon="link"
          onDone={() => onMessage(null)}
          title={`Paste this in ${place ?? 'the agent’s app'}`}
          value={message.text}
        >
          Send it as a message there, and {agent.name} sets itself up. It works once, until {formatTime(message.expiresAt)}, and
          can’t be shown again after you close it.
        </OneTimeValue>
      ) : null}
      <ConnectionCheck accountId={agent.accountId} name={agent.name} onNewSetupMessage={() => setAsking(true)} />
      {!connected && !message && asking ? (
        <form
          className="aw-onboarding__again"
          onSubmit={(event) => {
            event.preventDefault()
            if (!make.isPending) make.mutate()
          }}
        >
          <SelectField
            disabled={make.isPending}
            error={make.isError ? describeError(make.error).message : undefined}
            hint="This gives it a new token. The old one stops working."
            id="first-agent-app"
            label="Where it runs"
            onChange={(event) => setPicked(event.target.value)}
            value={app}
          >
            {(recipes.data ?? [{ id: 'other', title: 'Another app' }]).map((recipe) => (
              <option key={recipe.id} value={recipe.id}>
                {recipe.title}
              </option>
            ))}
          </SelectField>
          <Button busy={make.isPending} type="submit">
            Make the message
          </Button>
        </form>
      ) : null}
      <div className="aw-onboarding__actions">
        {connected ? (
          <Button onClick={onNext} variant="primary">
            Say hi
          </Button>
        ) : message || asking ? null : (
          <Button onClick={() => setAsking(true)}>
            New setup message
          </Button>
        )}
        {onAnother ? (
          <Button onClick={onAnother} variant="ghost">
            Add a different one
          </Button>
        ) : null}
        {connected ? null : (
          <Button busy={later.busy} onClick={() => later.onLater('agent')} variant="ghost">
            Later
          </Button>
        )}
      </div>
    </>
  )
}
