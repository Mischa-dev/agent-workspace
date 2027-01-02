import { here, spaceHref } from '../app/href'
import { useNavigate } from 'react-router-dom'

import { can } from '../auth/can'
import { useAuthenticatedSession } from '../auth/session'
import { useWorkspaceHref, useWorkspaceId } from '../app/workspace'
import { useShellPage } from '../shell/shellStore'
import { Button, ButtonLink, EmptyState } from '../ui'
import { moduleName } from './names'

// AWD-75: a link into a module that's off opens this page (ModuleGate), not a
// 404. Off means hidden, never deleted, so the page says the thing is still
// there. `scope: 'unknown'` is for a refusal from the server, which says the
// module is off where the thing lives but not whether a workspace switch, the
// space or the viewer's role there turned it off, so it names no switch.
// `scope: 'space'` is a module the workspace has on and this space doesn't
// use (someone's own space holds no tasks): it leads back into the space.

export function TurnedOffPage({ module, personal = false, scope = 'workspace', spaceId }: { module: string; personal?: boolean; scope?: 'workspace' | 'space' | 'unknown'; spaceId?: string }) {
  const session = useAuthenticatedSession()
  const navigate = useNavigate()
  const workspaceId = useWorkspaceId()
  const href = useWorkspaceHref()
  const name = moduleName(module)
  useShellPage({ mainClassName: 'aw-main--page' })
  const manages = session.organizations.some(
    (organization) => organization.id === workspaceId && can(organization, 'modules.manage'),
  )
  if (scope === 'space' && spaceId) {
    // The workspace has it on, so it is this space: its kind doesn't hold
    // it, or it is off there or for the person's role there. Only the first
    // is known here, so the other two are said together.
    return (
      <div className="aw-page" role="status">
        <EmptyState
          action={
            <>
              <ButtonLink to={spaceHref(spaceId, '/docs')} variant="primary">
                {personal ? 'Open My space' : 'See what’s in this space'}
              </ButtonLink>
              {personal ? null : <Button onClick={() => navigate(href('/home'))}>Go to Home</Button>}
            </>
          }
          icon="info"
          title={personal ? `My space doesn’t hold ${name.toLowerCase()}` : `${name} is turned off`}
        >
          {personal
            ? `My space is for your own drafts: pages, sheets, whiteboards, collections and artifacts. For ${name.toLowerCase()}, open a project.`
            : `${name} is on in this workspace, and off in this space or for your role there, so it’s hidden from you. Nothing was deleted, and it comes back when it’s turned on again.`}
        </EmptyState>
      </div>
    )
  }
  if (scope === 'unknown') {
    return (
      <div className="aw-page" role="status">
        <EmptyState
          action={
            <Button onClick={() => navigate(href('/home'))} variant="primary">
              Go to Home
            </Button>
          }
          icon="info"
          title={`${name} is turned off`}
        >
          {`${name} is turned off where this lives, so it's hidden from you. Nothing was deleted, and it comes back when it's turned on again.`}
        </EmptyState>
      </div>
    )
  }
  return (
    <div className="aw-page" role="status">
      <EmptyState
        action={
          <>
            <Button onClick={() => navigate(href('/home'))} variant="primary">
              Go to Home
            </Button>
            {manages ? <ButtonLink to={here('/settings/workspace/features')}>Turn features on or off</ButtonLink> : null}
          </>
        }
        icon="info"
        title={`${name} is turned off`}
      >
        {manages
          ? `This workspace has ${name} switched off, so what it holds is hidden. Nothing was deleted: turn it back on in Settings and everything comes back.`
          : `This workspace has ${name} switched off, so what it holds is hidden. Nothing was deleted; a workspace owner or admin can turn it back on.`}
      </EmptyState>
    </div>
  )
}
