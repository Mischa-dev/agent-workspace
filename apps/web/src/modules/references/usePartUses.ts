import { useQuery } from '@tanstack/react-query'

import type { LinkPart } from '../../api/generated/operations'
import { queryKeys } from '../../api/queryKeys'
import type { Thing } from '../contract'
import { usesOfPart } from './linkParts'
import { thingQuery } from './thingQuery'

/**
 * What names each part of one thing (AWD-340): the pages that show a
 * sheet's chart, the artifacts that read its named range, as far as the
 * reader can see them. It shares "Referenced in"'s list, so realtime keeps
 * both current.
 */
export function usePartUses(kind: string, id: string): (part: LinkPart['kind'], key: string) => Thing[] {
  const query = useQuery({ ...thingQuery(kind, id), queryKey: queryKeys.thingReferences(kind, id) })
  const links = query.data?.links
  return (part, key) => usesOfPart(links, part, key)
}
