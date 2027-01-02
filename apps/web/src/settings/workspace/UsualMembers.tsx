import { useState, type FormEvent } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'

import { callOp, opKey, opQuery, type OpOutput } from '../../api/ops'
import { toastError } from '../../app/mutations'
import { ActorTag, Avatar, Banner, Button, Row, RowList, Section, SelectField, actorKind, describeLoadError } from '../../ui'
import type { WorkspaceMember } from './api'

type UsualMember = OpOutput<'usual_member_list'>['members'][number]
type Role = 'member' | 'viewer'

/**
 * Who every new project starts with (AWD-272). Whoever makes a project sees
 * the list and can leave people out; projects that are already there never
 * change because of it.
 */
export function UsualMembers({ agentsOn, members, workspaceId }: { agentsOn: boolean; members: WorkspaceMember[]; workspaceId: string }) {
  const queryClient = useQueryClient()
  const usual = useQuery(opQuery('usual_member_list', {}, { workspaceId }))
  const [account, setAccount] = useState('')
  const [role, setRole] = useState<Role>('member')
  const keep = (answer: OpOutput<'usual_member_list'>) => queryClient.setQueryData(opKey('usual_member_list', {}, workspaceId), answer)
  const set = useMutation({
    mutationFn: (input: { account: string; name: string; role: Role }) =>
      callOp('usual_member_set', { account: input.account, role: input.role }, { workspaceId }),
    onSuccess: keep,
    onError: (error, input) => toastError(`New projects won’t start with ${input.name} yet`, error),
  })
  const remove = useMutation({
    mutationFn: (member: UsualMember) => callOp('usual_member_remove', { account: member.accountId }, { workspaceId }),
    onSuccess: keep,
    onError: (error, member) => toastError(`${member.name} wasn’t taken off the list`, error),
  })
  const listed = usual.data?.members ?? []
  const addable = members
    .filter((member) => member.enabled && !listed.some((entry) => entry.accountId === member.actorId))
    .sort((left, right) => left.displayName.localeCompare(right.displayName))
  const chosen = addable.find((member) => member.actorId === account)
  const add = (event: FormEvent) => {
    event.preventDefault()
    if (!chosen) return
    set.mutate({ account: chosen.actorId, name: chosen.displayName, role }, { onSuccess: () => setAccount('') })
  }

  return (
    <Section
      description={
        agentsOn
          ? 'People and agents every new project starts with. Whoever makes the project can leave any of them out. Projects you already have don’t change.'
          : 'People every new project starts with. Whoever makes the project can leave any of them out. Projects you already have don’t change.'
      }
      id="usual-members-heading"
      title="Added to new projects"
    >
      {usual.isError ? (
        <Banner onRetry={() => void usual.refetch()} title="The list didn’t load." tone="danger">
          {describeLoadError(usual.error)}
        </Banner>
      ) : null}
      {listed.length ? (
        <RowList label="Added to new projects">
          {listed.map((member) => (
            <Row
              actions={
                <>
                  <SelectField
                    aria-label={`Role for ${member.name} in new projects`}
                    className="aw-field--inline"
                    disabled={set.isPending}
                    onChange={(event) => set.mutate({ account: member.accountId, name: member.name, role: event.target.value as Role })}
                    value={member.role}
                  >
                    <option value="member">Member</option>
                    <option value="viewer">Viewer</option>
                  </SelectField>
                  <Button
                    aria-label={`Stop adding ${member.name} to new projects`}
                    disabled={remove.isPending}
                    icon="circle-minus"
                    onClick={() => remove.mutate(member)}
                    size="sm"
                    variant="ghost"
                  >
                    Stop adding
                  </Button>
                </>
              }
              key={member.accountId}
              leading={<Avatar kind={actorKind(member.kind) === 'agent' ? 'agent' : 'person'} name={member.name} seed={member.accountId} size={32} />}
              meta={`@${member.handle}`}
              title={
                <span className="aw-row__titleline">
                  {member.name}
                  {actorKind(member.kind) === 'agent' && <ActorTag kind="agent" />}
                </span>
              }
            />
          ))}
        </RowList>
      ) : null}
      {usual.data ? (
        <form className="aw-inline-form" onSubmit={add}>
          <SelectField
            id="usual-member"
            label={agentsOn ? 'Person or agent' : 'Person'}
            onChange={(event) => setAccount(event.target.value)}
            value={chosen?.actorId ?? ''}
          >
            <option value="">Choose a member</option>
            {addable.map((member) => (
              <option key={member.actorId} value={member.actorId}>
                {member.displayName} (@{member.handle})
              </option>
            ))}
          </SelectField>
          <SelectField id="usual-member-role" label="Role" onChange={(event) => setRole(event.target.value as Role)} value={role}>
            <option value="member">Member</option>
            <option value="viewer">Viewer</option>
          </SelectField>
          <Button busy={set.isPending && set.variables?.account === account} disabled={!chosen} type="submit">
            Add to new projects
          </Button>
        </form>
      ) : null}
      {agentsOn ? (
        <p className="aw-quiet">An agent in a project can be mentioned there. Who it answers is set on the agent’s own page.</p>
      ) : null}
    </Section>
  )
}
