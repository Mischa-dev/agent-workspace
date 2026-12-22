// What a request card (W1.24) shows, apart from the piece so the shell can read it without drawing.
import { isApiError, isUnavailable } from '../api/errors'

export function requestChanged(error: unknown) {
  if (!isApiError(error)) return false
  // Losing the addressed role is a field error on requestId. Keep ordinary
  // text or option validation errors in the existing form.
  const details = error.details as { field?: string } | undefined
  return isUnavailable(error) || error.code === 'conflict' || error.status === 409 ||
    (error.code === 'invalid_request' && details?.field === 'requestId')
}

/** What a request card shows: a question, an approval, a proposal or work to check, and its answer once given. */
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
  /** Work to check: what changed, a line each. */
  changes?: readonly string[] | null
  /** Work to check: the message that holds it. */
  messageId?: string | null
}

/** How the answer reads: yes, no, or something else. */
export function answerStyle(request: Pick<RequestCardData, 'answer' | 'options'>): 'approve' | 'deny' | null {
  const id = request.answer?.optionId
  const style = request.options.find((option) => option.id === id)?.style ?? id
  return style === 'approve' || style === 'deny' ? style : null
}

export type RequestAnswer = { optionId?: string; text?: string }

/** The words of an answer: the option picked and any words typed with it. */
export function answerText(answer: NonNullable<RequestCardData['answer']>): string {
  return [answer.label, answer.text].filter(Boolean).join(': ') || 'answered'
}

/** What became of a request that is no longer open. */
export function settledText(request: RequestCardData): string {
  if (request.kind === 'result') {
    const style = request.status === 'answered' ? answerStyle(request) : null
    const words = request.answer?.text
    if (style === 'approve') return words ? `Approved: ${words}` : 'Approved.'
    if (style === 'deny') return words ? `Sent back: ${words}` : 'Sent back.'
    if (request.status === 'cancelled') return 'Nothing left to check here.'
  }
  if (request.status === 'answered' && request.answer) return `Answered: ${answerText(request.answer)}`
  if (request.status === 'answered') return 'Answered.'
  if (request.status === 'expired') return 'Nobody answered in time.'
  if (request.status === 'superseded') return 'A newer request replaced this one.'
  return 'This request was withdrawn.'
}
