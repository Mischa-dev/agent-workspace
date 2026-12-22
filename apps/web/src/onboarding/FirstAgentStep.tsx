import { useState, type FormEvent } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { Link } from 'react-router-dom'

import { ConnectionCheck } from '../agents/ConnectionCheck'
import { useAssistant } from '../agents/assistant'
import { AddAgent } from '../agents/connect/AddAgent'
import { tokenSettings } from '../agents/connect/model'
import { useConnectionCheck } from '../agents/useConnectionCheck'
import { callOp, opQuery, type OpOutput } from '../api/ops'
import { directQueryKey } from '../direct/api'
import { setupMessage } from '../external-agents/api'
import { OneTimeValue } from '../settings/OneTimeValue'
import { workspaceSettingsHref } from '../settings/paths'
import { Avatar, Banner, Button, ErrorState, Icon, ListSkeleton, SelectField, describeError, formatTime } from '../ui'
import { onboardingKeys, type FirstAgent, type Onboarding } from './api'

export type Later = { busy: boolean; onLater: (step: 'agent' | 'hello') => void }

type Teammate = OpOutput<'teammate_list'>['teammates'][number]

/** What someone pastes where the agent runs: shown once, and only here. */
type Message = { accountId: string; text: string } & ({ kind: 'link'; app: string; expiresAt: string } | { kind: 'token' })

/** The choice that isn't one of the ready-made ones. */
const OWN = 'own'

/**
 * Step two: bring in an agent. Pick one that comes with a job or your own,
 * then where it runs: here, on a linked computer, or in an app that takes
 * one pasted message. The step ticks itself when the agent connects.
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
        onMade(made)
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
  onMade: (made: FirstAgent, message: Message | null) => void
  onboarding: Onboarding
}) {
  const workspaceId = onboarding.organizationId
  const queryClient = useQueryClient()
  const teammates = useQuery({ ...opQuery('teammate_list', {}, { workspaceId }), staleTime: 60_000 })
  const assistant = useAssistant()
  // The workspace's own model runs an agent with nothing to install, so it leads when it's there.
  const hosted = assistant.data?.ready && assistant.data.hostId ? { host: assistant.data.hostId, offerId: assistant.data.offerId } : null
  const [picked, setPicked] = useState<string | null>(null)
  const [placing, setPlacing] = useState(false)
  // One request for this form: trying again after an unclear answer finds the agent the first try made.
  const [requestId] = useState(() => crypto.randomUUID())
  const choice = picked ?? teammates.data?.teammates[0]?.id ?? OWN
  const teammate = teammates.data?.teammates.find((candidate) => candidate.id === choice) ?? null
  const made = (agent: Pick<FirstAgent, 'accountId' | 'name' | 'handle'>, message: Message | null) => {
    void queryClient.invalidateQueries({ queryKey: onboardingKeys.workspace(workspaceId) })
    onMade({ ...agent, teammate: teammate?.id ?? null, connected: false, conversationId: null }, message)
  }

  const start = useMutation({
    mutationFn: async ({ on, one }: { on: NonNullable<typeof hosted>; one: Teammate }) => {
      const { accountId } = await callOp('agent_offer_start', { ...on, name: one.name, teammate: one.id }, { workspaceId, requestId })
      return accountId ? { accountId, name: one.name, handle: one.handle } : null
    },
    onSuccess: (agent) => {
      if (agent) made(agent, null)
      else void queryClient.invalidateQueries({ queryKey: onboardingKeys.workspace(workspaceId) })
    },
    onSettled: () => void queryClient.invalidateQueries({ queryKey: directQueryKey }),
  })
  const here = teammate && hosted ? { on: hosted, one: teammate } : null
  const submit = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault()
    if (start.isPending) return
    if (here) start.mutate(here)
    else setPlacing(true)
  }

  if (teammates.isPending || assistant.isPending) return <ListSkeleton avatars label="Loading agents" rows={4} />
  if (teammates.isError) {
    return <ErrorState error={teammates.error} onRetry={() => void teammates.refetch()} title="The agents didn’t load" />
  }
  if (placing) {
    return (
      <>
        <h2 className="aw-onboarding__title" id="onboarding-step-title">
          {teammate ? `Where should ${teammate.name} run?` : 'Where does your agent run?'}
        </h2>
        <AddAgent
          onCancel={() => setPlacing(false)}
          onMade={({ accountId, handle, link, name, token }) =>
            made(
              { accountId, name, handle },
              link
                ? { kind: 'link', accountId, app: link.app, text: setupMessage(handle, link.url), expiresAt: link.expiresAt }
                : token
                  ? { kind: 'token', accountId, text: tokenSettings(handle, token) }
                  : null,
            )
          }
          preset={teammate ? { name: teammate.name, handle: teammate.handle, teammate: teammate.id } : undefined}
        />
      </>
    )
  }
  return (
    <form className="aw-onboarding__form" onSubmit={submit}>
      <h2 className="aw-onboarding__title" id="onboarding-step-title">
        Your first agent
      </h2>
      <fieldset className="aw-pick" data-part="agent-picker" disabled={start.isPending}>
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
            <span>An agent you already use, on your computer or in an app.</span>
          </span>
        </label>
      </fieldset>
      {here ? <p className="aw-onboarding__says">It runs here, on this workspace’s model. There’s nothing to install.</p> : null}
      {start.isError ? <Banner tone="danger">{`${teammate?.name ?? 'It'} wasn’t added. ${describeError(start.error).message}`}</Banner> : null}
      <div className="aw-onboarding__actions">
        <Button busy={start.isPending} type="submit" variant="primary">
          {here ? `Add ${here.one.name}` : 'Choose where it runs'}
        </Button>
        {here ? (
          <Button disabled={start.isPending} onClick={() => setPlacing(true)}>
            Run it somewhere else
          </Button>
        ) : null}
        <Button busy={later.busy} onClick={() => later.onLater('agent')} variant="ghost">
          Later
        </Button>
      </div>
      {!hosted && onboarding.canManageWorkspace ? (
        <p className="aw-onboarding__says">
          Nowhere to run one? <Link to={`${workspaceSettingsHref('runs')}#suggestions`}>Give this workspace a model</Link> and it runs
          here instead.
        </p>
      ) : null}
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
  const recipes = useQuery({ ...opQuery('agent_recipe_list', {}, { workspaceId: organizationId }), staleTime: Infinity })
  const apps = recipes.data?.recipes ?? []
  const [picked, setPicked] = useState<string | null>(null)
  const [asking, setAsking] = useState(false)
  // One just added isn't the one the server names while another is connected, so its own check says when it is in.
  const reach = useConnectionCheck(agent.accountId).data?.reach
  const connected = agent.connected || Boolean(reach && reach !== 'never_connected' && reach !== 'off')
  const app = picked ?? apps[0]?.id
  const place = message?.kind === 'link' && message.app !== 'other' ? apps.find((recipe) => recipe.id === message.app)?.title : null
  const make = useMutation({
    mutationFn: async (app: string): Promise<Message> => {
      const { link } = await callOp('agent_place_set', { agent: agent.accountId, setup: { app } }, { workspaceId: organizationId })
      if (!link) throw new Error('No setup message was made. Try again.')
      return { kind: 'link', accountId: agent.accountId, app: link.app, text: setupMessage(agent.handle, link.url), expiresAt: link.expiresAt }
    },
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
          copyLabel={message.kind === 'link' ? 'Copy message' : 'Copy settings'}
          icon={message.kind === 'link' ? 'link' : 'key'}
          onDone={() => onMessage(null)}
          title={message.kind === 'link' ? `Paste this in ${place ?? 'the agent’s app'}` : `How ${agent.name} signs in`}
          value={message.text}
        >
          {message.kind === 'link' ? (
            <>
              Send it as a message there, and {agent.name} sets itself up. It works once, until {formatTime(message.expiresAt)}, and
              can’t be shown again after you close it.
            </>
          ) : (
            <>
              Give these to the agent and keep them private. They can’t be shown again after you close this.{' '}
              <a href="/connect.md" rel="noreferrer" target="_blank">
                How to connect it
              </a>
            </>
          )}
        </OneTimeValue>
      ) : null}
      <ConnectionCheck accountId={agent.accountId} name={agent.name} onNewSetupMessage={() => setAsking(true)} />
      {!connected && !message && asking ? (
        <form
          className="aw-onboarding__again"
          onSubmit={(event) => {
            event.preventDefault()
            if (app && !make.isPending) make.mutate(app)
          }}
        >
          <SelectField
            disabled={make.isPending}
            error={make.isError ? describeError(make.error).message : undefined}
            hint="This gives it a new token. The old one stops working."
            id="first-agent-app"
            label="Where it runs"
            onChange={(event) => setPicked(event.target.value)}
            value={app ?? ''}
          >
            {apps.map((recipe) => (
              <option key={recipe.id} value={recipe.id}>
                {recipe.title}
              </option>
            ))}
          </SelectField>
          <Button busy={make.isPending} disabled={!app} type="submit">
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
