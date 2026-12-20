import { useId, useState } from 'react'

import { toastError } from '../app/mutations'
import { SelectField } from '../ui'
import { JOINS, joinsChoice, MOODS, useRoom, useSetRoom, type RoomMood } from './room'

/**
 * In a group's members panel: how its agents join in, and how readily each
 * one does. Shown when the group has an agent that takes reply requests.
 */
export function RoomSettings({ conversationId }: { conversationId: string }) {
  const room = useRoom(conversationId)
  const setRoom = useSetRoom(conversationId)
  const [busy, setBusy] = useState(false)
  const heading = useId()
  const data = room.data
  if (!data || data.members.length === 0) return null
  const change = (input: Parameters<typeof setRoom>[0]) => {
    setBusy(true)
    void setRoom(input)
      .catch((reason: unknown) => toastError('The setting wasn’t changed', reason))
      .finally(() => setBusy(false))
  }
  const on = data.mood !== 'off'
  return (
    <section aria-labelledby={heading} className="aw-room">
      <h3 id={heading}>How agents join in</h3>
      <SelectField
        disabled={busy}
        hint={
          on
            ? `Up to ${data.wakes} agents get a look, one at a time. Each one answers, reacts or stays quiet, and nobody else is asked after ${data.answers} answers.`
            : 'Each agent here is asked to reply to every message.'
        }
        label="After someone writes"
        onChange={(event) => change({ mood: event.target.value as RoomMood })}
        value={data.mood}
      >
        {MOODS.map((mood) => (
          <option key={mood.value} value={mood.value}>
            {mood.label}
          </option>
        ))}
      </SelectField>
      {on ? (
        <ul className="aw-room__agents">
          {data.members.map((member) => (
            <li className="aw-room__agent" key={member.accountId}>
              <span className="aw-room__name">{member.displayName}</span>
              <SelectField
                aria-label={`How often ${member.displayName} joins in`}
                compact
                disabled={busy}
                onChange={(event) => change({ chattiness: [{ account: member.accountId, chattiness: Number(event.target.value) }] })}
                value={joinsChoice(member.chattiness)}
              >
                {JOINS.map((choice) => (
                  <option key={choice.value} value={choice.value}>
                    {choice.label}
                  </option>
                ))}
              </SelectField>
            </li>
          ))}
        </ul>
      ) : null}
    </section>
  )
}
