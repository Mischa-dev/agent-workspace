import { useQuery, useQueryClient } from '@tanstack/react-query'
import { useState } from 'react'
import { Link } from 'react-router-dom'

import { callOp, invalidateOps, opQuery } from '../api/ops'
import { spaceHref } from '../app/href'
import { toastError } from '../app/toastError'
import type { EmbedViewProps } from '../modules/define'
import { Button, ErrorState, Icon } from '../ui'
import { ArtifactFrame } from './ArtifactFrame'
import './artifacts.css'
import { frameState, lifeLine, madeLine } from './model'

// The artifacts someone asked to see in this tab. A page's editor makes its
// embeds again when the page syncs, and one that was showing stays showing.
const SHOWING = new Set<string>()

/**
 * An artifact inside a page: a card that names it, and its frame once
 * someone asks for it. It shows for a reader only what opening the artifact
 * itself would: whoever can't read its space sees that it isn't shared with
 * them, and a page full of artifacts loads none until one is opened.
 */
export default function ArtifactEmbedView({ label, params, quiet }: EmbedViewProps) {
  const artifactId = params.artifactId ?? ''
  // An address that names a design stays on it; any other follows the newest.
  const pinned = params.design ? Number(params.design) : null
  const detail = useQuery({ ...opQuery('artifact_get', { artifactId }), enabled: Boolean(artifactId), retry: false })
  const showing = `${artifactId}:${pinned ?? ''}`
  const [open, setOpenState] = useState(() => SHOWING.has(showing))
  const client = useQueryClient()
  const [keeping, setKeeping] = useState(false)
  const setOpen = (next: boolean) => {
    if (next) SHOWING.add(showing)
    else SHOWING.delete(showing)
    setOpenState(next)
  }
  if (detail.isPending) return quiet ? null : <div aria-busy="true" className="aw-artifact-card" />
  // Under a message, what the reader can't open draws nothing; in a page the block says why it is empty.
  if (detail.isError && quiet) return null
  if (detail.isError) return <ErrorState error={detail.error} onRetry={() => void detail.refetch()} title={`${label || 'This artifact'} can’t be shown`} />
  const { artifact, can, dependencies } = detail.data
  // A scratch one expires: whoever may change it can keep it from where they met it.
  const change = async (failed: string, run: () => Promise<unknown>) => {
    setKeeping(true)
    try {
      await run()
      await invalidateOps(client, ['artifact_get', 'artifact_list', 'artifact_history'])
    } catch (error) {
      toastError(failed, error)
    } finally {
      setKeeping(false)
    }
  }
  const keep = () => change(`${artifact.title} wasn’t kept`, () => callOp('artifact_update', { artifactId: artifact.id, retention: 'kept' }))
  // An archived one comes back as it was while its recovery window lasts.
  const restore = () => change(`${artifact.title} wasn’t restored`, () => callOp('artifact_restore', { artifactId: artifact.id }))
  const href = `${spaceHref(artifact.spaceId, `/artifacts/${encodeURIComponent(artifact.id)}`)}${pinned ? `?design=${pinned}` : ''}`
  // The answer describes the artifact as it is now; the design shown is the one the address names, while it is one the artifact has.
  const shown = pinned && pinned <= artifact.revision ? pinned : artifact.revision
  const design = pinned ? (shown === pinned ? `Design ${shown} of ${artifact.revisionCount}, kept as it was` : `Design ${pinned} is gone, showing the newest`) : null
  return (
    <div className="aw-artifact-card">
      <div className="aw-artifact-card__head">
        <Icon name="artifact" size={18} />
        <div className="aw-artifact-card__text">
          <Link className="aw-artifact-card__title" to={href}>
            {artifact.title}
          </Link>
          <span className="aw-artifact-card__meta">{[lifeLine(artifact), design, madeLine(artifact)].filter(Boolean).join(' · ')}</span>
        </div>
        {!artifact.archivedAt && artifact.retention === 'scratch' && can.edit ? (
          <Button aria-label={`Keep ${artifact.title}`} disabled={keeping} onClick={() => void keep()} size="sm">
            Keep
          </Button>
        ) : null}
        {artifact.archivedAt && can.edit ? (
          <Button aria-label={`Restore ${artifact.title}`} disabled={keeping} onClick={() => void restore()} size="sm">
            Restore
          </Button>
        ) : null}
        {artifact.archivedAt ? null : (
          <Button aria-expanded={open} onClick={() => setOpen(!open)} size="sm" variant="ghost">
            {open ? 'Hide' : 'Show here'}
          </Button>
        )}
      </div>
      {open ? (
        <ArtifactFrame
          artifactId={artifact.id}
          dependencies={dependencies}
          key={`${shown}:${frameState(artifact)}`}
          revision={shown}
          state={frameState(artifact)}
          title={artifact.title}
        />
      ) : null}
    </div>
  )
}
