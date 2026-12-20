import { useQuery } from '@tanstack/react-query'

import { listLinks, type LinkHolder } from './api'
import { fileKeys } from './keys'

const holderKey = (holder: LinkHolder) =>
  holder.kind === 'task' ? fileKeys.links('task', holder.taskId) : fileKeys.links('page', holder.pageId)

/** A task's links (its own and its comments') or a page's, kept under the files key factory. */
export function useAttachedLinks(holder: LinkHolder, enabled = true) {
  return useQuery({ queryKey: holderKey(holder), queryFn: () => listLinks(holder), enabled })
}

export { holderKey as linksKey }
