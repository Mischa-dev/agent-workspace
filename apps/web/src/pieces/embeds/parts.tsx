import { lazy, Suspense } from 'react'
import { Link } from 'react-router-dom'

import { isApiError } from '../../api/errors'
import { Button, Icon, type IconName } from '../../ui'
import { switchedOff } from './embedParts'
import './thingEmbed.css'

// The pieces embeds of things share: a link, and a problem line.

export function EmbedLink({ href, label }: { href: string; label: string }) {
  return (
    <Link className="aw-embed__link" to={href}>
      <Icon name="link" size={16} />
      <span>{label || href}</span>
    </Link>
  )
}

// The line names the module, and module names are their own chunk: loaded
// when a line is shown, so the embeds that never show one don't wait for it.
const OffLine = lazy(() => import('./EmbedOffLine'))

/**
 * What an embed says while its module is switched off where the thing is:
 * not a missing thing and not a refusal of this reader, and it comes back
 * with the module.
 */
export function EmbedOff(props: { icon?: IconName; label: string; module: string }) {
  return (
    <Suspense fallback={null}>
      <OffLine {...props} />
    </Suspense>
  )
}

export function EmbedProblem({ error, href, label, onRetry }: { error: unknown; href: string; label: string; onRetry: () => void }) {
  const off = switchedOff(error)
  if (off) return <EmbedOff label={label} module={off} />
  const hidden = isApiError(error) && (error.status === 404 || error.status === 403)
  return (
    <p className="aw-membed__problem">
      <Icon name="link" size={16} />
      <span>
        {hidden ? (
          <>
            <Link to={href}>{label || 'This'}</Link> isn’t here, or you can’t see it.
          </>
        ) : (
          `${label || 'This'} didn’t load.`
        )}
      </span>
      {hidden ? null : (
        <Button onClick={onRetry} size="sm">
          Try again
        </Button>
      )}
    </p>
  )
}
