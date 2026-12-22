import { useState, type FormEvent } from 'react'
import { useMutation, useQuery } from '@tanstack/react-query'

import { opQuery } from '../api/ops'
import { useWorkspaceId } from '../app/workspace'
import { automationKeys, createRule, updateRule, type RuleDraft } from '../automations/api'
import { ScheduleFields } from '../automations/ScheduleFields'
import type { Schedule } from '../automations/schedule'
import { getProjectConversationSidebar } from '../conversations/api'
import { openDm, useDirectOverview } from '../direct/api'
import { useWorkspaceProjects } from '../projects/hooks'
import { deviceTimeZone } from '../settings/timeZones'
import { Banner, Button, Dialog, SegmentedControl, SelectField, TextArea, TextField, actorKind, describeError, showToast } from '../ui'
import { listMembers } from '../team/api'
import { keptConversation, staysPut, type Job, type ReadyMade } from './jobModel'

type Place = 'dm' | 'channel'

/**
 * Sets up a standing job, or changes one: what to ask, who, when, and where
 * the answer lands. In your messages it lives in your own space; in a
 * project's channel it lives in that project, where its settings show it too.
 */
export function JobDialog({ job, onClose, onSaved, ready }: { job?: Job; onClose: () => void; onSaved: () => void; ready?: ReadyMade }) {
  const workspaceId = useWorkspaceId()
  const overview = useDirectOverview()
  const mine = useQuery({ ...opQuery('space_personal_get', {}), enabled: !job })
  const { query: projectsQuery, projects } = useWorkspaceProjects()
  const own = projects.filter((project) => project.kind !== 'personal')

  const [name, setName] = useState(job?.name ?? ready?.name ?? '')
  // Left alone, the words follow the project chosen; edited, they stay as written.
  const [written, setWritten] = useState<string | null>(job?.prompt ?? null)
  const [who, setWho] = useState(job?.asks?.id ?? '')
  const [place, setPlace] = useState<Place>(job && !job.space.yours ? 'channel' : 'dm')
  const [chosenProject, setProject] = useState(job && !job.space.yours ? job.space.id : '')
  const [chosenChannel, setChannel] = useState(job?.conversation?.id ?? '')
  const [schedule, setSchedule] = useState<Schedule>(() =>
    job
      ? ({ kind: 'schedule', ...job.schedule } as Schedule)
      : {
          kind: 'schedule',
          timezone: deviceTimeZone(),
          ...(ready?.schedule ?? { frequency: 'weekly' as const, every: 1, weekdays: [1, 2, 3, 4, 5], time: '09:00' }),
        },
  )
  const about = ready?.project ?? false
  const project = own.find((entry) => entry.id === chosenProject) ?? (about || place === 'channel' ? own[0] : undefined)
  const prompt = written ?? (ready?.prompt ?? '').replaceAll('{project}', project ? `“${project.name}”` : 'the project')

  const inChannel = place === 'channel' && project ? project.id : ''
  const channels = useQuery({ queryKey: automationKeys.channels(inChannel), queryFn: () => getProjectConversationSidebar(inChannel), enabled: Boolean(inChannel) })
  // A job keeps talking where it does until someone chooses another place: in
  // a group or thread this dialog doesn't offer, or a channel archived since.
  const kept = job?.conversation
  const fixed = staysPut(job)
  const open = channels.data?.channels.filter((channel) => !channel.archivedAt).map(({ id, name }) => ({ id, name })) ?? []
  const channelList = kept?.kind === 'channel' && channels.data && !open.some((entry) => entry.id === kept.id) ? [{ id: kept.id, name: kept.name ?? 'channel' }, ...open] : open
  const channel = channelList.find((entry) => entry.id === chosenChannel) ?? channelList[0]
  const members = useQuery({ queryKey: automationKeys.people(inChannel), queryFn: () => listMembers(inChannel), enabled: Boolean(inChannel) })

  const agents =
    place === 'dm'
      ? (overview.data?.people ?? []).filter((person) => actorKind(person.kind) === 'agent').map((person) => ({ id: person.id, name: person.displayName }))
      : (members.data?.members ?? [])
          .filter((member) => member.enabled && actorKind(member.actorKind ?? '') === 'agent')
          .map((member) => ({ id: member.actorId, name: member.displayName }))
  const agent = agents.find((entry) => entry.id === who) ?? (job ? undefined : agents[0])
  const agentsLoaded = place === 'dm' ? overview.isSuccess : members.isSuccess
  const failed = overview.error ?? projectsQuery.error ?? channels.error ?? members.error ?? mine.error

  const days = schedule.frequency !== 'weekly' || Boolean(schedule.weekdays?.length)
  const complete =
    Boolean(name.trim() && prompt.trim() && agent && schedule.time && days) &&
    (schedule.frequency !== 'monthly' || Boolean(schedule.monthDay)) &&
    (fixed || (place === 'dm' ? Boolean(job ?? mine.data) : Boolean(project && channel)))

  const save = useMutation({
    mutationFn: async () => {
      if (!agent) return
      const conversationId = keptConversation(job, agent.id) ?? (place === 'dm' ? await openDm(agent.id, workspaceId) : channel.id)
      const draft: RuleDraft = {
        name: name.trim(),
        trigger: schedule,
        conditions: {},
        actions: [{ kind: 'ask_agent', accountId: agent.id, conversationId, prompt: prompt.trim() }],
      }
      if (job) await updateRule(job.space.id, job, draft)
      else await createRule(place === 'dm' ? mine.data!.id : project!.id, { ...draft, enabled: true })
    },
    onSuccess: () => {
      showToast({ title: job ? 'Job saved' : 'Job set up', tone: 'success' })
      onSaved()
    },
  })
  const submit = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault()
    if (complete && !save.isPending) save.mutate()
  }

  return (
    <Dialog
      dirty={written !== (job?.prompt ?? null) || name !== (job?.name ?? ready?.name ?? '')}
      footer={
        <>
          <Button onClick={onClose} variant="secondary">
            Cancel
          </Button>
          <Button busy={save.isPending} disabled={!complete} type="submit" variant="primary">
            {job ? 'Save' : 'Set up'}
          </Button>
        </>
      }
      onClose={onClose}
      onSubmit={submit}
      open
      title={job ? 'Edit job' : 'New standing job'}
      width={560}
    >
      <TextField data-autofocus={!ready && !job ? true : undefined} label="Name" maxLength={100} onChange={(event) => setName(event.target.value)} required value={name} />
      {/* A job stays in the space it was made in, so only a new one asks. */}
      {job ? null : (
        <div className="aw-field">
          <span aria-hidden="true" className="aw-field__label">
            Where you’re answered
          </span>
          <SegmentedControl<Place>
            label="Where you’re answered"
            onChange={setPlace}
            options={[
              { value: 'dm', label: 'In your messages' },
              { value: 'channel', label: 'In a project’s channel' },
            ]}
            value={place}
          />
        </div>
      )}
      {(about && !job) || place === 'channel' ? (
        <div className="aw-rule-inline">
          <SelectField disabled={Boolean(job)} label="Project" onChange={(event) => setProject(event.target.value)} value={project?.id ?? ''}>
            {project ? null : <option value="">No projects yet</option>}
            {own.map((entry) => (
              <option key={entry.id} value={entry.id}>
                {entry.name}
              </option>
            ))}
          </SelectField>
          {place === 'channel' && !fixed ? (
            <SelectField label="Channel" onChange={(event) => setChannel(event.target.value)} value={channel?.id ?? ''}>
              {channelList.map((entry) => (
                <option key={entry.id} value={entry.id}>
                  #{entry.name}
                </option>
              ))}
            </SelectField>
          ) : null}
        </div>
      ) : null}
      {kept && fixed ? <p className="aw-job__where">{`Answered in the ${kept.kind === 'thread' ? 'thread' : 'group'}${kept.name ? ` “${kept.name}”` : ''}.`}</p> : null}
      {agentsLoaded && !agents.length ? (
        <Banner tone="info">{place === 'dm' ? 'There’s no agent you can message yet. Connect one from Agents first.' : 'No agent is in this project yet. Add one to it, or be answered in your messages.'}</Banner>
      ) : (
        <SelectField label="Who does it" onChange={(event) => setWho(event.target.value)} value={agent?.id ?? ''}>
          {agent ? null : <option value="">{agentsLoaded ? 'Choose an agent' : 'Loading…'}</option>}
          {agents.map((entry) => (
            <option key={entry.id} value={entry.id}>
              {entry.name}
            </option>
          ))}
        </SelectField>
      )}
      <TextArea
        hint="Sent as a message from you each time, so write it as you’d say it."
        label="What to do"
        maxLength={4000}
        onChange={(event) => setWritten(event.target.value)}
        required
        rows={5}
        value={prompt}
      />
      <ScheduleFields onChange={setSchedule} schedule={schedule} />
      {failed ? <Banner tone="danger">{describeError(failed).message}</Banner> : null}
      {save.error ? <Banner tone="danger">{describeError(save.error).message}</Banner> : null}
    </Dialog>
  )
}
