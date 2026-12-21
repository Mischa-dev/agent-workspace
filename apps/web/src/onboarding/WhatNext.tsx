import type { ReactNode } from 'react'
import { Link } from 'react-router-dom'

import { here } from '../app/href'
import { useAuthenticatedSession } from '../auth/session'
import { useWorkspaceExperience } from '../experience/layout'
import { workspaceSettingsHref } from '../settings/paths'
import { Button, Icon, Row, RowList, type IconName } from '../ui'
import type { Onboarding } from './api'

/** What a workspace that's set up can do next: short, and only what this person may do. */
export function WhatNext({
  onAddAgent,
  onboarding,
  titleId,
}: {
  /** Given when they left the agent for later: it leads the list. */
  onAddAgent?: () => void
  onboarding: Onboarding
  titleId: string
}) {
  const session = useAuthenticatedSession()
  const experience = useWorkspaceExperience(onboarding.organizationId)
  const manages = onboarding.canManageWorkspace
  const later = onAddAgent && onboarding.canAddAgents && !onboarding.steps.some((step) => step.id === 'agent' && step.done)
  return (
    <section aria-labelledby={titleId} className="aw-onboarding__next">
      <h2 className="aw-onboarding__title" id={titleId}>
        What next
      </h2>
      <RowList label="What next">
        {later ? (
          <Next icon="bot" says="A researcher, a reviewer, a project manager, or one of your own.">
            <Button className="aw-row__link aw-onboarding__rowbutton" onClick={onAddAgent} variant="ghost">
              Add your first agent
            </Button>
          </Next>
        ) : null}
        {session.user.capabilities.createProject && experience.moduleOn('projects') ? (
          <Next icon="plus" says="Say what it’s about, and an agent can help you plan it.">
            <Link className="aw-row__link" to={here('/projects/new')}>
              Start a project
            </Link>
          </Next>
        ) : null}
        {manages ? (
          <Next icon="users" says="They get their own name, agents and private messages.">
            <Link className="aw-row__link" to={workspaceSettingsHref('members')}>
              Invite people
            </Link>
          </Next>
        ) : null}
        {!later && onboarding.canAddAgents ? (
          <Next icon="bot" says="Each one has its own job, name and memory.">
            <Link className="aw-row__link" to={here('/messages/agents?manage=1')}>
              Add another agent
            </Link>
          </Next>
        ) : null}
        {manages ? (
          <Next icon="layers" says="Turn on code, whiteboards and the rest when you need them.">
            <Link className="aw-row__link" to={workspaceSettingsHref('modules')}>
              Choose what this workspace has
            </Link>
          </Next>
        ) : null}
      </RowList>
    </section>
  )
}

function Next({ children, icon, says }: { children: ReactNode; icon: IconName; says: string }) {
  return <Row className="aw-row--link" leading={<Icon name={icon} size={18} />} meta={says} title={children} />
}
