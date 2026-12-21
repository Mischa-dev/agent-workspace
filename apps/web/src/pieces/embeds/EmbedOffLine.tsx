import type { ReactNode } from 'react'

import { moduleName } from '../../modules/names'
import { Icon, type IconName } from '../../ui'
import { switchedOff } from './embedParts'

// Loaded when a line is shown: the words name the module, and a view many
// pages load shouldn't wait for the names of them all.

/** The words of `EmbedOff` (in `parts.tsx`). */
export default function EmbedOffLine({ icon = 'link', label, module }: { icon?: IconName; label: string; module: string }) {
  const name = moduleName(module)
  return (
    <p className="aw-membed__off">
      <Icon name={icon} size={16} />
      <span>
        {label || 'This'} isn’t shown while {name} is switched off here. It comes back when {name} is switched on.
      </span>
    </p>
  )
}

/**
 * For a view that draws its own problem line: the line above when the read
 * was refused because the thing's module is switched off, and otherwise what
 * the view would have said.
 */
export function OffOr({ children, error, icon, label }: { children: ReactNode; error: unknown; icon?: IconName; label: string }) {
  const module = switchedOff(error)
  return module ? <EmbedOffLine icon={icon} label={label} module={module} /> : <>{children}</>
}
