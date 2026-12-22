import { useEffect, useRef } from 'react'
import { useQuery, useQueryClient } from '@tanstack/react-query'

import { invalidateOps, opQuery, useOp } from '../../api/ops'
import { useWorkspaceId } from '../../app/workspace'
import { Banner, Button, Dots, Icon, ListSkeleton, describeError, formatFullDate, formatTime } from '../../ui'
import { CommandLine } from './CommandLine'
import './connect.css'

/**
 * Link a computer with one pasted line (AWD-351), and watch it arrive. The
 * line works once; a new one is a press away.
 */
export function LinkComputer({ onLinked }: { onLinked: (hostId: string) => void }) {
  const workspaceId = useWorkspaceId() ?? undefined
  const queryClient = useQueryClient()
  const make = useOp('host_enrolment_create', { workspaceId })
  const { mutate } = make
  useEffect(() => {
    // A tick later, so effects that run twice still make one line, and it reaches this screen.
    const timer = window.setTimeout(() => mutate({ owner: 'person' }), 0)
    return () => window.clearTimeout(timer)
  }, [mutate])
  const enrolmentId = make.data?.enrolmentId
  const state = useQuery({
    ...opQuery('host_enrolment_get', { enrolmentId: enrolmentId ?? '' }, { workspaceId }),
    enabled: Boolean(enrolmentId),
    refetchInterval: ({ state: { data } }) => (data && data.state !== 'waiting' ? false : 2000),
  })
  const hostId = state.data?.state === 'linked' ? state.data.host?.id : undefined
  const told = useRef<string | null>(null)
  useEffect(() => {
    if (!hostId || told.current === hostId) return
    told.current = hostId
    void invalidateOps(queryClient, ['host_list'], workspaceId).then(() => onLinked(hostId))
  }, [hostId, onLinked, queryClient, workspaceId])

  if (make.isError) {
    return (
      <Banner onRetry={() => mutate({ owner: 'person' })} tone="danger">
        {`The line to paste wasn’t made. ${describeError(make.error).message}`}
      </Banner>
    )
  }
  if (!make.data) return <ListSkeleton label="Making the line to paste" rows={1} />
  if (state.data?.state === 'expired') {
    return (
      <div className="aw-connect__wait" role="status">
        <span>That line stopped working because nobody used it in time.</span>
        <Button busy={make.isPending} onClick={() => mutate({ owner: 'person' })} variant="primary">
          Make a new line
        </Button>
      </div>
    )
  }
  return (
    <div className="aw-connect__link" data-part="link-computer">
      <p>Open a terminal on the computer your agents are on, and paste this:</p>
      <CommandLine label="The line to paste" value={make.data.command} />
      <p className="aw-connect__wait" role="status">
        {hostId ? (
          <>
            <Icon name="check" size={16} /> {state.data?.host?.name ?? 'Your computer'} is linked.
          </>
        ) : (
          <>
            <Dots /> Waiting for it to run
          </>
        )}
      </p>
      <p className="aw-quiet">
        macOS and Linux; on Windows, paste it in WSL. It works once, until{' '}
        <span title={formatFullDate(make.data.expiresAt)}>{formatTime(make.data.expiresAt)}</span>. It adds a small program that keeps your
        agents awake, and <code className="aw-inline-code">~/.agent-workspace/link unlink</code> removes it.
      </p>
      {state.isError ? (
        <Banner onRetry={() => void state.refetch()} tone="warning">
          {`We can’t tell yet whether it was linked. ${describeError(state.error).message}`}
        </Banner>
      ) : null}
    </div>
  )
}
