import { dashboards, opAnswers, waitingTasks, type Handler } from './touches'

// Outside data's events (T1.34): a saved query changed, or a run of it
// stored its answer; a connection changed. The query lists and reads, and
// dashboards (whose query tiles show the answers), go stale.

const queryChanged: Handler = () => [opAnswers('data_query_list'), opAnswers('data_query_get'), dashboards]

const connectionChanged: Handler = () => [opAnswers('data_connection_list'), opAnswers('data_query_list'), opAnswers('data_query_get')]

/** The Docs tree changed: a folder, where something sits, or who can see it. */
const docTreeChanged: Handler = () => [opAnswers('doc_list'), opAnswers('doc_recent_list'), opAnswers('doc_access_get'), opAnswers('doc_upkeep_get')]

/** Something went live, or when a finished task closes changed: the releases, and what tasks wait on. */
const releasesChanged: Handler = () => [opAnswers('release_list'), waitingTasks]

/** An agent's setup in a space changed, or the agent reported what it reaches: that space's setups only. */
const agentSetupChanged: Handler = (event) => [
  {
    id: `op:agent_setup_get:${event.projectId}`,
    filters: {
      predicate: (query) =>
        query.queryKey[0] === 'op' &&
        query.queryKey[2] === 'agent_setup_get' &&
        (query.queryKey[3] as { space?: unknown } | undefined)?.space === event.projectId,
    },
  },
]

export const outsideDataHandlers: Record<string, Handler> = {
  'data_query.changed': queryChanged,
  'data_connection.changed': connectionChanged,
  'doc.tree_changed': docTreeChanged,
  'release.recorded': releasesChanged,
  'release.settings_changed': releasesChanged,
  'agent_setup.changed': agentSetupChanged,
}
