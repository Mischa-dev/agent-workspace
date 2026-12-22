import { useCallback, useRef, useState, type FormEvent, type ReactNode } from 'react'
import { useQuery, useQueryClient } from '@tanstack/react-query'

import { invalidateOps, newRequestId, opQuery } from '../../api/ops'
import { queryKeys } from '../../api/queryKeys'
import { here } from '../../app/href'
import { useWorkspaceId } from '../../app/workspace'
import { useDirectOverview } from '../../direct/api'
import { Banner, Button, ButtonLink, SelectField, TextField, describeError } from '../../ui'
import { aboutHandle, addAgent, type Added } from './create'
import { Hello } from './Hello'
import { LinkComputer } from './LinkComputer'
import { computersOf, freeHandle, handleFrom, placeKey, type Place } from './model'
import { OtherWays, PlacePicker, PlacesLoading, type Pick } from './PlacePicker'
import './connect.css'

export type AddAgentProps = {
  /** A project the agent joins, beside the workspace. */
  spaceId?: string
  /** A name and what to tell it, when it's already known who it will be. */
  preset?: { name: string; handle?: string; instructions?: string; teammate?: string }
  /** The agent said hello. Called once. */
  onConnected?: (accountId: string) => void
  /**
   * The first agent is made: whoever passes this goes on with it from here,
   * its message to paste and its hello included, and nothing is said to it.
   */
  onMade?: (agent: Added) => void
  /** To what came before this, when something did. */
  onBack?: () => void
  /** Other ways to add one, under the first question and gone once one is being added. */
  others?: ReactNode
}

type Stage = 'pick' | 'link' | 'app' | 'hello'
/** Connect it by hand with a token; not a recipe, so never an app's id. */
const BY_HAND = ''

/**
 * Add an agent (AWD-351): pick what it is, name it, paste one line. It is
 * done when the agent has said hello. Only the body: the page or dialog
 * around it has the heading.
 */
export function AddAgent({ onBack, onConnected, onMade, others, preset, spaceId }: AddAgentProps) {
  const workspaceId = useWorkspaceId() ?? undefined
  const queryClient = useQueryClient()
  const [stage, setStage] = useState<Stage>('pick')
  const [picks, setPicks] = useState<Pick[]>([])
  const [added, setAdded] = useState<Added[]>([])
  const [answered, setAnswered] = useState<string[]>([])
  const [busy, setBusy] = useState(false)
  const [failure, setFailure] = useState<string | null>(null)
  const requests = useRef(new Map<string, string>())
  const overview = useDirectOverview()
  const hosts = useQuery({
    ...opQuery('host_list', {}, { workspaceId }),
    // A program installed a moment ago shows up by itself.
    refetchInterval: stage === 'pick' ? 5000 : false,
  })
  const computers = computersOf(hosts.data?.hosts ?? []).filter((computer) => computer.canManage)

  const taken = (others: Pick[]) =>
    new Set([...(overview.data?.people ?? []).map((person) => person.handle), ...others.map((pick) => pick.handle), ...added.map((agent) => agent.handle)])

  const change = (place: Place, next: Partial<Omit<Pick, 'place'>> | null) =>
    setPicks((current) => {
      const key = placeKey(place)
      const others = current.filter((pick) => placeKey(pick.place) !== key)
      if (!next) return others
      const known = current.find((pick) => placeKey(pick.place) === key)
      if (!known) {
        // The first one chosen is who they came to add.
        const named = preset && current.length === 0 && added.length === 0 ? preset : null
        const name = named?.name ?? place.name
        return [...current, { place, name, handle: freeHandle(named?.handle ?? handleFrom(name), taken(current)) }]
      }
      // The handle follows the name until someone types their own.
      const follows = known.handle === freeHandle(handleFrom(known.name), taken(others))
      const changed: Pick = {
        ...known,
        ...next,
        ...(next.name !== undefined && follows ? { handle: freeHandle(handleFrom(next.name), taken(others)) } : {}),
        error: null,
      }
      return current.map((pick) => (pick === known ? changed : pick))
    })

  /** The same agent tried again keeps its request, so it is only made once. */
  const requestFor = (key: string) => {
    const known = requests.current.get(key) ?? newRequestId()
    requests.current.set(key, known)
    return known
  }
  const refresh = () => {
    void invalidateOps(queryClient, ['host_list', 'agent_list'], workspaceId)
    void queryClient.invalidateQueries({ queryKey: queryKeys.direct })
    if (spaceId) void queryClient.invalidateQueries({ queryKey: queryKeys.externalAgents(spaceId) })
  }

  const goOn = (agents: Added[]) => (onMade ? onMade(agents[0]) : setStage('hello'))

  const addPicks = async (event: FormEvent) => {
    event.preventDefault()
    if (!picks.length || busy) return
    setBusy(true)
    setFailure(null)
    const made: Added[] = []
    const left: Pick[] = []
    for (const pick of picks) {
      try {
        const { hostAgentRef, hostId } = pick.place
        const first = pick === picks[0] && added.length === 0
        const agent = {
          name: pick.name,
          handle: pick.handle,
          setup: { computer: { hostId, hostAgentRef } },
          ...(first ? { instructions: preset?.instructions, teammate: preset?.teammate } : {}),
          spaceId,
        }
        made.push(await addAgent(agent, workspaceId, requestFor(`${placeKey(pick.place)}:${pick.name}:${pick.handle}`), !(first && onMade)))
      } catch (error) {
        const { message } = describeError(error)
        if (aboutHandle(error)) left.push({ ...pick, error: message })
        else {
          left.push(pick)
          setFailure(`${pick.name} wasn’t added. ${message}`)
        }
      }
    }
    setAdded((current) => [...current, ...made])
    setPicks(left)
    setBusy(false)
    refresh()
    if (!left.length) goOn([...added, ...made])
  }

  const done = useCallback(
    (accountId: string) => {
      setAnswered((current) => (current.includes(accountId) ? current : [...current, accountId]))
      void queryClient.invalidateQueries({ queryKey: queryKeys.direct })
    },
    [queryClient],
  )
  const told = useRef(false)
  const onDone = useCallback(
    (accountId: string) => {
      done(accountId)
      if (told.current) return
      told.current = true
      onConnected?.(accountId)
    },
    [done, onConnected],
  )
  const back = (
    <Button disabled={busy} icon="arrow-left" onClick={() => setStage('pick')} variant="ghost">
      Back
    </Button>
  )
  const leave = onBack ? (
    <Button disabled={busy} icon="arrow-left" onClick={onBack} variant="ghost">
      Back
    </Button>
  ) : null

  if (stage === 'hello') {
    const first = added.find((agent) => answered.includes(agent.accountId))
    return (
      <div className="aw-connect" data-part="add-agent" data-stage="hello">
        <ul className="aw-connect__added">
          {added.map((agent) => (
            <Hello added={agent} key={agent.accountId} onDone={onDone} />
          ))}
        </ul>
        <div className="aw-card__actions">
          {first ? (
            <ButtonLink icon="message" to={here(`/messages?to=${encodeURIComponent(first.accountId)}`)} variant="primary">
              Message {first.name}
            </ButtonLink>
          ) : null}
          {added.map((agent) =>
            added.length === 1 ? (
              <ButtonLink key={agent.accountId} to={here(`/messages/agents/${encodeURIComponent(agent.accountId)}`)} variant="ghost">
                Its settings
              </ButtonLink>
            ) : null,
          )}
        </div>
      </div>
    )
  }
  if (stage === 'link') {
    return (
      <div className="aw-connect" data-part="add-agent" data-stage="link">
        <LinkComputer onLinked={() => setStage('pick')} />
        <div className="aw-card__actions">{back}</div>
      </div>
    )
  }
  if (stage === 'app') {
    return (
      <div className="aw-connect" data-part="add-agent" data-stage="app">
        <InAnApp
          back={back}
          hello={!onMade}
          onAdded={(agent) => {
            setAdded((current) => [...current, agent])
            refresh()
            goOn([...added, agent])
          }}
          preset={preset}
          spaceId={spaceId}
          taken={taken([])}
        />
      </div>
    )
  }
  return (
    <>
      <form className="aw-connect" data-part="add-agent" data-stage="pick" onSubmit={(event) => void addPicks(event)}>
        {added.length ? <p role="status">{`${added.map((agent) => agent.name).join(', ')} ${added.length === 1 ? 'was' : 'were'} added.`}</p> : null}
        {hosts.data ? (
          computers.length ? <PlacePicker busy={busy} computers={computers} onChange={change} picks={picks} /> : null
        ) : (
          <PlacesLoading error={hosts.error} onRetry={() => void hosts.refetch()} />
        )}
        {failure ? <Banner tone="danger">{failure}</Banner> : null}
        {picks.length ? (
          <div className="aw-card__actions">
            <Button busy={busy} type="submit" variant="primary">
              {picks.length === 1 ? `Add ${picks[0].name.trim() || 'it'}` : `Add ${picks.length} agents`}
            </Button>
            {leave}
          </div>
        ) : hosts.data ? (
          <>
            <OtherWays first={!computers.length} onApp={() => setStage('app')} onLink={() => setStage('link')} />
            {leave ? <div className="aw-card__actions">{leave}</div> : null}
          </>
        ) : null}
      </form>
      {hosts.data && !picks.length ? others : null}
    </>
  )
}

/** Name it, say which app it is in, and get the message to paste there. */
function InAnApp({
  back,
  hello,
  onAdded,
  preset,
  spaceId,
  taken,
}: {
  back: ReactNode
  hello: boolean
  onAdded: (agent: Added) => void
  preset: AddAgentProps['preset']
  spaceId?: string
  taken: ReadonlySet<string>
}) {
  const workspaceId = useWorkspaceId() ?? undefined
  const recipes = useQuery({ ...opQuery('agent_recipe_list', {}, { workspaceId }), staleTime: Infinity })
  const [app, setApp] = useState<string | null>(null)
  const [name, setName] = useState(preset?.name ?? '')
  const [handle, setHandle] = useState<string | null>(preset?.handle ?? null)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<unknown>(null)
  const request = useRef<{ key: string; id: string } | null>(null)
  const apps = recipes.data?.recipes ?? []
  const chosen = app ?? apps[0]?.id ?? null
  const shownHandle = handle ?? freeHandle(handleFrom(name), taken)
  const submit = (event: FormEvent) => {
    event.preventDefault()
    if (busy || chosen === null) return
    const key = `${chosen}:${name}:${shownHandle}`
    if (request.current?.key !== key) request.current = { key, id: newRequestId() }
    setBusy(true)
    setError(null)
    addAgent(
      {
        name,
        handle: shownHandle,
        setup: chosen === BY_HAND ? null : { app: chosen },
        instructions: preset?.instructions,
        teammate: preset?.teammate,
        spaceId,
      },
      workspaceId,
      request.current.id,
      hello,
    )
      .then(onAdded, setError)
      .finally(() => setBusy(false))
  }
  const handleError = error && aboutHandle(error) ? describeError(error).message : undefined
  if (!recipes.data) return <PlacesLoading error={recipes.error} onRetry={() => void recipes.refetch()} />
  return (
    <form className="aw-connect__app" onSubmit={submit}>
      <TextField
        autoComplete="off"
        autoFocus
        disabled={busy}
        id="new-agent-name"
        label="Name"
        maxLength={80}
        onChange={(event) => setName(event.target.value)}
        required
        value={name}
      />
      <TextField
        autoComplete="off"
        disabled={busy}
        error={handleError}
        hint="People call it by this."
        id="new-agent-handle"
        label="Handle"
        maxLength={32}
        onChange={(event) => setHandle(event.target.value)}
        prefix="@"
        required
        spellCheck={false}
        value={shownHandle}
      />
      <SelectField
        disabled={busy}
        hint="An app that only runs while it’s open answers only then. On a linked computer it’s kept awake."
        id="new-agent-app"
        label="App"
        onChange={(event) => setApp(event.target.value)}
        value={chosen ?? BY_HAND}
      >
        {apps.map((recipe) => (
          <option key={recipe.id} value={recipe.id}>
            {recipe.title}
          </option>
        ))}
        <option value={BY_HAND}>I’ll connect it myself with a token</option>
      </SelectField>
      {error && !handleError ? <Banner tone="danger">{`It wasn’t added. ${describeError(error).message}`}</Banner> : null}
      <div className="aw-card__actions">
        <Button busy={busy} type="submit" variant="primary">
          {name.trim() ? `Add ${name.trim()}` : 'Add it'}
        </Button>
        {back}
      </div>
    </form>
  )
}
