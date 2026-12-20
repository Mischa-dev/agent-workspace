import { useEffect, useState } from 'react'
import { useQuery, useQueryClient } from '@tanstack/react-query'

import { callOp, newRequestId, opKey, opQuery } from '../api/ops'
import type { WhiteboardFacilitationGetOutput, WhiteboardVoting } from '../api/generated/operations'
import { toastError } from '../app/mutations'
import type { MenuEntry } from '../ui'

/** A board's voting and timer as the server last told them, and when it did. */
export type FacilitationRead = { data: WhiteboardFacilitationGetOutput | undefined; readAt: number }

/**
 * A board's voting session and timer (AWD-340), read as whoever looks. An
 * event that names the board has every open copy read them again
 * (`whiteboards/live.ts`).
 */
export function useFacilitation(whiteboardId: string, enabled: boolean): FacilitationRead {
  const query = useQuery({ ...opQuery('whiteboard_facilitation_get', { whiteboardId }), enabled, staleTime: 30_000 })
  // Not read where it isn't shown, even when another screen left it in the cache.
  return { data: enabled ? query.data : undefined, readAt: query.dataUpdatedAt }
}

/**
 * Seconds a timer has left. The server says what was left when it was read;
 * the time since is this screen's own, so a clock that is off still counts
 * down right. Negative once it has run out.
 */
export function timerLeft(remainingSeconds: number, readAt: number, now: number) {
  return Math.ceil(remainingSeconds - (now - readAt) / 1000)
}

/** 4:05, or 1:02:09 past an hour. */
export function clockText(seconds: number) {
  const left = Math.max(0, seconds)
  const hours = Math.floor(left / 3600)
  const minutes = Math.floor((left % 3600) / 60)
  const rest = String(left % 60).padStart(2, '0')
  return hours ? `${hours}:${String(minutes).padStart(2, '0')}:${rest}` : `${minutes}:${rest}`
}

/** The time, read again every second while something counts down. */
export function useSeconds(running: boolean) {
  const [now, setNow] = useState(() => Date.now())
  useEffect(() => {
    if (!running) return
    const timer = window.setInterval(() => setNow(Date.now()), 1000)
    return () => window.clearInterval(timer)
  }, [running])
  return now
}

/** What the votes line says to one person. */
export function votesText(votesLeft: number, votesEach: number) {
  if (votesLeft === 0) return 'You’ve used all your votes'
  if (votesLeft === votesEach) return votesEach === 1 ? 'You have one vote' : `You have ${votesEach} votes`
  return votesLeft === 1 ? 'You have one vote left' : `You have ${votesLeft} votes left`
}

export function votersText(voters: number) {
  if (voters === 0) return 'Nobody has voted yet'
  return voters === 1 ? 'One person has voted' : `${voters} people have voted`
}

/**
 * The board's voting and timer writes. Each answers with the session as
 * this person now sees it, which is shown at once; everyone else's open
 * board hears the event and reads its own.
 */
export function useFacilitationWrites(whiteboardId: string) {
  const queryClient = useQueryClient()
  const [busy, setBusy] = useState(false)
  const settle = async (write: Promise<WhiteboardFacilitationGetOutput>, failed: string) => {
    setBusy(true)
    try {
      queryClient.setQueryData(opKey('whiteboard_facilitation_get', { whiteboardId }), await write)
      return true
    } catch (reason) {
      toastError(failed, reason)
      return false
    } finally {
      setBusy(false)
    }
  }
  return {
    busy,
    vote: (elementId: string, on: boolean) =>
      settle(callOp('whiteboard_vote_set', { whiteboardId, elementId, on }, { requestId: newRequestId() }), on ? 'Your vote wasn’t counted' : 'Your vote wasn’t taken back'),
    endVoting: () => settle(callOp('whiteboard_voting_stop', { whiteboardId }, { requestId: newRequestId() }), 'Voting wasn’t ended'),
    setTimer: (seconds: number) =>
      settle(callOp('whiteboard_timer_set', { whiteboardId, seconds }, { requestId: newRequestId() }), seconds ? 'The timer wasn’t started' : 'The timer wasn’t stopped'),
  }
}

/** The lengths the timer offers, in minutes. */
const TIMER_MINUTES = [1, 3, 5, 10, 15]

/** The menu that runs a session: start or end voting, start or stop the timer. */
export function sessionMenu({
  facilitation,
  onEndVoting,
  onSetTimer,
  onStartVoting,
}: {
  facilitation: WhiteboardFacilitationGetOutput
  onEndVoting: () => void
  onSetTimer: (seconds: number) => void
  onStartVoting: () => void
}): MenuEntry[] {
  const timing = Boolean(facilitation.timer)
  return [
    facilitation.voting?.open
      ? { label: 'End voting and show results', icon: 'checklist', onSelect: onEndVoting }
      : { label: 'Start voting…', icon: 'checklist', onSelect: onStartVoting },
    { separator: true },
    ...TIMER_MINUTES.map((minutes): MenuEntry => ({ label: minutes === 1 ? 'Timer: 1 minute' : `Timer: ${minutes} minutes`, icon: 'clock', onSelect: () => onSetTimer(minutes * 60) })),
    ...(timing ? [{ label: 'Stop the timer', icon: 'stop', onSelect: () => onSetTimer(0) } satisfies MenuEntry] : []),
  ]
}

/** The ids a voting session draws something over. */
export function votedIds(voting: WhiteboardVoting | null | undefined): string[] {
  if (!voting) return []
  return voting.open ? voting.mine : (voting.tally ?? []).map((line) => line.elementId)
}
