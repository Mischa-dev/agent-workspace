import type { OpOutput } from '../api/ops'
import { StatusChip, formatFullDate, formatRelative, type IconName } from '../ui'

export type Reach = OpOutput<'agent_settings_get'>['reach']

const REACH: Record<Reach, { icon: IconName; label: string; tone: 'success' | 'muted' | 'warning'; explained: string }> = {
  online: { icon: 'circle-check', label: 'Online', tone: 'success', explained: 'It was in touch in the last few minutes.' },
  asleep: { icon: 'clock', label: 'Asleep', tone: 'muted', explained: 'It isn’t running. It wakes when someone asks it something.' },
  offline: { icon: 'circle-alert', label: 'Offline', tone: 'warning', explained: 'It isn’t running, and nothing here can wake it.' },
  never_connected: { icon: 'circle-alert', label: 'Never connected', tone: 'warning', explained: 'It hasn’t been in touch since it was added.' },
  off: { icon: 'circle-minus', label: 'Turned off', tone: 'muted', explained: 'Someone turned it off here.' },
}

/** Whether an agent can answer now, in a word that's true: never “active” for one whose computer is off. */
export function AgentReach({ lastSeenAt, reach }: { lastSeenAt?: string | null; reach: Reach }) {
  const { explained, icon, label, tone } = REACH[reach]
  const since = reach === 'offline' && lastSeenAt ? formatRelative(lastSeenAt) : null
  return (
    <span title={lastSeenAt ? `${explained} Last in touch ${formatFullDate(lastSeenAt)}.` : explained}>
      <StatusChip icon={icon} tone={tone}>
        {since ? `${label}, last seen ${since}` : label}
      </StatusChip>
    </span>
  )
}
