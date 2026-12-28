import { useInfiniteQuery, useQuery, useQueryClient } from '@tanstack/react-query'
import { useState } from 'react'

import type { ArtifactResponseView, ArtifactView } from '../api/generated/operations'
import { callOp, invalidateOps, opKey, opQuery } from '../api/ops'
import { Button, DetailList, EmptyState, ErrorState, ListSkeleton, Row, RowList, Section, SegmentedControl, StatusChip, countLabel, describeError, formatRelative, showToast } from '../ui'
import { REVIEW_FILTERS, payloadLines, reviewLine, type ReviewFilter } from './model'

/** How many responses are read at a time; the rest follow on "Show more". */
const PAGE = 100

/** What an artifact collected, for those who manage its responses: each poll's tally and every response as it was sent. */
export function ArtifactResponses({ artifact }: { artifact: ArtifactView }) {
  // Oldest first, a page at a time: each page reads on from the last
  // response of the one before, so none past the first hundred is out of reach.
  const client = useQueryClient()
  const [filter, setFilter] = useState<ReviewFilter>('all')
  const [deciding, setDeciding] = useState<string | null>(null)
  const narrowed = filter === 'all' ? {} : { review: filter }
  const responses = useInfiniteQuery({
    queryKey: opKey('artifact_response_list', { artifactId: artifact.id, ...narrowed }),
    queryFn: ({ pageParam, signal }) =>
      callOp('artifact_response_list', { artifactId: artifact.id, limit: PAGE, ...narrowed, ...(pageParam ? { after: pageParam } : {}) }, { signal, retries: 0 }),
    initialPageParam: null as string | null,
    getNextPageParam: (last) => (last.responses.length === PAGE ? (last.responses[last.responses.length - 1]?.id ?? null) : null),
  })
  const sent = responses.data?.pages.flatMap((page) => page.responses) ?? []
  const counts = responses.data?.pages[0]?.counts ?? {}
  const total = Object.values(counts).reduce((sum, count) => sum + count, 0)
  const waiting = responses.data?.pages[0]?.waiting ?? 0
  // A decision is about one response and changes nothing it says. The lists
  // (every filter's) are read again, so the response moves to where it now belongs.
  const decide = async (response: ArtifactResponseView, decision: 'approved' | 'declined' | 'waiting') => {
    if (deciding) return
    setDeciding(response.id)
    try {
      await callOp('artifact_response_review', { artifactId: artifact.id, responseId: response.id, decision })
      await invalidateOps(client, ['artifact_response_list'])
    } catch (error) {
      showToast({ tone: 'danger', title: 'The decision wasn’t saved', description: describeError(error).message })
    } finally {
      setDeciding(null)
    }
  }
  // What earlier designs collected stays readable when the current one no longer asks for it.
  const asks = Boolean(artifact.manifest.responses?.length)
  const severalChannels = Math.max(artifact.manifest.responses?.length ?? 0, Object.keys(counts).length) > 1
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
      {asks || total > 0 ? (
        <Section description={asks ? undefined : 'Sent to an earlier design. This one doesn’t ask for responses.'} title="Responses">
          {responses.isPending ? <ListSkeleton label="Loading responses" rows={3} /> : null}
          {responses.isError ? <ErrorState error={responses.error} onRetry={() => void responses.refetch()} title="Responses didn’t load" /> : null}
          {total > 0 ? (
            <div className="aw-artifact__review-bar">
              <SegmentedControl
                label="Show responses"
                onChange={setFilter}
                options={REVIEW_FILTERS.map((option) => ({ value: option.value, label: option.value === 'waiting' && waiting > 0 ? `${option.label} (${waiting})` : option.label }))}
                value={filter}
              />
            </div>
          ) : null}
          {responses.isSuccess && sent.length === 0 ? (
            total > 0 ? (
              <EmptyState icon="inbox" title={filter === 'waiting' ? 'Nothing waits for a decision' : `No ${filter} responses`} />
            ) : (
              <EmptyState icon="inbox" title="No responses yet">
                {artifact.retention === 'scratch' ? 'A temporary artifact doesn’t take responses. Keep it to start collecting.' : 'Responses show up here as people send them.'}
              </EmptyState>
            )
          ) : null}
          {sent.length ? (
            <RowList label="Responses">
              {sent.map((response) => (
                <Row
                  actions={
                    response.review ? (
                      <Button aria-label={`Take back the decision on ${response.sentByName}’s response`} busy={deciding === response.id} onClick={() => void decide(response, 'waiting')} size="sm" variant="ghost">
                        Take back
                      </Button>
                    ) : (
                      <>
                        <Button aria-label={`Decline ${response.sentByName}’s response`} disabled={deciding === response.id} onClick={() => void decide(response, 'declined')} size="sm" variant="ghost">
                          Decline
                        </Button>
                        <Button aria-label={`Approve ${response.sentByName}’s response`} busy={deciding === response.id} onClick={() => void decide(response, 'approved')} size="sm">
                          Approve
                        </Button>
                      </>
                    )
                  }
                  aside={
                    response.review ? (
                      <StatusChip tone={response.review === 'approved' ? 'success' : 'muted'}>{reviewLine(response)}</StatusChip>
                    ) : null
                  }
                  className="aw-artifact__response"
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
                  title={`${response.sentByName} · ${formatRelative(response.sentAt)}${severalChannels ? ` · ${response.channel}` : ''}`}
                />
              ))}
            </RowList>
          ) : null}
          {responses.hasNextPage ? (
            <p className="aw-artifact__more">
              <span>{total > sent.length ? `Showing ${sent.length} of ${total} responses, oldest first.` : `Showing the first ${sent.length} responses.`}</span>
              <Button busy={responses.isFetchingNextPage} onClick={() => void responses.fetchNextPage()} size="sm" variant="ghost">
                Show more
              </Button>
            </p>
          ) : null}
        </Section>
      ) : null}
    </>
  )
}
