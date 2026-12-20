import type { LiveHandler } from '../modules/define'
import { COLLECTION_DELAY_MS, isOpKey, later } from '../realtime/liveDocuments'
import { signalArtifacts } from './signals'

const READS = ['artifact_get', 'artifact_history', 'artifact_data_get', 'artifact_response_list'] as const

function idOf(payload: Record<string, unknown>, camel: string, snake: string) {
  const value = payload[camel] ?? payload[snake]
  return typeof value === 'string' && value ? value : null
}

/**
 * An artifact changed: the space's list and that artifact's own reads refetch,
 * once for a burst. Votes and a sheet's cells also tell open frames to ask
 * again, so a poll's tally or a what-if's numbers
 * follow without a reload.
 */
const artifactChanged: LiveHandler = (queryClient, event) => {
  if (event.type === 'sheet.updated') {
    const sheetId = idOf(event.payload, 'sheetId', 'sheet_id')
    if (sheetId) later(`artifact-sheet:${sheetId}`, COLLECTION_DELAY_MS, () => signalArtifacts({ sheetId }))
    return
  }
  const artifactId = idOf(event.payload, 'artifactId', 'artifact_id')
  if (!artifactId) return
  later(`artifact:${artifactId}:${event.type}`, COLLECTION_DELAY_MS, () => {
    void queryClient.invalidateQueries({
      predicate: (query) =>
        READS.some((name) => isOpKey(query.queryKey, name)) && (query.queryKey[3] as { artifactId?: unknown } | undefined)?.artifactId === artifactId,
    })
    if (event.type === 'artifact.created' || event.type === 'artifact.updated' || event.type === 'artifact.revised') {
      void queryClient.invalidateQueries({
        predicate: (query) => isOpKey(query.queryKey, 'artifact_list') && (query.queryKey[3] as { spaceId?: unknown } | undefined)?.spaceId === event.projectId,
      })
    }
    if (event.type === 'artifact.votes_changed') signalArtifacts({ artifactId })
  })
}

export default artifactChanged
