import { isRunEvent, type RealtimeEnvelope } from './realtimeModel'

/**
 * Runs that just finished, for whoever wants to say so (W1.24: the toast
 * with Open and its pull request). The event carries ids and the state
 * only; a listener reads the run itself, with its reader's access.
 */
type Listener = (runId: string) => void

const listeners = new Set<Listener>()

export function onRunFinished(listener: Listener) {
  listeners.add(listener)
  return () => {
    listeners.delete(listener)
  }
}

export function announceRunFinished(envelope: RealtimeEnvelope) {
  // A run's record says what happened to it (`change`); a finished run can
  // still report its cost afterwards, which is not finishing again.
  if (!isRunEvent(envelope.type) || envelope.payload.change !== 'finished') return
  const runId = envelope.payload.runId ?? envelope.payload.run_id
  if (typeof runId !== 'string' || !runId) return
  for (const listener of listeners) listener(runId)
}
