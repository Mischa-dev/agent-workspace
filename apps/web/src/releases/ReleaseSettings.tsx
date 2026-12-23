import { useState, type FormEvent } from 'react'
import { useQuery } from '@tanstack/react-query'
import { Link } from 'react-router-dom'

import type { ReleaseListOutput } from '../api/generated/operations'
import { opQuery, useOp } from '../api/ops'
import { toastError } from '../app/mutations'
import { useWorkspaceId } from '../app/workspace'
import { hrefFor } from '../app/thingHref'
import { Banner, Button, ErrorState, Icon, ListSkeleton, Row, RowList, Section, SegmentedControl, StatusChip, TextField, describeError, formatFullDate, formatRelative, showToast } from '../ui'
import { failureWords, releaseLine, type FinishOn } from './releaseModel'
import './releases.css'

const CHOICES: { value: FinishOn; label: string }[] = [
  { value: 'live', label: 'When it’s live' },
  { value: 'merge', label: 'When it merges' },
  { value: 'off', label: 'Never' },
]

const WHAT: Record<FinishOn, string> = {
  live: 'A task in review closes once its pull request is merged and running where people use it.',
  merge: 'A task in review closes as soon as its pull request merges.',
  off: 'Someone closes each task by hand.',
}

/**
 * When a finished task closes by itself, where each repository says what is
 * live, and what the last versions that went live closed (AWD-353).
 */
export function ReleaseSettings({ projectId }: { projectId: string }) {
  const workspaceId = useWorkspaceId() ?? undefined
  const releases = useQuery(opQuery('release_list', { space: projectId, limit: 5 }, { workspaceId }))
  const choose = useOp('release_settings_set', { workspaceId, invalidates: ['release_list'] })
  if (releases.isPending) return <ListSkeleton label="Loading releases" rows={2} />
  if (releases.isError) return <ErrorState error={releases.error} onRetry={() => void releases.refetch()} title="Releases didn’t load" />
  const { finishOn, releases: last, sources } = releases.data
  return (
    <Section
      description={`${WHAT[finishOn]} One that waits on someone, is blocked or has open subtasks stays open.`}
      id="finished-tasks-heading"
      title="Closing finished tasks"
    >
      <SegmentedControl<FinishOn>
        label="When a finished task closes"
        onChange={(value) => choose.mutate({ space: projectId, finishOn: value }, { onError: (error) => toastError('The setting didn’t change', error) })}
        options={CHOICES}
        value={choose.isPending ? choose.variables.finishOn : finishOn}
      />
      {finishOn === 'live' ? (
        sources.length ? (
          <RowList label="Where each repository says what’s live">
            {sources.map((source) => (
              <SourceRow key={source.repositoryId} source={source} workspaceId={workspaceId} />
            ))}
          </RowList>
        ) : (
          <Banner tone="info">Connect a repository to this project first. Then say where it runs, and the app sees each deploy by itself.</Banner>
        )
      ) : null}
      {last.length ? (
        <>
          <h3 className="aw-releases__title">What went live</h3>
          <RowList label="What went live">
            {last.map((release) => (
              <Row
                key={release.id}
                leading={<Icon name="arrow-up" size={16} />}
                meta={
                  <span className="aw-row__metaline aw-wrap">
                    <span title={formatFullDate(release.liveAt)}>{formatRelative(release.liveAt)}</span>
                    {release.repository ? <span>{release.repository}</span> : null}
                    <span>{releaseLine(release)}</span>
                  </span>
                }
                title={release.name ?? release.commit?.slice(0, 7) ?? 'A new version'}
              >
                {release.tasks.length ? (
                  <ul className="aw-releases__tasks">
                    {release.tasks.map((task) => (
                      <li key={task.id}>
                        <Link to={hrefFor({ kind: 'task', id: task.id, spaceId: projectId })}>
                          {task.key} {task.title}
                        </Link>
                        {task.became === 'closed' ? <StatusChip tone="success">Closed</StatusChip> : null}
                      </li>
                    ))}
                  </ul>
                ) : null}
              </Row>
            ))}
          </RowList>
        </>
      ) : null}
    </Section>
  )
}

/** One repository: what runs now, and the address the app reads it from. */
function SourceRow({ source, workspaceId }: { source: ReleaseListOutput['sources'][number]; workspaceId?: string }) {
  const [editing, setEditing] = useState(false)
  const [address, setAddress] = useState(source.address ?? '')
  const save = useOp('release_address_set', {
    workspaceId,
    invalidates: ['release_list'],
    onSuccess: () => {
      setEditing(false)
      showToast({ tone: 'success', title: 'Saved. The app looks within five minutes' })
    },
  })
  const submit = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault()
    if (!save.isPending) save.mutate({ repository: source.repositoryId, address: address.trim() || null })
  }
  const failure = failureWords(source.failure)
  return (
    <Row
      actions={
        editing ? null : (
          <Button
            onClick={() => {
              setAddress(source.address ?? '')
              setEditing(true)
            }}
            size="sm"
          >
            {source.address ? 'Change' : 'Add address'}
          </Button>
        )
      }
      leading={<Icon name="repo" size={16} />}
      meta={
        <span className="aw-row__metaline aw-wrap">
          {source.liveCommit ? <span title={formatFullDate(source.liveSince)}>{source.liveCommit.slice(0, 7)} is live</span> : null}
          <span>{source.address ?? 'Doesn’t say what’s live yet'}</span>
          {source.checkedAt ? <span title={formatFullDate(source.checkedAt)}>Looked {formatRelative(source.checkedAt)}</span> : null}
        </span>
      }
      title={
        <span className="aw-row__titleline">
          {source.repository}
          {failure && !editing ? <StatusChip tone="warning">{failure}</StatusChip> : null}
        </span>
      }
    >
      {editing ? (
        <form className="aw-releases__form" onSubmit={submit}>
          <TextField
            autoFocus
            hint="A page that answers with the commit running now, as text or as JSON with a commit, sha or revision field. Empty to stop."
            label="Address"
            maxLength={2048}
            onChange={(event) => setAddress(event.target.value)}
            placeholder="https://example.com/version"
            type="url"
            value={address}
          />
          {save.error ? <Banner tone="danger">{describeError(save.error).message}</Banner> : null}
          <div className="aw-releases__buttons">
            <Button busy={save.isPending} size="sm" type="submit" variant="primary">
              Save
            </Button>
            <Button onClick={() => setEditing(false)} size="sm" variant="ghost">
              Cancel
            </Button>
          </div>
        </form>
      ) : null}
    </Row>
  )
}
