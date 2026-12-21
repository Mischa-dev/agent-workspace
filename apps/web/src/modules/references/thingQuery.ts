import { useQuery } from '@tanstack/react-query'

import { requestJson } from '../../api/client'
import { isApiError, isUnavailable } from '../../api/errors'
import { queryKeys } from '../../api/queryKeys'
import type { Thing, ThingLink } from '../contract'
import { useReferenceShown } from './referenceModules'

/**
 * One thing and its links, as `GET /api/v1/things/{kind}/{id}` answers. The
 * key is the one embeds use, so they share it and realtime refreshes both.
 */
export function thingQuery(kind: string, id: string) {
  return {
    queryKey: queryKeys.thing(kind, id),
    queryFn: () => requestJson<{ thing: Thing; links: ThingLink[] }>(`/api/v1/things/${encodeURIComponent(kind)}/${encodeURIComponent(id)}`),
    retry: (count: number, error: unknown) => !(isApiError(error) && error.status < 500) && count < 2,
  }
}

/** A switch can change while a message is visible. Disabled queries can
 * still return cached data, so check before drawing the preview too. */
export function useReferencedThing(kind: string, id: string) {
  const enabled = useReferenceShown(kind)
  const query = useQuery({ ...thingQuery(kind, id), enabled })
  return enabled && !isUnavailable(query.error) ? query.data?.thing : undefined
}

const ICONS = {
  task: 'checklist',
  page: 'list',
  decision: 'check',
  whiteboard: 'whiteboard',
  thread: 'messages',
  channel: 'hash',
  conversation: 'message',
  project: 'board',
  record: 'table',
  pull_request: 'branch',
  repository: 'branch',
} as const

export function thingIcon(kind: string) {
  return ICONS[kind as keyof typeof ICONS] ?? 'link'
}
