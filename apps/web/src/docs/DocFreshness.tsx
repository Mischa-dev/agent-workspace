import { useState } from 'react'
import { useQuery, useQueryClient } from '@tanstack/react-query'
import { Link } from 'react-router-dom'

import { opQuery, useOp } from '../api/ops'
import { toastError } from '../app/mutations'
import { useWorkspaceId } from '../app/workspace'
import { memoryKeys, updatePage } from '../memory/api'
import { AskAgentDialog } from '../pieces/AskAgentDialog'
import { thingUrl } from '../pieces/resourceActions'
import { hrefFor } from '../app/thingHref'
import { Banner, Button, Dialog, Icon, Row, RowList, SelectField, describeError, formatFullDate, formatRelative, showToast } from '../ui'
import type { DocListOutput } from '../api/generated/operations'
import { OUT_OF_DATE, updateText } from './freshnessModel'
import { useDocMark, useReadDocAgain } from './useDocMark'
import './freshness.css'

/**
 * Over a page that may be out of date: why, what to read instead, and what
 * to do about it. Loaded only for a page the server says may be.
 */
export default function DocFreshness({ canEdit, page }: { canEdit: boolean; page: { id: string; projectId: string; title: string; version: number; archived: boolean } }) {
  const workspaceId = useWorkspaceId() ?? undefined
  const upkeep = useQuery(opQuery('doc_upkeep_get', { id: page.id }, { workspaceId }))
  const mark = useDocMark(page.projectId, page.id)
  const readAgain = useReadDocAgain(page.projectId, page.id)
  const [asking, setAsking] = useState(false)
  const [archiving, setArchiving] = useState(false)
  const reason = upkeep.data?.outOfDate
  if (!reason) return null
  const instead = upkeep.data?.replacedBy
  const archive = () => {
    setArchiving(true)
    void updatePage(page.id, { archived: true, expectedVersion: page.version })
      .then(async (saved) => {
        await readAgain()
        showToast({
          title: 'Page archived',
          onUndo: () =>
            updatePage(page.id, { archived: false, expectedVersion: saved.version })
              .then(readAgain)
              .catch((error: unknown) => toastError('The page wasn’t restored', error)),
        })
      })
      .catch((error: unknown) => toastError('The page wasn’t archived', error))
      .finally(() => setArchiving(false))
  }
  return (
    <>
      <Banner
        action={
          canEdit ? (
            <span className="aw-freshness__actions">
              <Button
                busy={mark.isPending}
                onClick={() =>
                  mark.mutate(
                    { id: page.id, mark: 'still_right' },
                    { onSuccess: () => showToast({ tone: 'success', title: 'Marked as still right' }), onError: (error) => toastError('It wasn’t marked', error) },
                  )
                }
                size="sm"
              >
                Still right
              </Button>
              {reason === 'replaced' && !page.archived ? (
                <Button busy={archiving} onClick={archive} size="sm" variant="ghost">
                  Archive
                </Button>
              ) : (
                <Button onClick={() => setAsking(true)} size="sm" variant="ghost">
                  Ask for an update
                </Button>
              )}
            </span>
          ) : undefined
        }
        className="aw-freshness"
        icon="clock"
        title={OUT_OF_DATE[reason].sentence}
        tone="warning"
      >
        {instead ? (
          <>
            Read <Link to={hrefFor({ kind: instead.kind, id: instead.id, spaceId: page.projectId })}>{instead.title}</Link> instead.
          </>
        ) : (
          'Check it before relying on it.'
        )}
      </Banner>
      {asking ? <AskAgentDialog onClose={() => setAsking(false)} text={updateText(page.title, thingUrl('page', page.id), reason)} title="Ask for an update" /> : null}
    </>
  )
}

const KEPT = [7, 14, 30, 60, 90, 180]

/** What happens to reports nobody touches, and the ones archived lately, each a click from coming back. */
export function ReportsDialog({ canManage, list, onClose, projectId }: { canManage: boolean; list: Pick<DocListOutput, 'putAway' | 'reportsKeptDays'>; onClose: () => void; projectId: string }) {
  const save = useOp('doc_settings_set', { invalidates: ['doc_list'] })
  const [restoring, setRestoring] = useState<string | null>(null)
  const queryClient = useQueryClient()
  const kept = list.reportsKeptDays ?? null
  const options = kept && !KEPT.includes(kept) ? [...KEPT, kept].sort((a, b) => a - b) : KEPT
  const restore = (id: string, version: number) => {
    setRestoring(id)
    void updatePage(id, { archived: false, expectedVersion: version })
      .then(() => {
        void queryClient.invalidateQueries({ queryKey: memoryKeys.pages(projectId) })
        return queryClient.invalidateQueries({ predicate: (query) => query.queryKey[0] === 'op' && query.queryKey[2] === 'doc_list' })
      })
      .then(() => showToast({ tone: 'success', title: 'Report restored', description: 'It stays from now on.' }))
      .catch((error: unknown) => toastError('The report wasn’t restored', error))
      .finally(() => setRestoring(null))
  }
  return (
    <Dialog footer={<Button onClick={onClose}>Done</Button>} onClose={onClose} open title="Reports" width={520}>
      <p className="aw-docs__note">A report is written once, about a moment. When nobody has touched one for a while it’s archived, never deleted, and one you restore stays.</p>
      {canManage ? (
        <SelectField
          disabled={save.isPending}
          label="Archive untouched reports"
          onChange={(event) =>
            save.mutate(
              { spaceId: projectId, reportsKeptDays: event.target.value ? Number(event.target.value) : null },
              { onError: (error) => showToast({ tone: 'danger', title: 'The setting didn’t change', description: describeError(error).message }) },
            )
          }
          value={kept ?? ''}
        >
          {options.map((days) => (
            <option key={days} value={days}>
              After {days} days
            </option>
          ))}
          <option value="">Never</option>
        </SelectField>
      ) : null}
      {list.putAway.length ? (
        <RowList label="Archived lately">
          {list.putAway.map((report) => (
            <Row
              actions={
                <Button aria-label={`Restore ${report.title}`} busy={restoring === report.id} onClick={() => restore(report.id, report.version)} size="sm">
                  Restore
                </Button>
              }
              key={report.id}
              leading={<Icon name="archive" size={16} />}
              meta={<time dateTime={report.putAwayAt} title={formatFullDate(report.putAwayAt)}>Archived {formatRelative(report.putAwayAt)}</time>}
              title={<Link to={hrefFor({ kind: 'page', id: report.id, spaceId: projectId })}>{report.title}</Link>}
            />
          ))}
        </RowList>
      ) : (
        <p className="aw-docs__note">None were archived in the last 30 days.</p>
      )}
    </Dialog>
  )
}
