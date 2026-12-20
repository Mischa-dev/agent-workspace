import { useQuery, useQueryClient } from '@tanstack/react-query'
import { useState, type FormEvent } from 'react'

import { isApiError } from '../api/errors'
import type { SpaceAudience, ArtifactCollected, ArtifactView } from '../api/generated/operations'
import { callOp, invalidateOps } from '../api/ops'
import { AudienceChange } from '../projects/AudienceChange'
import { audienceLine, useMoveDestinations } from '../projects/moveBetween'
import { Banner, Button, Dialog, SegmentedControl, SelectField, TextArea, TextField, countLabel, describeError, showToast } from '../ui'
import { artifactKeys } from './keys'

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
  audience: SpaceAudience
  copy: boolean
  onClose: () => void
  onDone: (artifact: ArtifactView) => void
}) {
  const { destinations: options, error: spacesError } = useMoveDestinations(artifact.spaceId)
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
        error={spacesError ? describeError(spacesError).message : undefined}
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
        <AudienceChange after={preview.isSuccess ? `${audienceLine(preview.data.moved.audience)}.` : undefined} now={`${audienceLine(audience)}.`}>
          {preview.isPending ? <p>Checking who will be able to open it…</p> : null}
          {preview.isError ? (
            <Banner tone="danger">
              {isApiError(preview.error) && preview.error.code === 'permission_denied'
                ? 'It holds responses or votes, and a move either brings them or clears them. That needs a role that can read responses here. Make a copy instead: a copy takes the design alone.'
                : describeError(preview.error).message}
            </Banner>
          ) : null}
          {preview.data?.moved.linksEnded ? (
            <p>{`${countLabel(preview.data.moved.linksEnded, 'share link')} to it ${preview.data.moved.linksEnded === 1 ? 'stops' : 'stop'} working: a link was made for the people who can open it now.`}</p>
          ) : null}
        </AudienceChange>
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
