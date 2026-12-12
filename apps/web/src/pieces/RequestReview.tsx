import { useQuery, useQueryClient } from '@tanstack/react-query'
import { useState, type ReactNode } from 'react'

import { isUnavailable } from '../api/errors'
import { opQuery } from '../api/ops'
import { Banner, Button, Decision } from '../ui'
import { RequestCard, type RequestCardData } from './RequestCard'

type ReviewProps = {
  summary: Pick<RequestCardData, 'id' | 'title'> | RequestCardData
  heading?: ReactNode
  titleAs?: 'h2' | 'h3'
  defer?: boolean
  onAnswered: () => void | Promise<void>
  variant?: 'card' | 'inline'
}

/** A summary can name a request without saying who can answer it. Resolve
 * the selected one only, using the server's current audience and options. */
export function RequestReview({ defer = false, ...props }: ReviewProps) {
  // A new interrupt must not collapse a question someone is answering.
  const [opened, setOpened] = useState(!defer)
  if (!defer && !opened) setOpened(true)
  if (defer && !opened) {
    return (
      <Decision context={props.heading} title={props.summary.title} titleAs={props.titleAs}>
        <div><Button onClick={() => setOpened(true)} size="sm">Show request</Button></div>
      </Decision>
    )
  }
  return <ResolvedRequest {...props} />
}

function ResolvedRequest({ summary, heading, titleAs, onAnswered, variant }: ReviewProps) {
  const client = useQueryClient()
  const settled = 'status' in summary && summary.status !== 'open' ? summary : null
  const options = opQuery('request_get', { requestId: summary.id })
  // Mount the observer on disclosure. Even a warm cache must wait for
  // permission fetched since the reader opened this request.
  const query = useQuery({ ...options, enabled: !settled, refetchOnMount: 'always', retry: false })
  const data = query.data
  if (settled) {
    return <RequestCard canAnswer={false} heading={heading} key={summary.id} request={settled} titleAs={titleAs} variant={variant} />
  }
  if (query.isFetchedAfterMount && !query.isError && data && data.request.id === summary.id) {
    return (
      <RequestCard
        canAnswer={data.mayAnswer}
        heading={heading}
        key={summary.id}
        onAnswered={(answer) => {
          client.setQueryData(options.queryKey, { request: answer, mayAnswer: false })
          return onAnswered()
        }}
        onRefresh={() => query.refetch()}
        request={data.request}
        titleAs={titleAs}
        variant={variant}
      />
    )
  }

  return (
    <Decision aria-busy={query.isFetching} context={heading} title={summary.title} titleAs={titleAs}>
      {query.isPaused ? (
        <Banner title="Reconnect to load this request." tone="offline" />
      ) : isUnavailable(query.error) ? (
        <p className="aw-request__note">This request isn’t available.</p>
      ) : query.isError || (query.isFetchedAfterMount && data?.request.id !== summary.id) ? (
        <Banner onRetry={() => void query.refetch()} title="The request didn’t load." tone="warning" />
      ) : (
        <p className="aw-request__note" role="status">Loading request…</p>
      )}
    </Decision>
  )
}
