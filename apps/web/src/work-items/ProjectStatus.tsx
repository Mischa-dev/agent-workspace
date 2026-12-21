import { lazy, Suspense, useState, type FormEvent } from 'react'
import { useQuery } from '@tanstack/react-query'

import { opQuery, useOp } from '../api/ops'
import { toastError } from '../app/mutations'
import { useWorkspaceId } from '../app/workspace'
import { Banner, Button, Dialog, SegmentedControl, Section, StatusChip, TextArea, TextField, describeError, showToast } from '../ui'
import { DatePicker, formatDateLabel } from '../ui/pickers'
import { relativeDay } from '../ui/time'
import { AskAgentDialog } from '../pieces/AskAgentDialog'
import { HEALTHS, freshText, healthTone, type Health, type OfferedUpdate } from './projectStatusModel'
import { UpdateLine } from './UpdateLine'
import './projectStatus.css'

const Markdown = lazy(() => import('../ui/markdown').then((module) => ({ default: module.Markdown })))

/**
 * A project's status on its home (T1.43): its health, target date and lead,
 * its latest update, and a way to post the next one. A health nobody has
 * looked at in two weeks steps back to "Was on track", since it says how the
 * project was; an update an agent offers waits here to be posted, changed or
 * turned down (AWD-353).
 */
export default function ProjectStatus({ projectId, projectName }: { projectId: string; projectName?: string }) {
  const workspaceId = useWorkspaceId() ?? undefined
  const status = useQuery({ ...opQuery('space_status_get', { spaceId: projectId }, { workspaceId }), staleTime: 30_000 })
  const setStatus = useOp('space_status_set', { workspaceId, invalidates: ['space_status_get'] })
  const [posting, setPosting] = useState<{ offer?: OfferedUpdate } | null>(null)
  const [asking, setAsking] = useState(false)
  const data = status.data
  if (!data) return null
  const canUpdate = Boolean(data.canUpdate)
  if (!canUpdate && !data.health && !data.targetDate && !data.lead && !data.latestUpdate) return null
  const setTarget = (targetDate: string | null) =>
    setStatus.mutate(
      { spaceId: projectId, targetDate: targetDate ?? '', expectedVersion: data.version },
      { onError: (error) => showToast({ title: 'The target date didn’t change', description: describeError(error).message, tone: 'danger' }) },
    )

  return (
    <Section
      actions={
        canUpdate ? (
          <>
            {data.old && !data.offer ? (
              <Button onClick={() => setAsking(true)} size="sm" variant="ghost">
                Ask for a fresh one
              </Button>
            ) : null}
            <Button icon="plus" onClick={() => setPosting({})} size="sm" variant="secondary">
              Post update
            </Button>
          </>
        ) : null
      }
      id="overview-status"
      title="Status"
    >
      <div className="aw-project-status">
        <div className="aw-project-status__facts">
          {/* A chip names a health someone set; no update yet is said once, below. */}
          {!data.health ? null : data.old ? (
            <span className="aw-project-status__fact">
              Was {(data.healthLabel ?? data.health).toLocaleLowerCase()}, {relativeDay(data.healthAt)}
            </span>
          ) : (
            <StatusChip tone={healthTone(data.health)}>{data.healthLabel ?? data.health}</StatusChip>
          )}
          {canUpdate ? (
            <DatePicker disabled={setStatus.isPending} label="Target date" onChange={setTarget} placeholder="No target date" prefix="Target" value={data.targetDate ?? null} />
          ) : data.targetDate ? (
            <span className="aw-project-status__fact">Target {formatDateLabel(data.targetDate)}</span>
          ) : null}
          {data.lead ? <span className="aw-project-status__fact">Lead: {data.lead.name}</span> : null}
        </div>
        {data.offer ? <OfferedUpdateCard offer={data.offer} onEdit={() => setPosting({ offer: data.offer ?? undefined })} projectId={projectId} workspaceId={workspaceId} /> : null}
        {data.latestUpdate ? (
          <UpdateLine showHealth={false} spaceId={projectId} update={data.latestUpdate} />
        ) : (
          <p className="aw-project-status__empty">No updates yet. An update says how the project is going and sets its health.</p>
        )}
      </div>
      {posting ? <PostUpdateDialog current={data.health as Health | undefined} offer={posting.offer} onClose={() => setPosting(null)} projectId={projectId} workspaceId={workspaceId} /> : null}
      {asking ? <AskAgentDialog onClose={() => setAsking(false)} text={freshText(projectName)} title="Ask for a fresh update" /> : null}
    </Section>
  )
}

/** An update an agent wrote and offers: post it as it is, change it first, or turn it down. */
function OfferedUpdateCard({ offer, onEdit, projectId, workspaceId }: { offer: OfferedUpdate; onEdit: () => void; projectId: string; workspaceId?: string }) {
  const post = useOp('space_status_update_create', {
    workspaceId,
    invalidates: ['space_status_get', 'initiative_list'],
    onSuccess: () => showToast({ title: 'Update posted', tone: 'success' }),
  })
  const decline = useOp('space_status_update_cancel', { workspaceId, invalidates: ['space_status_get'] })
  const busy = post.isPending || decline.isPending
  return (
    <div aria-label="An update to post" className="aw-card aw-project-offer" role="group">
      <div className="aw-project-offer__head">
        <span className="aw-project-status__fact">
          {offer.offeredBy?.name ?? 'Someone'} offers this update, {relativeDay(offer.offeredAt)}
        </span>
        <StatusChip tone={healthTone(offer.health)}>{offer.healthLabel}</StatusChip>
      </div>
      <Suspense fallback={<p>{offer.text}</p>}>
        <Markdown className="aw-project-offer__text" source={offer.text} />
      </Suspense>
      <div className="aw-project-offer__actions">
        <Button
          busy={post.isPending}
          disabled={busy}
          onClick={() => post.mutate({ spaceId: projectId, health: offer.health, text: offer.text }, { onError: (error) => toastError('The update wasn’t posted', error) })}
          size="sm"
          variant="primary"
        >
          Post it
        </Button>
        <Button disabled={busy} onClick={onEdit} size="sm">
          Edit first
        </Button>
        <Button
          busy={decline.isPending}
          disabled={busy}
          onClick={() => decline.mutate({ spaceId: projectId }, { onError: (error) => toastError('It’s still offered', error) })}
          size="sm"
          variant="ghost"
        >
          Dismiss
        </Button>
      </div>
    </div>
  )
}

function PostUpdateDialog({
  current,
  offer,
  onClose,
  projectId,
  workspaceId,
}: {
  current?: Health
  /** The offered update it starts from. */
  offer?: OfferedUpdate
  onClose: () => void
  projectId: string
  workspaceId?: string
}) {
  const [health, setHealth] = useState<Health>((offer?.health as Health | undefined) ?? current ?? 'on_track')
  const [title, setTitle] = useState('')
  const [text, setText] = useState(offer?.text ?? '')
  const post = useOp('space_status_update_create', {
    workspaceId,
    invalidates: ['space_status_get', 'initiative_list'],
    onSuccess: () => {
      showToast({ title: 'Update posted', tone: 'success' })
      onClose()
    },
  })
  const submit = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault()
    if (!text.trim() || post.isPending) return
    post.mutate({ spaceId: projectId, health, text: text.trim(), ...(title.trim() ? { title: title.trim() } : {}) })
  }
  return (
    <Dialog
      dirty={text !== (offer?.text ?? '') || Boolean(title)}
      footer={
        <>
          <Button onClick={onClose} variant="secondary">
            Cancel
          </Button>
          <Button busy={post.isPending} disabled={!text.trim()} type="submit" variant="primary">
            Post update
          </Button>
        </>
      }
      onClose={onClose}
      onSubmit={submit}
      open
      title="Post an update"
    >
      <SegmentedControl<Health> label="How it’s going" onChange={setHealth} options={HEALTHS.map((entry) => ({ ...entry }))} value={health} />
      <TextArea
        data-autofocus
        hint="What moved, what’s next, what’s in the way. It goes in a thread in the project’s chat."
        label="Update"
        maxLength={8000}
        onChange={(event) => setText(event.target.value)}
        required
        rows={6}
        value={text}
      />
      <TextField label="Title" maxLength={120} onChange={(event) => setTitle(event.target.value)} placeholder="Update, with today’s date" value={title} />
      {post.error ? <Banner tone="danger">{describeError(post.error).message}</Banner> : null}
    </Dialog>
  )
}
