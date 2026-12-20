import type { ReactNode } from 'react'

import './moveBetween.css'

/**
 * Who can open it now and who will after the move, read out as it changes.
 * A copy has one line, under its own `label`: who can open the copy.
 */
export function AudienceChange({ after, children, label = 'Now:', now }: { after?: ReactNode; children?: ReactNode; label?: string; now: ReactNode }) {
  return (
    <div aria-live="polite" className="aw-audience-change">
      <p>
        <strong>{label}</strong> {now}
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
