import { useQuery } from '@tanstack/react-query'

import { opQuery } from '../api/ops'
import { queryKeys } from '../api/queryKeys'
import { thingQuery } from '../modules/references/thingQuery'
import { Banner } from '../ui'
import { shortCommit } from './model'

/**
 * Says when a pull request this artifact is about has moved on since the
 * design on screen was made from it: the design names the commit it shows,
 * and the pull request's branch is at another one now. It asks only for
 * pull requests the reader may see, and says nothing until one differs.
 */
export function SourceMoved({ artifactId, commit }: { artifactId: string; commit: string }) {
  const linked = useQuery({ ...thingQuery('artifact', artifactId), queryKey: queryKeys.thingReferences('artifact', artifactId) })
  // The pull requests it says it is about. Read here and not through the
  // code links' own module, which would become a chunk every page waits for.
  const pulls = (linked.data?.links ?? []).filter((link) => link.kind === 'about' && link.direction === 'outgoing' && link.other.kind === 'pull_request')
  return (
    <>
      {pulls.map((pull) => (
        <PullMoved commit={commit} id={pull.other.id} key={pull.other.id} title={pull.other.title} />
      ))}
    </>
  )
}

function PullMoved({ commit, id, title }: { commit: string; id: string; title: string }) {
  const read = useQuery({ ...opQuery('pull_request_get', { identifier: id }), retry: false })
  if (!read.data || read.data.headSha === commit) return null
  return (
    <Banner tone="warning">
      {title} is at {shortCommit(read.data.headSha)} now. This design was made from {shortCommit(commit)}, so it may be out of date.
    </Banner>
  )
}
