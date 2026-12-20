import { useQuery } from '@tanstack/react-query'
import { lazy, Suspense, type ReactNode } from 'react'
import { Navigate, useLocation, useParams } from 'react-router-dom'

import { requestJson } from '../api/client'
import { isApiError } from '../api/errors'
import { callOp } from '../api/ops'
import { legacyPathOf, spaceHref } from '../app/href'
import { useWorkspaceId } from '../app/workspace'
import { useProjectExperience, useWorkspaceExperience } from '../experience/layout'
import { useProject } from '../projects/hooks'
import { runKeys } from '../runs/keys'
import { whiteboardKeys } from '../whiteboards/keys'
import { moduleSwitchable } from './ownership'
import { moduleOfPath } from './pageOwners'

// AWD-75: a link into a module that's off opens the turned-off page, not a 404.
// That page loads only when it's needed.
const TurnedOffPage = lazy(() => import('./TurnedOffPage').then((module) => ({ default: module.TurnedOffPage })))

/** Where a board or run is. */
type Owner = { projectId?: string | null; organizationId: string }

/**
 * Renders `children`, or the turned-off page when the page's module is off for
 * the person. For a module that can be off, it shows `waiting` until the
 * person's module settings have loaded, so a page that may be off never shows
 * first; the address stays as it is, and the page shows once they say it's
 * on. Where the settings can't load, every module counts as on, as before.
 * A whiteboard's or a run's page follows its own project (or the workspace,
 * for a board across one), not Home's: it waits for the board or run too,
 * and where that can't load the page shows and says so itself. A task key
 * opens its task's project, whose own page decides.
 * This hides pages in the app; the server checks access on its own.
 */
export function ModuleGate({ children, waiting }: { children: ReactNode; waiting: ReactNode }) {
  const { pathname } = useLocation()
  const { projectId, whiteboardId, runId, taskKey } = useParams()
  const homeId = useWorkspaceId()
  // The same request and cache entry as the board's or run's own page
  // (whiteboardKeys.detail, runKeys.view), so it's asked for once.
  const id = whiteboardId ?? runId ?? ''
  const target = useQuery({
    queryKey: whiteboardId ? whiteboardKeys.detail(id) : runKeys.view(id),
    queryFn: ({ signal }): Promise<Owner & { whiteboard?: Owner }> =>
      whiteboardId
        ? requestJson(`/api/v1/whiteboards/${encodeURIComponent(id)}`)
        : callOp('run_detail_get', { runId: id }, { signal, retries: 0 }),
    enabled: !!id,
  })
  const shown = target.data?.whiteboard ?? target.data
  const inProject = projectId ?? shown?.projectId
  const project = useProjectExperience(inProject)
  const workspace = useWorkspaceExperience(shown?.organizationId ?? homeId)
  const module = moduleOfPath(pathname)
  // The page's own cached read of its space: what kind it is says why a
  // module isn't there.
  const space = useProject(inProject ?? '')
  const experience = inProject ? project : workspace
  if (module && moduleSwitchable(module) && !taskKey) {
    // The server refused the lookup because the module is off where the
    // thing is: that is the answer.
    if (id && !shown && refusedAsOff(target.error, module)) {
      return (
        <Suspense fallback={waiting}>
          <TurnedOffPage module={module} scope="unknown" />
        </Suspense>
      )
    }
    if (id && !shown) return target.isError ? children : waiting
    if (experience.modules === 'loading') return waiting
    if (!experience.moduleOn(module)) {
      // On in the workspace and off here: the space doesn't hold it (someone's
      // own space has no tasks or chat), or it is off there or for the
      // person's role there. A space that isn't a project still opens by its
      // own address (`/projects/<id>`, nothing after it), on the Docs every
      // space has.
      const here = inProject && workspace.modules === 'known' && workspace.moduleOn(module) ? inProject : null
      const kind = here ? space.data?.kind : undefined
      if (here && space.isPending) return waiting
      if (projectId && (kind === 'personal' || kind === 'workspace') && legacyPathOf(pathname).split('/').filter(Boolean).length === 2) {
        return <Navigate replace to={spaceHref(projectId, '/docs')} />
      }
      return (
        <Suspense fallback={waiting}>
          <TurnedOffPage module={module} personal={kind === 'personal'} scope={here ? 'space' : 'workspace'} spaceId={here ?? undefined} />
        </Suspense>
      )
    }
  }
  return children
}

/** Whether `error` is the server saying `module` is off where the thing is. */
function refusedAsOff(error: unknown, module: string): boolean {
  if (!isApiError(error) || !error.details || typeof error.details !== 'object') return false
  const details = error.details as { reason?: unknown; module?: unknown }
  return details.reason === 'module_off' && (details.module === undefined || details.module === module)
}
