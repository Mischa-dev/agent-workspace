import { useQuery } from '@tanstack/react-query'
import { useState } from 'react'
import { Link } from 'react-router-dom'

import { opQuery } from '../api/ops'
import { spaceHref } from '../app/href'
import type { EmbedViewProps } from '../modules/define'
import { Button, ErrorState, Icon } from '../ui'
import { ArtifactFrame } from './ArtifactFrame'
import './artifacts.css'
import { frameState, lifeLine } from './model'

// The artifacts someone asked to see in this tab. A page's editor makes its
// embeds again when the page syncs, and one that was showing stays showing.
const SHOWING = new Set<string>()

/**
 * An artifact inside a page: a card that names it, and its frame once
 * someone asks for it. It shows for a reader only what opening the artifact
 * itself would: whoever can't read its space sees that it isn't shared with
 * them, and a page full of artifacts loads none until one is opened.
 */
export default function ArtifactEmbedView({ label, params }: EmbedViewProps) {
  const artifactId = params.artifactId ?? ''
  // An address that names a design stays on it; any other follows the newest.
  const pinned = params.design ? Number(params.design) : null
  const detail = useQuery({ ...opQuery('artifact_get', { artifactId }), enabled: Boolean(artifactId), retry: false })
  const showing = `${artifactId}:${pinned ?? ''}`
  const [open, setOpenState] = useState(() => SHOWING.has(showing))
  const setOpen = (next: boolean) => {
    if (next) SHOWING.add(showing)
    else SHOWING.delete(showing)
    setOpenState(next)
  }
  if (detail.isPending) return <div aria-busy="true" className="aw-artifact-card" />
  if (detail.isError) return <ErrorState error={detail.error} onRetry={() => void detail.refetch()} title={`${label || 'This artifact'} can’t be shown`} />
  const { artifact, dependencies } = detail.data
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
          <span className="aw-artifact-card__meta">{[lifeLine(artifact), design, `by ${artifact.createdByName}`].filter(Boolean).join(' · ')}</span>
        </div>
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
