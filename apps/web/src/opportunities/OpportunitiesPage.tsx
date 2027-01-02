import { useEffect, useMemo, useState } from 'react'
import { useQuery } from '@tanstack/react-query'
import { Link, useParams } from 'react-router-dom'

import { opQuery, useOp } from '../api/ops'
import { thingHref } from '../app/thingHref'
import { toastError } from '../app/toastError'
import { can } from '../auth/can'
import { useAuthenticatedSession } from '../auth/session'
import { useProjectExperience } from '../experience/layout'
import { ProjectPageError, ProjectPageLoading } from '../projects/ProjectPageStates'
import { useProject } from '../projects/hooks'
import { useShellPage } from '../shell/shellStore'
import {
  Button,
  EmptyState,
  ErrorState,
  Icon,
  IconButton,
  ListSkeleton,
  Menu,
  PageHeader,
  Row,
  RowList,
  Section,
  SegmentedControl,
  StatusChip,
  formatRelative,
  showToast,
  type MenuEntry,
} from '../ui'
import { FeedbackDialog, OpportunityDialog, TeachDialog } from './OpportunityDialogs'
import { MOVE_LABELS, STAGE_LABELS, canMoveTo, groupAgenda, nextStages, type Opportunity, type Stage } from './opportunityModel'
import './opportunities.css'

type Tab = 'agenda' | 'taught' | 'closed'

const INVALIDATES = ['opportunity_list', 'opportunity_get'] as const

/**
 * A space's opportunities: the agenda (what was suggested, what is being
 * looked into, what waits, what to look at again, what was only noticed),
 * what people taught, and what is closed. Any account's opportunities show
 * here; Teach writes one down for an agent.
 */
export function OpportunitiesPage() {
  const { projectId = '' } = useParams()
  const project = useProject(projectId)
  const me = useAuthenticatedSession().user.actorId
  const experience = useProjectExperience(projectId)
  const [tab, setTab] = useState<Tab>('agenda')
  const [teaching, setTeaching] = useState(false)
  const [open, setOpen] = useState<string | null>(null)
  const [rating, setRating] = useState<Opportunity | null>(null)
  const list = useQuery({
    ...opQuery('opportunity_list', {
      spaceId: projectId,
      ...(tab === 'taught' ? { origin: 'taught' as const, includeClosed: true } : {}),
      ...(tab === 'closed' ? { stages: ['dismissed', 'done', 'promoted', 'expired'] as Stage[] } : {}),
      limit: 200,
    }),
    enabled: Boolean(projectId),
  })
  const members = useQuery({ ...opQuery('space_member_list', { projectId, limit: 200 }), enabled: Boolean(projectId) })
  const names = useMemo(() => new Map((members.data?.members ?? []).map((member) => [member.actorId, member.name])), [members.data])
  // An agent connected since the members were read (nothing announces that) is asked for by name once.
  const { dataUpdatedAt: namedAt, isSuccess: named, refetch: readNames } = members
  const stranger = named && list.dataUpdatedAt > namedAt && (list.data?.opportunities ?? []).some((one) => !names.has(one.createdBy) || (one.holderId && !names.has(one.holderId)))
  useEffect(() => {
    if (stranger) void readNames()
  }, [readNames, stranger])
  const update = useOp('opportunity_update', { invalidates: [...INVALIDATES] })
  const promote = useOp('opportunity_promote', { invalidates: [...INVALIDATES] })

  useShellPage({ project: project.data })
  if (project.isPending) return <ProjectPageLoading label="Loading opportunities" />
  if (project.isError) return <ProjectPageError error={project.error} onRetry={() => void project.refetch()} />
  if (!experience.shows('area.opportunities')) return <EmptyState icon="star" title="Opportunities are hidden in this project’s layout" />

  const writable = !project.data.archivedAt && can(project.data, 'tasks.suggest')
  const makesTasks = writable && can(project.data, 'tasks.create')
  const opportunities = list.data?.opportunities ?? []

  const move = async (opportunity: Opportunity, stage: Stage) => {
    try {
      await update.mutateAsync({ opportunityId: opportunity.id, stage, expectedVersion: opportunity.version })
      const back = opportunity.stage
      showToast({
        title: `${MOVE_LABELS[stage].replace(/ it$/, '')}: ${opportunity.title}`,
        // An expired one can't be put back to expired: only the server expires.
        onUndo: canMoveTo(back) ? () => update.mutateAsync({ opportunityId: opportunity.id, stage: back }) : undefined,
      })
    } catch (error) {
      toastError('The opportunity didn’t move', error)
    }
  }

  const makeTask = async (opportunity: Opportunity) => {
    try {
      const made = await promote.mutateAsync({ opportunityId: opportunity.id })
      showToast({ title: `Made ${made.taskKey}`, tone: 'success', link: { label: 'Open task', href: thingHref('task', made.taskId) } })
    } catch (error) {
      toastError('The task wasn’t made', error)
    }
  }

  const actions = (opportunity: Opportunity): MenuEntry[] => [
    ...nextStages(opportunity.stage).map((stage) => ({ label: MOVE_LABELS[stage], onSelect: () => void move(opportunity, stage) })),
    ...(opportunity.closed || !makesTasks ? [] : [{ label: opportunity.private ? 'Make a task everyone here sees' : 'Make a task', icon: 'checklist' as const, onSelect: () => void makeTask(opportunity) }]),
    { label: 'Give feedback', icon: 'star' as const, onSelect: () => setRating(opportunity) },
  ]

  const row = (opportunity: Opportunity) => {
    const holder = opportunity.holderId ? names.get(opportunity.holderId) : null
    const teacher = opportunity.origin === 'taught' ? names.get(opportunity.createdBy) : null
    const meta = [
      holder ? `On ${holder}’s agenda` : null,
      teacher ? `Taught by ${teacher}` : null,
      opportunity.wait?.until ? `Comes back ${formatRelative(opportunity.wait.until)}` : opportunity.wait?.note || null,
      opportunity.kind || null,
      opportunity.private ? 'Private' : null,
      `changed ${formatRelative(opportunity.updatedAt)}`,
    ]
      .filter(Boolean)
      .join(' · ')
    return (
      <Row
        actions={
          writable ? (
            <Menu items={actions(opportunity)} label={`Actions for ${opportunity.title}`} trigger={<IconButton icon="more" label={`Actions for ${opportunity.title}`} size="sm" tooltip={false} />} />
          ) : null
        }
        aside={
          opportunity.stage === 'suggested' ? (
            <StatusChip tone="warning">{opportunity.forAccountId && opportunity.forAccountId !== me ? 'Suggested' : 'Needs you'}</StatusChip>
          ) : opportunity.closed ? (
            <StatusChip tone="muted">{STAGE_LABELS[opportunity.stage]}</StatusChip>
          ) : null
        }
        key={opportunity.id}
        leading={<Icon name={opportunity.origin === 'taught' ? 'bookmark' : 'star'} size={18} />}
        meta={meta}
        title={
          <button className="aw-opps__title" onClick={() => setOpen(opportunity.id)} type="button">
            {opportunity.title}
          </button>
        }
      >
        {opportunity.taskId ? (
          <Link className="aw-opps__task" to={thingHref('task', opportunity.taskId)}>
            Open its task
          </Link>
        ) : null}
      </Row>
    )
  }

  const groups = tab === 'agenda' ? groupAgenda(opportunities) : [{ id: tab, title: tab === 'taught' ? 'Taught' : 'Closed', items: opportunities }]

  return (
    <div className="aw-page aw-opps">
      <PageHeader
        actions={
          writable ? (
            <Button icon="bookmark" onClick={() => setTeaching(true)} variant="primary">
              Teach
            </Button>
          ) : null
        }
        icon="star"
        title="Opportunities"
      />
      <SegmentedControl
        label="Show"
        onChange={setTab}
        options={[
          { value: 'agenda', label: 'Agenda' },
          { value: 'taught', label: 'Taught' },
          { value: 'closed', label: 'Closed' },
        ]}
        value={tab}
      />
      {list.isPending ? <ListSkeleton label="Loading opportunities" rows={4} /> : null}
      {list.isError ? <ErrorState error={list.error} onRetry={() => void list.refetch()} title="Opportunities didn’t load" /> : null}
      {list.isSuccess && opportunities.length === 0 ? (
        <EmptyState
          action={
            writable && tab !== 'closed' ? (
              <Button icon="bookmark" onClick={() => setTeaching(true)}>
                Teach
              </Button>
            ) : null
          }
          icon="star"
          title={tab === 'closed' ? 'Nothing closed yet' : tab === 'taught' ? 'Nothing taught yet' : 'Nothing on the agenda'}
        >
          {tab === 'closed'
            ? 'Dismissed, done, expired and promoted opportunities show here.'
            : 'Agents note what might be worth doing here, before it is a task. Teach one by writing down something you wish it had brought up.'}
        </EmptyState>
      ) : null}
      {groups.map((group) =>
        groups.length > 1 || tab === 'agenda' ? (
          <Section key={group.id} title={group.title}>
            <RowList label={group.title}>{group.items.map(row)}</RowList>
          </Section>
        ) : (
          <RowList key={group.id} label={group.title}>
            {group.items.map(row)}
          </RowList>
        ),
      )}
      {teaching ? <TeachDialog me={me} members={members.data?.members ?? []} onClose={() => setTeaching(false)} projectId={projectId} /> : null}
      {open ? (
        <OpportunityDialog
          id={open}
          names={names}
          onClose={() => setOpen(null)}
          onFeedback={
            writable
              ? (opportunity) => {
                  setOpen(null)
                  setRating(opportunity)
                }
              : undefined
          }
        />
      ) : null}
      {rating ? <FeedbackDialog onClose={() => setRating(null)} opportunity={rating} /> : null}
    </div>
  )
}
