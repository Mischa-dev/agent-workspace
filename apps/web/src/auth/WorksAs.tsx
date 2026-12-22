import { useState, type FormEvent } from 'react'
import { useMutation, useQuery } from '@tanstack/react-query'

import { callOp, newRequestId, opQuery, type OpOutput } from '../api/ops'
import { useWorkspaceId } from '../app/workspace'
import { useWorkspaceProjects } from '../projects/hooks'
import {
  Avatar,
  Banner,
  Button,
  Checkbox,
  Dialog,
  Menu,
  TextField,
  describeError,
  showToast,
  type MenuEntry,
} from '../ui'
import { can } from './can'
import { useSession } from './session'

type AppAgent = OpOutput<'connected_app_agent_list'>['available'][number]
type Who = { name: string; agentConnectionId?: string }

/**
 * Who an app you connected works as (AWD-351): an agent of its own, an agent
 * you already have, or you. The app keeps its sign-in when it changes.
 */
export function WorksAs({
  app,
  onChanged,
}: {
  app: { id: string; clientName: string; actingAs: string; agentId: string | null }
  onChanged: () => Promise<unknown> | void
}) {
  const [making, setMaking] = useState(false)
  const session = useSession()
  const choices = useQuery({ ...opQuery('connected_app_agent_list', { appId: app.id }), staleTime: 30_000 })
  const change = useMutation({
    mutationFn: ({ agentConnectionId }: Who) =>
      callOp('connected_app_account_set', { appId: app.id, ...(agentConnectionId ? { agentConnectionId } : {}) }, { requestId: newRequestId() }),
    onSuccess: async (_, who) => {
      await onChanged()
      showToast({ tone: 'success', title: `${app.clientName} works as ${who.name} now` })
    },
  })
  const asYou = app.actingAs === 'you'
  const others = (choices.data?.available ?? []).filter((agent: AppAgent) => agent.accountId !== app.agentId)
  const items: MenuEntry[] = [
    ...(asYou ? [{ label: 'A new agent of its own', icon: 'plus' as const, onSelect: () => setMaking(true) }] : []),
    ...others.map((agent: AppAgent) => ({
      label: `${agent.name} (@${agent.handle})`,
      onSelect: () => change.mutate({ name: agent.name, agentConnectionId: agent.agentConnectionId }),
    })),
    ...(asYou ? [] : [...(others.length ? [{ separator: true as const }] : []), { label: 'You', onSelect: () => change.mutate({ name: 'you' }) }]),
  ]
  const name = asYou ? 'You' : app.actingAs
  return (
    <div className="aw-works-as" data-part="app-works-as">
      <span className="aw-works-as__label">Works as</span>
      <span className="aw-works-as__who">
        <Avatar
          kind={asYou ? 'person' : 'agent'}
          name={asYou ? (session.data?.user?.displayName ?? name) : name}
          seed={(asYou ? session.data?.user?.actorId : app.agentId) ?? app.id}
          size={20}
        />
        {name}
      </span>
      <Menu
        items={items}
        label={`Who ${app.clientName} works as`}
        trigger={
          <Button disabled={change.isPending || choices.isPending} size="sm" variant="ghost">
            {change.isPending ? 'Changing…' : 'Change'}
          </Button>
        }
      />
      {change.isError ? <Banner tone="danger">That didn’t change. {describeError(change.error).message}</Banner> : null}
      {making ? <OwnAgent app={app} onClose={() => setMaking(false)} onMade={onChanged} /> : null}
    </div>
  )
}

/** Gives an app that has worked as you an agent of its own. */
function OwnAgent({
  app,
  onClose,
  onMade,
}: {
  app: { id: string; clientName: string }
  onClose: () => void
  onMade: () => Promise<unknown> | void
}) {
  const workspaceId = useWorkspaceId() ?? undefined
  const session = useSession()
  const { projects } = useWorkspaceProjects()
  const [name, setName] = useState(app.clientName)
  const [letIn, setLetIn] = useState(true)
  // The same press tried again finds the agent the first one made.
  const [requestId] = useState(newRequestId)
  const mine = projects.filter((project) => can(project, 'members.manage'))
  const owner = session.data?.user?.actorId
  const make = useMutation({
    mutationFn: async () => {
      const made = await callOp(
        'agent_create',
        {
          displayName: name.trim(),
          ...(owner ? { ownerAccountId: owner } : {}),
          joins: letIn ? mine.map((project) => project.id).slice(0, 100) : [],
        },
        { workspaceId, requestId },
      )
      return callOp('connected_app_account_set', { appId: app.id, agentConnectionId: made.connectionId }, { requestId: newRequestId() })
    },
    onSuccess: async () => {
      await onMade()
      showToast({ tone: 'success', title: `${app.clientName} works as ${name.trim()} now` })
      onClose()
    },
  })
  const submit = (event: FormEvent) => {
    event.preventDefault()
    if (name.trim() && !make.isPending) make.mutate()
  }
  return (
    <Dialog
      description="From now on it signs its own work. What it wrote as you stays yours."
      footer={
        <>
          <Button onClick={onClose} variant="ghost">
            Cancel
          </Button>
          <Button busy={make.isPending} disabled={!name.trim()} type="submit" variant="primary">
            Give it an agent
          </Button>
        </>
      }
      onClose={onClose}
      onSubmit={submit}
      open
      title={`Give ${app.clientName} its own agent`}
    >
      <TextField label="Its name" maxLength={80} onChange={(event) => setName(event.target.value)} value={name} />
      {mine.length ? (
        <Checkbox
          checked={letIn}
          description={`${mine
            .slice(0, 5)
            .map((project) => project.name)
            .join(', ')}${mine.length > 5 ? ` and ${mine.length - 5} more` : ''}. Without it, add it to a project on its page.`}
          label={mine.length === 1 ? 'Let it into your project' : `Let it into your ${mine.length} projects`}
          onChange={setLetIn}
        />
      ) : null}
      {make.isError ? <Banner tone="danger">It didn’t change. {describeError(make.error).message}</Banner> : null}
    </Dialog>
  )
}
