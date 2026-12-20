import { useQuery } from '@tanstack/react-query'
import { useState } from 'react'

import type { ArtifactRevisionView } from '../api/generated/operations'
import { opQuery } from '../api/ops'
import { formatBytes } from '../files/model'
import { ErrorState, ListSkeleton, Row, RowList, Section, SelectField, StatusChip } from '../ui'
import { fileChanges, kindOf, type FileChange } from './model'

const CHANGE_WORDS: Record<FileChange['change'], string> = { added: 'Added', changed: 'Changed', removed: 'Removed' }

/**
 * A design's files as they were saved, and what differs from another design.
 * Source is shown as text here and never run: only the frame runs it.
 */
export function ArtifactSource({
  artifactId,
  current,
  revision,
  revisions,
}: {
  artifactId: string
  current: number
  revision: number
  revisions: ArtifactRevisionView[]
}) {
  const [open, setOpen] = useState<string | null>(null)
  const others = revisions.filter((other) => other.revision !== revision)
  const [against, setAgainst] = useState<number | null>(null)
  const compared = against !== null && others.some((other) => other.revision === against) ? against : null
  const files = useQuery(opQuery('artifact_get', { artifactId, revision, includeFiles: true, includeSource: true }))
  const base = useQuery({ ...opQuery('artifact_get', { artifactId, revision: compared, includeFiles: true }), enabled: compared !== null })

  if (files.isPending) return <ListSkeleton label="Loading the source" rows={3} />
  if (files.isError) return <ErrorState error={files.error} onRetry={() => void files.refetch()} title="The source didn’t load" />
  const listed = files.data.files ?? []
  const changes = compared !== null && base.data?.files ? fileChanges(base.data.files, listed) : []
  const changeOf = (path: string) => changes.find((change) => change.path === path)?.change
  const removed = changes.filter((change) => change.change === 'removed')
  const shown = listed.find((file) => file.path === open) ?? null

  return (
    <Section
      actions={
        others.length ? (
          <SelectField aria-label="Compare with" compact onChange={(event) => setAgainst(event.target.value ? Number(event.target.value) : null)} value={compared ?? ''}>
            <option value="">Compare with…</option>
            {others.map((other) => (
              <option key={other.revision} value={other.revision}>
                {`Design ${other.revision}${other.revision === current ? ' (current)' : ''}`}
              </option>
            ))}
          </SelectField>
        ) : null
      }
      title={`Files in design ${revision}`}
    >
      {compared !== null && base.isError ? <ErrorState error={base.error} onRetry={() => void base.refetch()} title={`Design ${compared} didn’t load`} /> : null}
      {compared !== null && base.isSuccess && changes.length === 0 ? <p className="aw-artifact__note">Design {compared} has the same files.</p> : null}
      <RowList label="Files">
        {listed.map((file) => {
          const change = changeOf(file.path)
          return (
            <Row
              aside={change ? <StatusChip tone={change === 'added' ? 'success' : 'warning'}>{CHANGE_WORDS[change]}</StatusChip> : null}
              key={file.path}
              meta={`${kindOf(file.contentType)} · ${formatBytes(file.byteSize)}`}
              title={
                typeof file.text === 'string' ? (
                  <button aria-expanded={open === file.path} className="aw-artifact__file" onClick={() => setOpen(open === file.path ? null : file.path)} type="button">
                    {file.path}
                  </button>
                ) : (
                  <span className="aw-artifact__path">{file.path}</span>
                )
              }
            />
          )
        })}
        {removed.map((change) => (
          <Row aside={<StatusChip tone="danger">{CHANGE_WORDS.removed}</StatusChip>} key={change.path} meta={`In design ${compared}`} title={<span className="aw-artifact__path">{change.path}</span>} />
        ))}
      </RowList>
      {shown && typeof shown.text === 'string' ? (
        <pre aria-label={shown.path} className="aw-artifact__code" tabIndex={0}>
          <code>{shown.text}</code>
        </pre>
      ) : null}
    </Section>
  )
}
