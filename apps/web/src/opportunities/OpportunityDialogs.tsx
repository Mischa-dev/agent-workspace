import { useState } from 'react'
import { useQuery } from '@tanstack/react-query'

import type { MemberLine } from '../api/generated/operations'
import { opQuery, useOp, type OpInput } from '../api/ops'
import { Banner, Button, DetailList, Dialog, ErrorState, ListSkeleton, SelectField, Switch, TextArea, TextField, describeError, formatDateTime, formatRelative } from '../ui'
import { EXECUTION, INTEREST, PERMISSION, STAGE_LABELS, TIMING, feedbackSummary, type Opportunity } from './opportunityModel'

const INVALIDATES = ['opportunity_list', 'opportunity_get'] as const

type Permission = (typeof PERMISSION)[number]['value']
type Respond = OpInput<'opportunity_respond'>

/**
 * Teach: write down, for someone in the space (usually an agent), something
 * you wish they had noticed or suggested. It goes on their agenda as an
 * example, private to the two of you unless shared.
 */
export function TeachDialog({ me, members, onClose, projectId }: { me?: string; members: MemberLine[]; onClose: () => void; projectId: string }) {
  // Agents first: they are who most often learns from this. Anyone else in the space can be taught.
  const choices = [...members].filter((member) => member.active && member.actorId !== me).sort((a, b) => Number(b.kind === 'agent') - Number(a.kind === 'agent') || a.name.localeCompare(b.name))
  // The first of them until someone is chosen: the members may still be loading when this opens.
  const [chosen, setChosen] = useState('')
  const holder = chosen || choices[0]?.actorId || ''
  const [title, setTitle] = useState('')
  const [why, setWhy] = useState('')
  const [permission, setPermission] = useState<Permission | ''>('')
  const [shared, setShared] = useState(false)
  const [problem, setProblem] = useState<string | null>(null)
  const teach = useOp('opportunity_teach', { invalidates: [...INVALIDATES] })
  const submit = async () => {
    setProblem(null)
    if (!holder) return setProblem('There is nobody else here to teach yet. Add an agent to the project first.')
    if (!title.trim()) return setProblem('Say what you wish they had brought up.')
    try {
      await teach.mutateAsync({
        spaceId: projectId,
        holder,
        title: title.trim(),
        why: why.trim() || null,
        permission: permission || null,
        private: !shared,
      })
      onClose()
    } catch (error) {
      setProblem(describeError(error).message)
    }
  }
  return (
    <Dialog
      dirty={Boolean(title || why)}
      footer={
        <>
          <Button onClick={onClose} variant="ghost">
            Cancel
          </Button>
          <Button busy={teach.isPending} type="submit" variant="primary">
            Teach
          </Button>
        </>
      }
      onClose={onClose}
      onSubmit={(event) => {
        event.preventDefault()
        void submit()
      }}
      open
      title="Teach"
    >
      {problem ? <Banner tone="danger">{problem}</Banner> : null}
      <SelectField label="Who" onChange={(event) => setChosen(event.target.value)} required value={holder}>
        {choices.map((member) => (
          <option key={member.actorId} value={member.actorId}>
            {member.name}
            {member.kind === 'agent' ? ' (agent)' : ''}
          </option>
        ))}
      </SelectField>
      <TextField
        autoFocus
        hint="Such as: Tell me when a pull request has waited on review for a day."
        label="I wish you’d brought up"
        maxLength={240}
        onChange={(event) => setTitle(event.target.value)}
        required
        value={title}
      />
      <TextArea hint="Optional. What to learn from it." label="Why it matters" maxLength={2000} onChange={(event) => setWhy(event.target.value)} rows={3} value={why} />
      <SelectField hint="Kept as your first feedback on it." label="Next time" onChange={(event) => setPermission(event.target.value as Permission | '')} value={permission}>
        <option value="">Not saying</option>
        {PERMISSION.map((option) => (
          <option key={option.value} value={option.value}>
            {option.label}
          </option>
        ))}
      </SelectField>
      <Switch checked={shared} description="Off, only you and who you teach see it." label="Share with the project" onChange={setShared} />
    </Dialog>
  )
}

/** Four-part feedback on one opportunity, plus a note. Every part is optional; at least one is needed. */
export function FeedbackDialog({ onClose, opportunity }: { onClose: () => void; opportunity: Opportunity }) {
  const [interest, setInterest] = useState('')
  const [timing, setTiming] = useState('')
  const [execution, setExecution] = useState('')
  const [permission, setPermission] = useState('')
  const [note, setNote] = useState('')
  const [problem, setProblem] = useState<string | null>(null)
  const respond = useOp('opportunity_respond', { invalidates: [...INVALIDATES] })
  const submit = async () => {
    setProblem(null)
    if (!interest && !timing && !execution && !permission && !note.trim()) return setProblem('Choose at least one, or write a note.')
    try {
      await respond.mutateAsync({
        opportunityId: opportunity.id,
        interest: (interest || null) as Respond['interest'],
        timing: (timing || null) as Respond['timing'],
        execution: (execution || null) as Respond['execution'],
        permission: (permission || null) as Respond['permission'],
        note: note.trim() || null,
      })
      onClose()
    } catch (error) {
      setProblem(describeError(error).message)
    }
  }
  const select = (label: string, value: string, onChange: (value: string) => void, options: readonly { value: string; label: string }[], hint?: string) => (
    <SelectField hint={hint} label={label} onChange={(event) => onChange(event.target.value)} value={value}>
      <option value="">Not saying</option>
      {options.map((option) => (
        <option key={option.value} value={option.value}>
          {option.label}
        </option>
      ))}
    </SelectField>
  )
  return (
    <Dialog
      dirty={Boolean(note)}
      footer={
        <>
          <Button onClick={onClose} variant="ghost">
            Cancel
          </Button>
          <Button busy={respond.isPending} type="submit" variant="primary">
            Send feedback
          </Button>
        </>
      }
      onClose={onClose}
      onSubmit={(event) => {
        event.preventDefault()
        void submit()
      }}
      open
      title={`Feedback on ${opportunity.title}`}
    >
      {problem ? <Banner tone="danger">{problem}</Banner> : null}
      {select('Worth bringing up?', interest, setInterest, INTEREST)}
      {select('Timing', timing, setTiming, TIMING)}
      {select('How it was done', execution, setExecution, EXECUTION)}
      {select('Next time', permission, setPermission, PERMISSION, 'What it may do with ones like this.')}
      <TextArea label="Note" maxLength={2000} onChange={(event) => setNote(event.target.value)} rows={3} value={note} />
    </Dialog>
  )
}

/** One opportunity in full: what it is, what it waits for, and its feedback. */
export function OpportunityDialog({
  id,
  names,
  onClose,
  onFeedback,
}: {
  id: string
  names: Map<string, string>
  onClose: () => void
  /** Left out when the viewer may not give feedback. */
  onFeedback?: (opportunity: Opportunity) => void
}) {
  const one = useQuery(opQuery('opportunity_get', { opportunityId: id }))
  const name = (account?: string | null) => (account ? (names.get(account) ?? 'Someone') : null)
  const opportunity = one.data
  return (
    <Dialog
      footer={
        opportunity ? (
          <>
            <Button onClick={onClose} variant="ghost">
              Close
            </Button>
            {onFeedback ? (
              <Button icon="star" onClick={() => onFeedback(opportunity)}>
                Give feedback
              </Button>
            ) : null}
          </>
        ) : null
      }
      onClose={onClose}
      open
      title={opportunity?.title ?? 'Opportunity'}
      width={560}
    >
      {one.isPending ? <ListSkeleton label="Loading the opportunity" rows={3} /> : null}
      {one.isError ? <ErrorState error={one.error} onRetry={() => void one.refetch()} title="The opportunity didn’t load" /> : null}
      {opportunity ? (
        <>
          {opportunity.detail ? <p className="aw-opps__text">{opportunity.detail}</p> : null}
          <DetailList
            items={[
              { label: 'Stage', value: STAGE_LABELS[opportunity.stage] },
              ...(opportunity.why ? [{ label: 'Why', value: opportunity.why }] : []),
              ...(opportunity.holderId ? [{ label: 'Agenda', value: name(opportunity.holderId) }] : []),
              ...(opportunity.forAccountId ? [{ label: 'For', value: name(opportunity.forAccountId) }] : []),
              { label: opportunity.origin === 'taught' ? 'Taught by' : 'Noticed by', value: name(opportunity.createdBy) },
              ...(opportunity.wait?.until ? [{ label: 'Waits until', value: formatDateTime(opportunity.wait.until) }] : []),
              ...(opportunity.wait?.event ? [{ label: 'Waits for', value: opportunity.wait.event }] : []),
              ...(opportunity.wait?.note ? [{ label: 'Waiting on', value: opportunity.wait.note }] : []),
              ...(opportunity.expiresAt ? [{ label: 'Expires', value: formatDateTime(opportunity.expiresAt) }] : []),
              ...(opportunity.outcome ? [{ label: 'Outcome', value: [opportunity.outcome.replace(/_/g, ' '), opportunity.outcomeNote].filter(Boolean).join(': ') }] : []),
              ...(opportunity.private ? [{ label: 'Seen by', value: 'Only who noticed it, whose agenda it is on and who it is for' }] : []),
            ]}
          />
          {opportunity.feedback?.length ? (
            <ul className="aw-opps__feedback">
              {opportunity.feedback.map((feedback) => (
                <li key={feedback.id}>
                  <strong>{name(feedback.by)}</strong> {feedbackSummary(feedback)}
                  {feedback.note ? <span className="aw-opps__note"> “{feedback.note}”</span> : null}
                  <span className="aw-opps__when"> · {formatRelative(feedback.createdAt)}</span>
                </li>
              ))}
            </ul>
          ) : null}
        </>
      ) : null}
    </Dialog>
  )
}
