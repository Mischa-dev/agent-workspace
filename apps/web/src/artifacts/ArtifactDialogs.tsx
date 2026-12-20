import { useQuery, useQueryClient } from '@tanstack/react-query'
import { useState, type FormEvent } from 'react'

import { isApiError } from '../api/errors'
import type { ArtifactAudience, ArtifactCollected, ArtifactView } from '../api/generated/operations'
import { callOp, invalidateOps, opQuery } from '../api/ops'
import { Banner, Button, Dialog, SegmentedControl, SelectField, TextArea, TextField, describeError, showToast } from '../ui'
import { artifactKeys } from './keys'
import { audienceLine } from './model'

const READS = ['artifact_get', 'artifact_list', 'artifact_history'] as const

/** Changes an artifact's title and the line under it. */
export function RenameArtifactDialog({ artifact, onClose }: { artifact: ArtifactView; onClose: () => void }) {
  const [title, setTitle] = useState(artifact.title)
  const [summary, setSummary] = useState(artifact.summary ?? '')
  const [busy, setBusy] = useState(false)
  const [failed, setFailed] = useState<string | null>(null)
  const client = useQueryClient()
  const save = async (event: FormEvent) => {
    event.preventDefault()
    setBusy(true)
    setFailed(null)
    try {
      await callOp('artifact_update', { artifactId: artifact.id, title: title.trim(), summary: summary.trim() })
      await invalidateOps(client, [...READS])
      onClose()
    } catch (error) {
      setFailed(describeError(error).message)
    } finally {
      setBusy(false)
    }
  }
  return (
    <Dialog
      dirty={title !== artifact.title || summary !== (artifact.summary ?? '')}
      footer={
        <>
          <Button onClick={onClose}>Cancel</Button>
          <Button busy={busy} disabled={!title.trim()} type="submit" variant="primary">
            Save
          </Button>
        </>
      }
      onClose={onClose}
      onSubmit={(event) => void save(event)}
      open
      title="Rename artifact"
    >
      {failed ? <Banner tone="danger">{failed}</Banner> : null}
      <TextField autoFocus label="Title" maxLength={200} onChange={(event) => setTitle(event.target.value)} required value={title} />
      <TextArea hint="One line on what it is for. Optional." label="Summary" maxLength={500} onChange={(event) => setSummary(event.target.value)} rows={2} value={summary} />
    </Dialog>
  )
}

/**
 * Moves an artifact to another space, or copies it there. Before anything
 * changes it says who can open it now and who will be able to, and a move
 * of something that holds responses or votes asks what happens to them:
 * nothing collected in one space reaches another unasked.
 */
export function MoveArtifactDialog({
  artifact,
  audience,
  copy,
  onClose,
  onDone,
}: {
  artifact: ArtifactView
  audience: ArtifactAudience
  copy: boolean
  onClose: () => void
  onDone: (artifact: ArtifactView) => void
}) {
  const spaces = useQuery(opQuery('space_list', {}))
  const mine = useQuery(opQuery('space_personal_get', {}))
  const [to, setTo] = useState('')
  const [collected, setCollected] = useState<ArtifactCollected>('discard')
  const [busy, setBusy] = useState(false)
  const [failed, setFailed] = useState<string | null>(null)
  const client = useQueryClient()
  // What the move would do, run and rolled back: the new audience, and whether it holds anything collected.
  const preview = useQuery({
    queryKey: artifactKeys.movePreview(artifact.id, to, collected),
    queryFn: async () => {
      try {
        return { asks: false, moved: await callOp('artifact_move', { artifactId: artifact.id, toSpaceId: to }, { preview: true, retries: 0 }) }
      } catch (error) {
        const details = isApiError(error) ? (error.details as { field?: unknown } | null) : null
        if (details?.field !== 'collected') throw error
        return { asks: true, moved: await callOp('artifact_move', { artifactId: artifact.id, toSpaceId: to, collected }, { preview: true, retries: 0 }) }
      }
    },
    enabled: !copy && Boolean(to),
    gcTime: 0,
  })
  const options = [
    ...(mine.data && mine.data.id !== artifact.spaceId ? [{ id: mine.data.id, name: 'My space (only you)' }] : []),
    ...(spaces.data?.spaces ?? [])
      .filter((space) => !space.archived && space.id !== artifact.spaceId && space.id !== mine.data?.id && space.kind !== 'personal')
      .map((space) => ({ id: space.id, name: space.name })),
  ]
  const submit = async (event: FormEvent) => {
    event.preventDefault()
    setBusy(true)
    setFailed(null)
    try {
      const moved = copy
        ? (await callOp('artifact_duplicate', { artifactId: artifact.id, toSpaceId: to })).artifact
        : (await callOp('artifact_move', { artifactId: artifact.id, toSpaceId: to, ...(preview.data?.asks ? { collected } : {}) })).artifact
      await invalidateOps(client, [...READS])
      showToast({ tone: 'success', title: copy ? `${artifact.title} copied` : `${artifact.title} moved` })
      onClose()
      onDone(moved)
    } catch (error) {
      setFailed(describeError(error).message)
    } finally {
      setBusy(false)
    }
  }
  const verb = copy ? 'Copy' : 'Move'
  return (
    <Dialog
      footer={
        <>
          <Button onClick={onClose}>Cancel</Button>
          <Button busy={busy} disabled={!to || (!copy && !preview.isSuccess)} type="submit" variant="primary">
            {verb}
          </Button>
        </>
      }
      onClose={onClose}
      onSubmit={(event) => void submit(event)}
      open
      title={`${verb} ${artifact.title}`}
    >
      {failed ? <Banner tone="danger">{failed}</Banner> : null}
      <SelectField
        error={spaces.isError ? describeError(spaces.error).message : undefined}
        hint={copy ? 'The copy starts with the current design and nothing the original collected.' : undefined}
        label={copy ? 'Copy to' : 'Move to'}
        onChange={(event) => setTo(event.target.value)}
        required
        value={to}
      >
        <option value="">Choose a space</option>
        {options.map((space) => (
          <option key={space.id} value={space.id}>
            {space.name}
          </option>
        ))}
      </SelectField>
      {!copy && to ? (
        <div aria-live="polite" className="aw-artifact__audience">
          <p>
            <strong>Now:</strong> {audienceLine(audience)}.
          </p>
          {preview.isPending ? <p>Checking who will be able to open it…</p> : null}
          {preview.isError ? <Banner tone="danger">{describeError(preview.error).message}</Banner> : null}
          {preview.isSuccess ? (
            <p>
              <strong>After the move:</strong> {audienceLine(preview.data.moved.audience)}.
            </p>
          ) : null}
        </div>
      ) : null}
      {!copy && preview.data?.asks ? (
        <div className="aw-artifact__collected">
          <p>It holds responses or votes from people here. Choose what happens to them.</p>
          <SegmentedControl<ArtifactCollected>
            label="Responses and votes"
            onChange={setCollected}
            options={[
              { value: 'discard', label: 'Clear them' },
              { value: 'bring', label: 'Bring them along' },
            ]}
            value={collected}
          />
          <p className="aw-artifact__note">
            {collected === 'bring'
              ? 'Whoever manages responses in the new space will be able to read them.'
              : 'They are removed, and the artifact starts collecting afresh in the new space.'}
          </p>
        </div>
      ) : null}
    </Dialog>
  )
}
