// Copy a page, sheet or whiteboard (AWD-340) into the space it is in or
// another, such as a private draft into a project while the draft stays
// the person's own. The copy holds what the original holds now and none of
// its comments or history; who can open the copy is said before it is made.
import { useQuery, useQueryClient } from '@tanstack/react-query'
import { useState, type FormEvent } from 'react'
import { useNavigate } from 'react-router-dom'

import type { DocKind, DocDuplicateOutput } from '../api/generated/operations'
import { callOp, invalidateOps, newRequestId } from '../api/ops'
import { hrefFor } from '../app/thingHref'
import { AudienceChange } from '../projects/AudienceChange'
import { audienceLine, useMoveDestinations } from '../projects/moveBetween'
import { Banner, Button, Dialog, SelectField, describeError, showToast } from '../ui'
import { docKeys } from './docsModel'

const READS = ['doc_list', 'sheet_list', 'whiteboard_list', 'page_list'] as const

const NOUN: Partial<Record<DocKind, string>> = { page: 'page', sheet: 'sheet', whiteboard: 'whiteboard' }

export function CopyDocDialog({
  canCopyHere = true,
  doc,
  onClose,
  onCopied,
  spaceId,
}: {
  /** The person can make this kind of document in the space it is in. Without it the copy goes elsewhere, their own space first. */
  canCopyHere?: boolean
  doc: { id: string; kind: DocKind; title: string }
  onClose: () => void
  /** After the copy is made, with where it is. */
  onCopied?: (copy: DocDuplicateOutput) => void
  /** The space the original is in. */
  spaceId: string
}) {
  const client = useQueryClient()
  const navigate = useNavigate()
  const { destinations, error: spacesError } = useMoveDestinations(spaceId)
  // The space it is in comes first: a copy beside the original is the common one.
  const [chosen, setTo] = useState('')
  const to = chosen || (canCopyHere ? spaceId : (destinations[0]?.id ?? ''))
  const [busy, setBusy] = useState(false)
  const [failed, setFailed] = useState<string | null>(null)
  const [requestId] = useState(() => newRequestId())
  const input = { id: doc.id, ...(to === spaceId ? {} : { toSpaceId: to }) }
  // What the copy would be, made and rolled back: who could open it.
  const preview = useQuery({
    queryKey: docKeys.copyPreview(doc.id, to),
    queryFn: () => callOp('doc_duplicate', input, { preview: true, retries: 0 }),
    enabled: Boolean(to),
    gcTime: 0,
    retry: false,
  })
  const noun = NOUN[doc.kind] ?? 'document'
  const submit = async (event: FormEvent) => {
    event.preventDefault()
    if (busy || !to) return
    setBusy(true)
    setFailed(null)
    try {
      const copy = await callOp('doc_duplicate', input, { requestId })
      await invalidateOps(client, [...READS])
      const where = destinations.find((space) => space.id === to)
      showToast({
        tone: 'success',
        title: where?.mine ? 'Copied to My space' : where ? `Copied to ${where.name}` : `“${copy.title}” made`,
        action: { label: 'Open the copy', onSelect: () => void navigate(hrefFor({ kind: copy.kind, id: copy.id, spaceId: copy.spaceId })) },
      })
      onClose()
      onCopied?.(copy)
    } catch (error) {
      setFailed(`The ${noun} wasn’t copied. ${describeError(error).message}`)
    } finally {
      setBusy(false)
    }
  }
  const made = preview.data
  return (
    <Dialog
      description={`The copy holds what the ${noun} holds now. Comments and history stay with the original.`}
      footer={
        <>
          <Button onClick={onClose}>Cancel</Button>
          <Button busy={busy} disabled={!preview.isSuccess} type="submit" variant="primary">
            Make a copy
          </Button>
        </>
      }
      onClose={onClose}
      onSubmit={(event) => void submit(event)}
      open
      title={`Copy “${doc.title}”`}
    >
      {failed ? <Banner tone="danger">{failed}</Banner> : null}
      <SelectField
        error={spacesError ? describeError(spacesError).message : undefined}
        label="Copy to"
        onChange={(event) => setTo(event.target.value)}
        value={to}
      >
        {canCopyHere ? <option value={spaceId}>This space</option> : null}
        {destinations.map((space) => (
          <option key={space.id} value={space.id}>
            {space.name}
          </option>
        ))}
      </SelectField>
      <AudienceChange
        label="The copy:"
        now={
          made
            ? made.restricted && !made.audience.private
              ? 'Only chosen people can open it, as with the original. “Who can see it” says who.'
              : `${audienceLine(made.audience)}.`
            : to && preview.isPending
              ? 'Checking who will be able to open it…'
              : ''
        }
      >
        {made ? <p>It will be called “{made.title}”.</p> : null}
        {preview.isError ? <Banner tone="danger">{describeError(preview.error).message}</Banner> : null}
      </AudienceChange>
    </Dialog>
  )
}
