import { useState, type ReactNode } from 'react'
import { useQuery, useQueryClient } from '@tanstack/react-query'

import { callOp, invalidateOps, opQuery, useOp, type OpInput, type OpOutput } from '../../api/ops'
import { useWorkspaceId } from '../../app/workspace'
import { Banner, Button, Dialog, Section, SelectField, describeError, formatFullDate, formatRelative } from '../../ui'
import type { Added } from '../connect/create'
import { Hello } from '../connect/Hello'
import { LinkComputer } from '../connect/LinkComputer'
import { computersOf, type Place } from '../connect/model'
import { OtherWays, PlacePicker, PlacesLoading } from '../connect/PlacePicker'
import './controls.css'

type Settings = OpOutput<'agent_settings_get'>

/**
 * Where an agent runs (AWD-351), in one sentence, with what is wrong there
 * when something is, and moving it somewhere else. Only for whoever manages it.
 */
export function AgentConnection({ check, settings }: { /** The steps to its first answer, which say when its computer is away. */ check?: ReactNode; settings: Settings }) {
  const workspaceId = useWorkspaceId() ?? undefined
  const [moving, setMoving] = useState(false)
  const [waiting, setWaiting] = useState<Added | null>(null)
  const hello = useOp('agent_hello_ask', {
    workspaceId,
    invalidates: ['agent_settings_get'],
    onSuccess: (hello) =>
      setWaiting({ accountId: settings.agent, name: settings.displayName, handle: settings.handle, link: null, token: null, missing: null, hello }),
  })
  const on = settings.runsOn
  if (!on) return null
  const name = settings.displayName
  const { trouble, words } = whereWords(name, on, settings.lastSeenAt ?? null)
  const nowhere = on.kind === 'nothing'
  const uncalled = on.kind === 'app' && on.startCall?.set === false
  return (
    <Section title="Where it runs">
      <div className="aw-runson" data-part="agent-connection" data-kind={on.kind}>
        <p title={settings.lastSeenAt ? `Last in touch ${formatFullDate(settings.lastSeenAt)}` : undefined}>{words}</p>
        {trouble && (on.problem || !check) ? <Banner tone="warning">{trouble}</Banner> : null}
        {waiting ? null : check}
        {waiting ? (
          <ul className="aw-connect__added">
            <Hello added={waiting} onDone={() => undefined} />
          </ul>
        ) : null}
        {hello.isError ? <Banner tone="danger">{`We couldn’t say hello to it. ${describeError(hello.error).message}`}</Banner> : null}
        <div className="aw-card__actions">
          <Button onClick={() => setMoving(true)} variant={nowhere ? 'primary' : 'secondary'}>
            {nowhere ? 'Set it up' : 'Run it somewhere else'}
          </Button>
          {uncalled && !waiting ? (
            <Button
              onClick={() =>
                setWaiting({ accountId: settings.agent, name, handle: settings.handle, link: null, token: null, missing: null, hello: null })
              }
              variant="primary"
            >
              Set up its start call
            </Button>
          ) : null}
          {nowhere || uncalled || waiting ? null : (
            <Button busy={hello.isPending} onClick={() => hello.mutate({ agent: settings.agent })} variant="ghost">
              Check it answers
            </Button>
          )}
        </div>
      </div>
      {moving ? (
        <MoveDialog
          onClose={() => setMoving(false)}
          onMoved={(added) => {
            setMoving(false)
            setWaiting(added)
          }}
          settings={settings}
        />
      ) : null}
    </Section>
  )
}

function whereWords(name: string, on: NonNullable<Settings['runsOn']>, lastSeenAt: string | null): { words: string; trouble: string | null } {
  const program = on.program && on.program !== on.name && on.program !== name ? ` in ${on.program}` : ''
  if (on.kind === 'computer') {
    const trouble = on.problem
      ? `${on.name} says: ${on.problem}`
      : on.inTouch
        ? null
        : `${on.name} isn’t in touch, so ${name} can’t hear anyone. What you send waits until it’s back.`
    return { words: `${name} runs on ${on.name}${program}. The workspace keeps it awake.`, trouble }
  }
  if (on.kind === 'host') return { words: `${on.name} starts ${name} whenever it’s asked.`, trouble: on.inTouch ? null : `${on.name} isn’t in touch.` }
  if (on.kind === 'app') {
    if (on.startCall?.set) return { words: `${name} runs in ${on.name}, which the workspace starts whenever it’s asked.`, trouble: on.startCall.problem ? `The last call didn’t go through: ${on.startCall.problem.replace(/\.$/, '')}.` : null }
    if (on.startCall) return { words: `${name} is signed in from ${on.name}, and only runs when it’s called.`, trouble: `Nothing here calls ${name} yet, so it only hears you while someone is using it there.` }
    const seen = !on.inTouch && lastSeenAt ? `, last in touch ${formatRelative(lastSeenAt)}` : ''
    return { words: `${name} signs in by itself from ${on.name}${seen}. It hears you while it’s running there.`, trouble: null }
  }
  return { words: `${name} isn’t set up anywhere yet.`, trouble: null }
}

/** Set the same agent up somewhere else. Its name, history and settings stay; its earlier sign-in stops. */
function MoveDialog({ onClose, onMoved, settings }: { onClose: () => void; onMoved: (added: Added) => void; settings: Settings }) {
  const workspaceId = useWorkspaceId() ?? undefined
  const queryClient = useQueryClient()
  const [stage, setStage] = useState<'pick' | 'link' | 'app'>('pick')
  const [place, setPlace] = useState<Place | null>(null)
  const [app, setApp] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<unknown>(null)
  const hosts = useQuery({ ...opQuery('host_list', {}, { workspaceId }), refetchInterval: stage === 'pick' ? 5000 : false })
  const recipes = useQuery({ ...opQuery('agent_recipe_list', {}, { workspaceId }), enabled: stage === 'app', staleTime: Infinity })
  const computers = computersOf(hosts.data?.hosts ?? []).filter((computer) => computer.canManage)
  const apps = recipes.data?.recipes ?? []
  const chosen = app ?? apps[0]?.id ?? null
  const setup: OpInput<'agent_place_set'>['setup'] | null =
    stage === 'app' ? (chosen ? { app: chosen } : null) : place ? { computer: { hostId: place.hostId, hostAgentRef: place.hostAgentRef } } : null
  const move = async () => {
    if (!setup || busy) return
    setBusy(true)
    setError(null)
    try {
      const moved = await callOp('agent_place_set', { agent: settings.agent, setup }, { workspaceId })
      let missing: string | null = null
      let hello: Added['hello'] = null
      try {
        hello = await callOp('agent_hello_ask', { agent: settings.agent }, { workspaceId })
      } catch (reason) {
        missing = `We couldn’t say hello to it. ${describeError(reason).message}`
      }
      await invalidateOps(queryClient, ['agent_settings_get', 'host_list'], workspaceId)
      onMoved({ accountId: settings.agent, name: settings.displayName, handle: settings.handle, link: moved.link ?? null, token: null, missing, hello })
    } catch (reason) {
      setError(reason)
      setBusy(false)
    }
  }
  return (
    <Dialog
      description={settings.runsOn?.kind === 'nothing' ? undefined : 'It keeps its name, history and settings. Where it runs now, it’s signed out at once.'}
      footer={
        <>
          <Button data-autofocus disabled={busy} onClick={stage === 'pick' ? onClose : () => setStage('pick')}>
            {stage === 'pick' ? 'Cancel' : 'Back'}
          </Button>
          {stage === 'link' ? null : (
            <Button busy={busy} disabled={!setup} type="submit" variant="primary">
              {stage === 'app' ? 'Make its message' : 'Run it there'}
            </Button>
          )}
        </>
      }
      onClose={onClose}
      onSubmit={(event) => {
        event.preventDefault()
        void move()
      }}
      open
      title={`Where should ${settings.displayName} run?`}
      width={560}
    >
      <div className="aw-connect">
        {stage === 'link' ? <LinkComputer onLinked={() => setStage('pick')} /> : null}
        {stage === 'pick' ? (
          hosts.data ? (
            <>
              {computers.length ? (
                <PlacePicker
                  busy={busy}
                  computers={computers}
                  onChange={(next, change) => setPlace(change ? next : null)}
                  picks={place ? [{ place, name: settings.displayName, handle: settings.handle }] : []}
                  single
                />
              ) : null}
              {place ? null : <OtherWays first={!computers.length} onApp={() => setStage('app')} onLink={() => setStage('link')} />}
            </>
          ) : (
            <PlacesLoading error={hosts.error} onRetry={() => void hosts.refetch()} />
          )
        ) : null}
        {stage === 'app' ? (
          recipes.data ? (
            <SelectField
              hint="An app that only runs while it’s open answers only then. On a linked computer it’s kept awake."
              id="move-agent-app"
              label="App"
              onChange={(event) => setApp(event.target.value)}
              value={chosen ?? ''}
            >
              {apps.map((recipe) => (
                <option key={recipe.id} value={recipe.id}>
                  {recipe.title}
                </option>
              ))}
            </SelectField>
          ) : (
            <PlacesLoading error={recipes.error} onRetry={() => void recipes.refetch()} />
          )
        ) : null}
        {error ? <Banner tone="danger">{`It wasn’t moved. ${describeError(error).message}`}</Banner> : null}
      </div>
    </Dialog>
  )
}
