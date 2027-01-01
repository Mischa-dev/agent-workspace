export type ApiErrorBody = {
  code?: string
  message?: string
  details?: unknown
}

export class ApiError extends Error {
  readonly status: number
  readonly code: string
  readonly details: unknown
  readonly requestId: string | null

  constructor({
    status,
    code,
    message,
    details,
    requestId,
  }: {
    status: number
    code: string
    message: string
    details?: unknown
    requestId?: string | null
  }) {
    super(message)
    this.name = 'ApiError'
    this.status = status
    this.code = code
    this.details = details
    this.requestId = requestId ?? null
  }
}

export function isApiError(error: unknown): error is ApiError {
  return error instanceof ApiError
}

/** A missing record or a refusal invalidates its preview. A transient
 * connection failure still permits reading the last available content. */
export function isUnavailable(error: unknown) {
  return isApiError(error) && (
    error.code === 'not_found' || error.code === 'permission_denied' ||
    error.status === 401 || error.status === 403 || error.status === 404 || error.status === 410
  )
}

/**
 * Lists and previews which can show known data on a transient failure.
 * A retry could mask a first refusal. Drop that preview even if it was
 * being prefetched. Other queries may need their last verified route to
 * navigate away, so they keep the app's usual error handling.
 */
export const previewQuery = {
  meta: { clearOnRefusal: true },
  retry: (failures: number, error: unknown) => failures < 1 && !isUnavailable(error),
}
