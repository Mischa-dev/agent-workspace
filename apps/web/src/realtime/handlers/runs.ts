import { runKeys } from '../../runs/keys'
import { conversation, payloadId, type Handler, type Touch } from './touches'

// Runs' events. A run's own page and the run lists refetch; a run started
// from a conversation also shows as a card in that conversation's timeline.

/** Changes that move what a run cost. */
const USAGE_CHANGES = new Set(['usage_updated', 'finished'])

const runDetail = (runId: string): Touch => ({ id: `run:${runId}`, filters: { queryKey: runKeys.detail(runId) } })
const runLists: Touch = { id: 'runs', filters: { queryKey: runKeys.lists } }

/** A run's record changed: any run, whoever runs it. */
const runChanged: Handler = (event) => {
  const runId = payloadId(event, 'runId', 'run_id')
  if (!runId) return []
  const change = typeof event.payload.change === 'string' ? event.payload.change : ''
  return [
    runDetail(runId),
    runLists,
    ...(USAGE_CHANGES.has(change) ? [{ id: 'runs:usage', filters: { queryKey: runKeys.usages } }] : []),
    ...(event.conversationId ? [conversation(event.projectId, event.conversationId)] : []),
  ]
}

/** An agent's reply run in a conversation changed state. */
const agentRunUpdated: Handler = (event) => {
  const runId = payloadId(event, 'agentRunId', 'agent_run_id')
  return [
    ...(event.conversationId ? [conversation(event.projectId, event.conversationId)] : []),
    ...(runId ? [runDetail(runId), runLists] : []),
  ]
}

/**
 * `run.updated` while a run goes and `run.finished` once it has ended. The
 * event is a reply run's when it names one (`agentRunId`), else a run
 * record's (`runId`).
 */
const runEvent: Handler = (event, context) =>
  payloadId(event, 'agentRunId', 'agent_run_id') ? agentRunUpdated(event, context) : runChanged(event, context)

export const runHandlers: Record<string, Handler> = {
  'run.updated': runEvent,
  'run.finished': runEvent,
}
