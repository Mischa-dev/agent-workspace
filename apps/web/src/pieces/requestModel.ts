// What a request card (W1.24) shows, apart from the piece so the shell can read it without drawing.
import { isApiError } from '../api/errors'

/** Refusals can arrive in a successful operation envelope or as an HTTP error. */
export function requestUnavailable(error: unknown) {
  return isApiError(error) && (
    error.code === 'not_found' || error.code === 'permission_denied' || error.status === 403 || error.status === 404
  )
}

export function requestChanged(error: unknown) {
  if (!isApiError(error)) return false
  // Losing the addressed role is a field error on requestId. Keep ordinary
  // text or option validation errors in the existing form.
  const details = error.details as { field?: string } | undefined
  return requestUnavailable(error) || error.code === 'conflict' || error.status === 409 ||
    (error.code === 'invalid_request' && details?.field === 'requestId')
}

/** What a request card shows: a question, an approval or a proposal someone raised, and its answer once given. */
export type RequestCardData = {
  id: string
  kind: string
  /** open, answered, expired, cancelled or superseded */
  status: string
  title: string
  detail?: string | null
  options: ReadonlyArray<{ id: string; label: string; style?: string | null }>
  allowText: boolean
  answer?: { optionId?: string | null; label?: string | null; text?: string | null } | null
}

export type RequestAnswer = { optionId?: string; text?: string }

/** The words of an answer: the option picked and any words typed with it. */
export function answerText(answer: NonNullable<RequestCardData['answer']>): string {
  return [answer.label, answer.text].filter(Boolean).join(': ') || 'answered'
}

/** What became of a request that is no longer open. */
export function settledText(request: RequestCardData): string {
  if (request.status === 'answered' && request.answer) return `Answered: ${answerText(request.answer)}`
  if (request.status === 'answered') return 'Answered.'
  if (request.status === 'expired') return 'Nobody answered in time.'
  if (request.status === 'superseded') return 'A newer request replaced this one.'
  return 'This request was withdrawn.'
}
