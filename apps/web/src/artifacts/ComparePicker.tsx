import { useQuery } from '@tanstack/react-query'
import { useState } from 'react'

import { opQuery } from '../api/ops'
import { useProject } from '../projects/hooks'
import { useMoveDestinations } from '../projects/moveBetween'
import { Dialog, ErrorState, SelectField, formatRelative } from '../ui'
import { ComboboxList, type ComboboxOption } from '../ui/Combobox'
import { designIn, type Compared } from './compare'
import { MOST_DESIGNS } from './useCompared'

/** The most of a space's artifacts one list holds. */
const MOST_LISTED = 200

/**
 * What to put beside a design: another one of the same artifact, or another
 * artifact in this space or any other the person is in. It lists only what
 * the server lists for them.
 */
export function ComparePicker({
  beside,
  now,
  onClose,
  onPick,
  spaceId,
}: {
  /** What stays, so what is picked goes next to it. */
  beside: Compared
  /** What the pick replaces, when something is there. */
  now?: Compared
  onClose: () => void
  onPick: (picked: Compared) => void
  spaceId: string
}) {
  const [from, setFrom] = useState(spaceId)
  const space = useProject(spaceId)
  const { destinations } = useMoveDestinations(spaceId)
  const listed = useQuery(opQuery('artifact_list', { spaceId: from, limit: MOST_LISTED }))
  const stays = useQuery(opQuery('artifact_get', { artifactId: beside.artifactId, revision: beside.design }))
  const history = useQuery(opQuery('artifact_history', { artifactId: beside.artifactId, limit: MOST_DESIGNS }))

  const title = stays.data?.artifact.title
  const revisions = stays.data ? (history.data?.revisions ?? []) : []
  const showing = beside.design ?? revisions.find((revision) => revision.current)?.revision
  const designs: ComboboxOption[] = revisions
    .filter((revision) => revision.revision !== showing)
    .map((revision) => ({
      // The current design is followed as it changes; an earlier one stays as it was.
      value: `design:${revision.current ? '' : revision.revision}`,
      label: `Design ${revision.revision}${revision.current ? ' (current)' : ''} of ${title}`,
      description: [formatRelative(revision.createdAt), revision.note].filter(Boolean).join(' · '),
      keywords: 'earlier version',
    }))
  const others: ComboboxOption[] = (listed.data?.artifacts ?? [])
    .filter((artifact) => artifact.id !== beside.artifactId)
    .map((artifact) => ({ value: `artifact:${artifact.id}`, label: artifact.title, description: `changed ${formatRelative(artifact.updatedAt)}` }))
  const selected = now ? [now.artifactId === beside.artifactId ? `design:${now.design ?? ''}` : `artifact:${now.artifactId}`] : []

  const pick = (value: string) => {
    const [kind, which = ''] = value.split(':')
    onPick(kind === 'design' ? { artifactId: beside.artifactId, design: designIn(which) } : { artifactId: which, design: null })
  }

  return (
    <Dialog onClose={onClose} open title={title ? `Compare ${title} with…` : 'Compare with…'}>
      {listed.isError ? <ErrorState error={listed.error} onRetry={() => void listed.refetch()} title="The artifacts didn’t load" /> : null}
      <ComboboxList
        emptyText="Nothing else here to compare with"
        label="Artifact or design"
        loading={listed.isPending || history.isLoading}
        onClose={onClose}
        onSelect={pick}
        options={[...designs, ...others]}
        placeholder="Find an artifact or a design"
        selected={selected}
      />
      {listed.data?.artifacts.length === MOST_LISTED ? <p className="aw-artifact__note">{`These are the ${MOST_LISTED} that changed most recently.`}</p> : null}
      {destinations.length ? (
        <SelectField label="Artifacts from" onChange={(event) => setFrom(event.target.value)} value={from}>
          <option value={spaceId}>{space.data?.name ?? 'This space'}</option>
          {destinations.map((destination) => (
            <option key={destination.id} value={destination.id}>
              {destination.name}
            </option>
          ))}
        </SelectField>
      ) : null}
    </Dialog>
  )
}
