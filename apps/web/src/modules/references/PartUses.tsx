import { Link } from 'react-router-dom'

import { Button } from '../../ui'
import type { Thing } from '../contract'
import { titlesOf } from './linkParts'
import './references.css'

/** "Shown in Review and What if", each a link; nothing when nothing uses it. */
export function PartUseNote({ uses }: { uses: readonly Thing[] }) {
  if (uses.length === 0) return null
  const shown = uses.slice(0, 2)
  const more = uses.length - shown.length
  return (
    <span className="aw-partuses">
      Shown in{' '}
      {shown.map((use, index) => (
        <span key={use.id}>
          {index > 0 ? (more > 0 ? ', ' : ' and ') : ''}
          <Link to={use.href}>{use.title}</Link>
        </span>
      ))}
      {more > 0 ? ` and ${more} more` : ''}
    </span>
  )
}

/**
 * Asked before a part that is shown elsewhere is removed: what shows it,
 * and that those places will show nothing there.
 */
export function PartRemovalWarning({ busy, name, onKeep, onRemove, uses }: { busy: boolean; name: string; onKeep: () => void; onRemove: () => void; uses: readonly Thing[] }) {
  return (
    <div className="aw-partuses__warning" role="alert">
      <p>
        {name} is shown in {titlesOf(uses)}. {uses.length === 1 ? 'It' : 'They'} will show nothing there once it’s removed.
      </p>
      <span className="aw-partuses__actions">
        <Button busy={busy} onClick={onRemove} size="sm" variant="danger">
          Remove anyway
        </Button>
        <Button data-autofocus disabled={busy} onClick={onKeep} size="sm" variant="ghost">
          Keep it
        </Button>
      </span>
    </div>
  )
}
