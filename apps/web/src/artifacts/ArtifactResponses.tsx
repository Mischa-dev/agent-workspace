import { useQuery } from '@tanstack/react-query'

import type { ArtifactView } from '../api/generated/operations'
import { opQuery } from '../api/ops'
import { DetailList, EmptyState, ErrorState, ListSkeleton, Row, RowList, Section, countLabel, formatRelative } from '../ui'
import { payloadLines } from './model'

/** What an artifact collected, for those who manage its responses: each poll's tally and every response as it was sent. */
export function ArtifactResponses({ artifact }: { artifact: ArtifactView }) {
  const responses = useQuery(opQuery('artifact_response_list', { artifactId: artifact.id }))
  const data = useQuery(opQuery('artifact_data_get', { artifactId: artifact.id, bindings: [] }))
  const polls = artifact.manifest.polls ?? []
  const labelsOf = (channel: string) => artifact.manifest.responses?.find((declared) => declared.channel === channel)?.labels

  return (
    <>
      {polls.length ? (
        <Section title="Votes">
          {data.isPending ? <ListSkeleton label="Loading votes" rows={2} /> : null}
          {data.isError ? <ErrorState error={data.error} onRetry={() => void data.refetch()} title="Votes didn’t load" /> : null}
          {data.isSuccess
            ? polls.map((poll) => {
                const seen = data.data.polls.find((view) => view.id === poll.id)
                return (
                  <div className="aw-artifact__poll" key={poll.id}>
                    <h3 className="aw-artifact__poll-title">{poll.title || poll.id}</h3>
                    <DetailList items={poll.choices.map((choice) => ({ label: poll.labels?.[choice] ?? choice, value: countLabel(seen?.tally?.[choice] ?? 0, 'vote') }))} />
                  </div>
                )
              })
            : null}
        </Section>
      ) : null}
      {artifact.manifest.responses?.length ? (
        <Section title="Responses">
          {responses.isPending ? <ListSkeleton label="Loading responses" rows={3} /> : null}
          {responses.isError ? <ErrorState error={responses.error} onRetry={() => void responses.refetch()} title="Responses didn’t load" /> : null}
          {responses.isSuccess && responses.data.responses.length === 0 ? (
            <EmptyState icon="inbox" title="No responses yet">
              {artifact.retention === 'scratch' ? 'A scratch artifact doesn’t take responses. Keep it to start collecting.' : 'Responses show up here as people send them.'}
            </EmptyState>
          ) : null}
          {responses.data?.responses.length ? (
            <RowList label="Responses">
              {responses.data.responses.map((response) => (
                <Row
                  key={response.id}
                  meta={
                    <span className="aw-artifact__payload">
                      {payloadLines(response.payload, labelsOf(response.channel)).map((line) => (
                        <span key={line.key}>
                          <strong>{line.label}</strong> {line.value}
                        </span>
                      ))}
                    </span>
                  }
                  title={`${response.sentByName} · ${formatRelative(response.sentAt)}${(artifact.manifest.responses?.length ?? 0) > 1 ? ` · ${response.channel}` : ''}`}
                />
              ))}
            </RowList>
          ) : null}
        </Section>
      ) : null}
    </>
  )
}
