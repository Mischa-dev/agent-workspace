import { useState } from 'react'

import { Button, describeError } from '../ui'
import type { Room } from './room'

/**
 * The one line a casual group shows under its messages: that a round is
 * going (with Stop), or how the last one ended (with a way to ask for
 * more). It says when nobody picked a message up, so quiet agents and
 * absent ones don't look the same.
 */
export function RoomLine({
  onMore,
  onStop,
  room,
  writing,
}: {
  /** "Anyone else?": two more are asked. */
  onMore: () => Promise<unknown>
  onStop: () => Promise<unknown>
  room: Room
  /**
   * Someone is writing. Someone told to look who hasn't come is not a
   * round going: once the round has closed the line says nobody picked it up.
   */
  writing: boolean
}) {
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  if (room.mood === 'off') return null
  const going = room.open || writing
  if (!going && !room.lastRound) return null
  const run = (action: () => Promise<unknown>, failure: string) => {
    setBusy(true)
    setError(null)
    action()
      .catch((reason: unknown) => setError(`${failure} ${describeError(reason).message}`))
      .finally(() => setBusy(false))
  }
  const ended =
    room.lastRound === 'unreached'
      ? 'Nobody picked this up. They may not be connected.'
      : room.lastRound === 'passed'
        ? 'Nobody had anything to add.'
        : null
  return (
    <div className="aw-agents-at-work aw-room-line" role="status">
      {going ? <span className="aw-agents-at-work__text">Seeing who joins in…</span> : ended ? <span className="aw-agents-at-work__text">{ended}</span> : null}
      {going ? (
        <Button busy={busy} icon="stop" onClick={() => run(onStop, 'They weren’t stopped.')} size="sm" variant="ghost">
          Stop
        </Button>
      ) : (
        <Button busy={busy} onClick={() => run(onMore, 'Nobody else was asked.')} size="sm" variant="ghost">
          {room.lastRound === 'unreached' ? 'Ask again' : 'Anyone else?'}
        </Button>
      )}
      {error ? (
        <span className="aw-agents-at-work__error" role="alert">
          {error}
        </span>
      ) : null}
    </div>
  )
}
