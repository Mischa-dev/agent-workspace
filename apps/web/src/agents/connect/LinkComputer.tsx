import { useEffect, useEffectEvent, useRef } from 'react'
import { useQuery } from '@tanstack/react-query'

import { opQuery, useOp } from '../../api/ops'
import { useWorkspaceId } from '../../app/workspace'
import { Banner, Button, Dots, Icon, ListSkeleton, describeError, formatFullDate, formatTime } from '../../ui'
import { CommandLine } from './CommandLine'
import { computersOf } from './model'
import './connect.css'

/** How long a computer that is linked has to say which agents are on it. */
const LOOKING_MS = 15_000

/**
 * Link a computer with one pasted line (AWD-351), and watch it arrive. The
 * line works once; a new one is a press away.
 */
export function LinkComputer({ onLinked }: { onLinked: (hostId: string) => void }) {
  const workspaceId = useWorkspaceId() ?? undefined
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
  // Linked comes first, what is on it a moment later: go on when both are in.
  const hosts = useQuery({ ...opQuery('host_list', {}, { workspaceId }), enabled: Boolean(hostId), refetchInterval: 1000, staleTime: 0 })
  const found = Boolean(hostId) && computersOf(hosts.data?.hosts ?? []).some((computer) => computer.id === hostId)
  const told = useRef<string | null>(null)
  const go = useEffectEvent((id: string) => {
    if (told.current === id) return
    told.current = id
    onLinked(id)
  })
  useEffect(() => {
    if (!hostId) return
    const timer = window.setTimeout(() => go(hostId), found ? 0 : LOOKING_MS)
    return () => window.clearTimeout(timer)
  }, [found, hostId])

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
            <Icon name="check" size={16} /> {state.data?.host?.name ?? 'Your computer'} is linked. Looking for agents on it <Dots />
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
