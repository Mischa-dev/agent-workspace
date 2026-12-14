import type { CSSProperties } from 'react'

import { Icon, swatchFor } from '../ui'
import { projectSymbol, symbols } from './projectSymbols'

export type ProjectMark = { id: string; key: string; icon?: string | null }

/** Space tree rows, the rail, search results and the picker all use this mark. */
export function ProjectInitials({ project, size = 28 }: { project: ProjectMark; size?: number }) {
  const mark = projectSymbol(project.icon)
  const swatch = mark?.swatch ?? swatchFor(project.id)
  return (
    <span
      aria-hidden="true"
      className="aw-space-mark"
      data-symbol={mark?.symbol}
      style={{ '--tile-bg': `var(--swatch-${swatch})`, '--mark-size': `${size}px` } as CSSProperties}
    >
      {mark ? <Icon name={symbols[mark.symbol]} size={Math.round(size * 0.58)} /> :
        project.icon || (project.key ? project.key.slice(0, 2) : <Icon name="folder" size={20} />)}
    </span>
  )
}
