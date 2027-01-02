import type { CSSProperties } from 'react'
import { Link } from 'react-router-dom'

import { Banner, Button, EmptyState, ErrorState, IconButton, DocumentSkeleton, SelectField, formatRelative } from '../ui'
import { ArtifactFrame } from './ArtifactFrame'
import { artifactHref, type Compared } from './compare'
import { dependencyProblem, frameState, lifeLine, madeLine } from './model'
import type { ComparedRead } from './useCompared'

/** One side of a comparison: what it is, the ways to change it, and its design running in a frame of its own. */
export function ComparePane({
  away,
  compared,
  id,
  onChange,
  onClose,
  onDesign,
  read,
  spaceName,
  style,
  word,
}: {
  /** On a phone, the one that isn't on screen. It keeps its size, its scroll position and whatever it was doing. */
  away: boolean
  compared: Compared
  id: string
  onChange: () => void
  /** Goes on with the other one; absent when the other can't be opened. */
  onClose?: () => void
  onDesign: (design: number | null) => void
  read: ComparedRead
  /** Where it lives, when the two are in different spaces. */
  spaceName: string | null
  style: CSSProperties
  /** What this side is called: left and right, or first and second where only one shows. */
  word: string
}) {
  const { detail, found, hidden, revisions, shown } = read
  const artifact = found?.artifact
  const current = revisions.find((revision) => revision.current)?.revision ?? artifact?.revision
  const facts = artifact
    ? [lifeLine(artifact), revisions.length > 1 ? `Design ${shown} of ${revisions.length}` : null, madeLine(artifact), spaceName].filter(Boolean).join(' · ')
    : null
  const problems = (found?.dependencies ?? []).map(dependencyProblem).filter((problem): problem is string => Boolean(problem))
  const name = artifact ? `${artifact.title}${revisions.length > 1 ? `, design ${shown}` : ''}` : hidden ? 'Not available' : 'Loading'
  return (
    <section aria-label={`${word[0].toUpperCase()}${word.slice(1)}: ${name}`} className={`aw-compare__pane${away ? ' is-away' : ''}`} id={id} style={style}>
      <header className="aw-compare__head">
        <div className="aw-compare__text">
          <h2 className="aw-compare__title">
            {artifact ? <Link to={artifactHref(artifact.spaceId, compared)}>{artifact.title}</Link> : hidden ? 'Not available' : 'Loading…'}
          </h2>
          {facts ? <span className="aw-compare__facts">{facts}</span> : null}
        </div>
        <div className="aw-compare__tools">
          {artifact && revisions.length > 1 ? (
            <SelectField
              aria-label={`Design of the ${word} one`}
              className="aw-compare__design"
              compact
              onChange={(event) => {
                const picked = Number(event.target.value)
                onDesign(picked === current ? null : picked)
              }}
              value={shown ?? ''}
            >
              {revisions.map((revision) => (
                <option key={revision.revision} value={revision.revision}>
                  {`Design ${revision.revision}${revision.current ? ' (current)' : ''} · ${formatRelative(revision.createdAt)}${revision.note ? ` · ${revision.note}` : ''}`}
                </option>
              ))}
            </SelectField>
          ) : null}
          <Button aria-label={`Change the ${word} one`} onClick={onChange} variant="ghost">
            Change
          </Button>
          {onClose ? <IconButton icon="x" label={`Close the ${word} one`} onClick={onClose} /> : null}
        </div>
      </header>
      {problems.map((problem) => (
        <Banner key={problem} tone="warning">
          {problem}
        </Banner>
      ))}
      {artifact && shown !== null ? (
        <ArtifactFrame
          artifactId={artifact.id}
          beside
          dependencies={found.dependencies}
          key={`${artifact.id}:${shown}:${frameState(artifact)}`}
          label={`${artifact.title}, ${word}`}
          revision={shown}
          state={frameState(artifact)}
          title={artifact.title}
        />
      ) : hidden ? (
        <EmptyState icon="lock" title="You can’t open this one">
          It may have been deleted, or it isn’t shared with you. Ask whoever sent you this comparison, or choose something else to put here.
        </EmptyState>
      ) : detail.isError ? (
        <ErrorState error={detail.error} onRetry={() => void detail.refetch()} title="This one didn’t load" />
      ) : (
        <DocumentSkeleton label="Loading the artifact" />
      )}
    </section>
  )
}
