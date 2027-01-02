import { useQuery } from '@tanstack/react-query'
import { Navigate } from 'react-router-dom'

import { opQuery } from '../api/ops'
import { here, spaceHref } from '../app/href'
import { useWorkspaceId } from '../app/workspace'
import { useShellPage } from '../shell/shellStore'
import { ButtonLink, ErrorState, PageSkeleton } from '../ui'

/**
 * My space: the person's own space in this workspace, made the first time
 * they open it. Its address is the same for everyone (`/my-space`), so the
 * rail, the command menu and a link in a message all lead each person to
 * their own; it opens on the space's Docs, where everything in it is listed.
 */
export default function MySpacePage() {
  const workspaceId = useWorkspaceId() ?? undefined
  const mine = useQuery(opQuery('space_personal_get', {}, { workspaceId }))
  useShellPage({ mainClassName: 'aw-main--page' })
  if (mine.data) return <Navigate replace to={spaceHref(mine.data.id, '/docs')} />
  if (mine.isError) {
    return (
      <div className="aw-page">
        <ErrorState
          action={
            <ButtonLink to={here('/home')} variant="primary">
              Go to Home
            </ButtonLink>
          }
          error={mine.error}
          onRetry={() => void mine.refetch()}
          title="My space didn’t open"
        />
      </div>
    )
  }
  return (
    <div aria-busy="true" className="aw-page">
      <PageSkeleton label="Opening My space" />
    </div>
  )
}
