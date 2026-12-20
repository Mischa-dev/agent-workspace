import type { ReactNode } from 'react'

import './moveBetween.css'

/** Who can open it now and who will after the move, read out as it changes. */
export function AudienceChange({ after, children, now }: { after?: ReactNode; children?: ReactNode; now: ReactNode }) {
  return (
    <div aria-live="polite" className="aw-audience-change">
      <p>
        <strong>Now:</strong> {now}
      </p>
      {after ? (
        <p>
          <strong>After the move:</strong> {after}
        </p>
      ) : null}
      {children}
    </div>
  )
}
