import { useRef } from 'react'

import { ProjectInitials, type ProjectMark } from '../projects/ProjectInitials'
import { Icon } from '../ui'
import { useShellHeader } from './mobileNavigation'

/**
 * The phone menu button: opens the sidebar as a drawer. `label` names the current space beside the icon. Hidden on
 * wide screens, where the sidebar is always showing.
 */
export function MenuButton({ label, project }: { label?: string; project?: ProjectMark | null }) {
  const shell = useShellHeader()
  const ref = useRef<HTMLButtonElement>(null)
  if (!shell) return null
  return (
    <button
      aria-controls="project-sidebar"
      aria-expanded={shell.navigationOpen}
      aria-label={label ? `${label}: open navigation` : 'Open navigation'}
      className="aw-menubutton"
      onClick={() => shell.openNavigation(ref.current)}
      ref={ref}
      type="button"
    >
      <Icon name="menu" size={20} />
      {project ? <ProjectInitials project={project} size={24} /> : null}
      {label ? (
        <span aria-hidden="true" className="aw-menubutton__space">
          {label}
        </span>
      ) : null}
    </button>
  )
}
