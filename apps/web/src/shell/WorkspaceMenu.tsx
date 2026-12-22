import type { CSSProperties } from 'react'
import { useNavigate } from 'react-router-dom'

import { here, workspaceHref } from '../app/href'
import { useAuthenticatedSession, type OrganizationSummary } from '../auth/session'
import { useHomeExperience } from '../experience/layout'
import type { Project } from '../projects/types'
import { workspaceSettingsHref } from '../settings/paths'
import { Badge, Icon, Menu, initials, swatchFor } from '../ui'

/**
 * The workspace's name, and behind it the others the account is in (each
 * with what needs the person there), its people and its settings.
 */
export function WorkspaceMenu({
  onNavigate,
  projects,
  workspace,
}: {
  onNavigate: () => void
  projects: readonly Project[]
  workspace: OrganizationSummary | null
}) {
  const session = useAuthenticatedSession()
  const experience = useHomeExperience()
  const navigate = useNavigate()
  const go = (to: string) => () => {
    onNavigate()
    navigate(to)
  }
  const needsYouIn = (id: string) => projects.reduce((sum, project) => sum + (project.organizationId === id && !project.archivedAt ? project.attentionCount : 0), 0)
  const others = session.organizations.filter((candidate) => candidate.id !== workspace?.id)
  const elsewhere = others.reduce((sum, candidate) => sum + needsYouIn(candidate.id), 0)
  const name = workspace?.name ?? 'Agent Workspace'
  return (
    <Menu
      items={[
        // The switcher belongs to the account, not to a workspace's layout: a
        // layout can't hide the way out of its own workspace.
        ...(others.length && workspace
          ? [
              { heading: 'Workspaces' },
              ...session.organizations.map((candidate) => ({
                label: candidate.name,
                checked: candidate.id === workspace.id,
                badge: candidate.id === workspace.id ? undefined : needsYouIn(candidate.id) || undefined,
                onSelect: go(workspaceHref(candidate.slug)),
              })),
              { separator: true as const },
            ]
          : []),
        ...(experience.shows('workspace.my_space') ? [{ label: 'My space', icon: 'user' as const, onSelect: go(here('/my-space')) }] : []),
        ...(workspace
          ? [
              { label: 'People', icon: 'users' as const, onSelect: go(workspaceSettingsHref('members', workspace.slug)) },
              { label: 'Workspace settings', icon: 'settings' as const, onSelect: go(workspaceSettingsHref('general', workspace.slug)) },
            ]
          : []),
      ]}
      label="Workspace menu"
      trigger={
        <button
          aria-label={`Workspace: ${name}${elsewhere ? `, ${elsewhere} need you in others` : ''}`}
          className="aw-sidebar__title"
          data-region="workspace-switcher"
          type="button"
        >
          <span
            aria-hidden="true"
            className="aw-space-mark"
            style={{ '--tile-bg': `var(--swatch-${swatchFor(workspace?.id ?? name)})`, '--mark-size': '24px' } as CSSProperties}
          >
            {initials(name)}
          </span>
          <span className="aw-sidebar__name">{name}</span>
          <Icon name="chevron-down" size={14} />
          {elsewhere ? <Badge count={elsewhere} max={9} /> : null}
        </button>
      }
    />
  )
}
