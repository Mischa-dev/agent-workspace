// Move a page, sheet or whiteboard to another space (AWD-340), such as a
// draft out of My space into a project. It keeps its id, versions and
// comments, and who can open it becomes the new space's, said before the
// move happens.
import { useQuery, useQueryClient } from '@tanstack/react-query'
import { useState, type FormEvent } from 'react'

import type { DocKind, DocMoveOutput } from '../api/generated/operations'
import { callOp, invalidateOps, newRequestId } from '../api/ops'
import { AudienceChange } from '../projects/AudienceChange'
import { audienceLine, useMoveDestinations } from '../projects/moveBetween'
import { Banner, Button, Dialog, SelectField, countLabel, describeError, showToast } from '../ui'
import { docKeys } from './docsModel'

const READS = ['doc_list', 'doc_access_get', 'sheet_list', 'whiteboard_list', 'page_list', 'thing_get'] as const

const NOUN: Partial<Record<DocKind, string>> = { page: 'page', sheet: 'sheet', whiteboard: 'whiteboard' }

export function MoveToSpaceDialog({
  doc,
  onClose,
  onMoved,
  spaceId,
}: {
  doc: { id: string; kind: DocKind; title: string }
  onClose: () => void
  /** After the move, with where it is now. */
  onMoved?: (moved: DocMoveOutput) => void
  /** The space it is in now. */
  spaceId: string
}) {
  const client = useQueryClient()
  const { destinations, error: spacesError, pending } = useMoveDestinations(spaceId)
  const [to, setTo] = useState('')
  const [busy, setBusy] = useState(false)
  const [failed, setFailed] = useState<string | null>(null)
  const [requestId] = useState(() => newRequestId())
  // What the move would do, run and rolled back: who could open it and who will.
  const preview = useQuery({
    queryKey: docKeys.movePreview(doc.id, to),
    queryFn: () => callOp('doc_move', { id: doc.id, toSpaceId: to }, { preview: true, retries: 0 }),
    enabled: Boolean(to),
    gcTime: 0,
    retry: false,
  })
  const noun = NOUN[doc.kind] ?? 'document'
  const submit = async (event: FormEvent) => {
    event.preventDefault()
    if (!to || busy) return
    setBusy(true)
    setFailed(null)
    try {
      const moved = await callOp('doc_move', { id: doc.id, toSpaceId: to }, { requestId })
      await invalidateOps(client, [...READS])
      const name = destinations.find((space) => space.id === to)
      showToast({ tone: 'success', title: name?.mine ? 'Moved to My space' : name ? `Moved to ${name.name}` : `The ${noun} moved` })
      onClose()
      onMoved?.(moved)
    } catch (error) {
      setFailed(`The ${noun} wasn’t moved. ${describeError(error).message}`)
    } finally {
      setBusy(false)
    }
  }
  const before = preview.data?.audienceBefore
  const after = preview.data?.audience
  return (
    <Dialog
      description={`The ${noun} keeps its versions and comments, and its address keeps working.`}
      footer={
        <>
          <Button onClick={onClose}>Cancel</Button>
          <Button busy={busy} disabled={!to || !preview.isSuccess} type="submit" variant="primary">
            Move
          </Button>
        </>
      }
      onClose={onClose}
      onSubmit={(event) => void submit(event)}
      open
      title={`Move “${doc.title}”`}
    >
      {failed ? <Banner tone="danger">{failed}</Banner> : null}
      {!pending && !destinations.length ? (
        <Banner tone="info">There’s no other space to move it to.</Banner>
      ) : (
        <SelectField
          error={spacesError ? describeError(spacesError).message : undefined}
          label="Move to"
          onChange={(event) => setTo(event.target.value)}
          required
          value={to}
        >
          <option value="">Choose a space</option>
          {destinations.map((space) => (
            <option key={space.id} value={space.id}>
              {space.name}
            </option>
          ))}
        </SelectField>
      )}
      {to ? (
        <AudienceChange
          after={after ? `${audienceLine(after)}${preview.data?.restricted ? ', and only the people it is shared with there' : ''}.` : undefined}
          now={
            before
              ? `${audienceLine(before)}${preview.data?.wasRestricted ? ', and only the people it is shared with' : ''}.`
              : preview.isPending
                ? 'Checking who can open it…'
                : ''
          }
        >
          {preview.isError ? <Banner tone="danger">{describeError(preview.error).message}</Banner> : null}
          {before && after && !before.private && after.private ? <p>Other people’s comments on it go with it, and they won’t be able to open it or them.</p> : null}
          {preview.data?.linksEnded ? (
            <p>{`${countLabel(preview.data.linksEnded, 'share link')} to it ${preview.data.linksEnded === 1 ? 'stops' : 'stop'} working: a link was made for the people who can open it now.`}</p>
          ) : null}
          {preview.data?.sharesEnded ? (
            <p>{`${countLabel(preview.data.sharesEnded, 'person', 'people')} it is shared with on their own can no longer open it.`}</p>
          ) : null}
        </AudienceChange>
      ) : null}
    </Dialog>
  )
}
