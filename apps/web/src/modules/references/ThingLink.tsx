import { lazy, Suspense, type ReactNode } from 'react'
import { Link } from 'react-router-dom'

import type { ThingAddress } from './thingLinks'

// The chip loads on its own, so a page with no link to a thing never
// downloads it; until it does, the link is the one that was written.
const ThingChip = lazy(() => import('./ThingChip'))

export type ThingLinkProps = { address: ThingAddress; bare: boolean; children: ReactNode; previewed?: boolean }

export function ThingLink({ address, bare, children, previewed }: ThingLinkProps) {
  // Keep the author's sentence intact. The live preview below it owns the
  // title, current status and assignee. Bare addresses still need a name.
  if (previewed && !bare) return <Link to={address.path}>{children}</Link>
  return (
    <Suspense fallback={<Link to={address.path}>{children}</Link>}>
      <ThingChip address={address} bare={bare} previewed={previewed}>
        {children}
      </ThingChip>
    </Suspense>
  )
}
