import type { WhileWorking } from './types'

export type SendMode = WhileWorking | 'stop'

/** How a message sent while an agent works reaches it (AWD-350). */
export type SendModes = {
  /** Who is at work: a name, or how many. */
  who: string
  several: boolean
  value: SendMode
  onChange: (mode: SendMode) => void
}

export const SEND_MODES: { value: SendMode; label: string }[] = [
  { value: 'steer', label: 'Tell it now' },
  { value: 'queue', label: 'Do next' },
  { value: 'stop', label: 'Stop and send' },
]
