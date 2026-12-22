import { Suspense, lazy, useEffect, useState } from 'react'

import { useAuthenticatedSession } from '../auth/session'
import { useHomeExperience } from '../experience/layout'
import { alertsOffer } from './whenToOffer'

const AlertsOfferCard = lazy(() => import('./AlertsOfferCard'))

/** How long someone waits on an agent before the offer: an answer in the next breath needs no alert. */
const WAIT_MS = 4000

/**
 * Offers alerts on this device at a moment one would help (AWD-292): while
 * the reader waits on an agent (`waitingFor`), or has an approval in front
 * of them (`approving`). Once shown it stays until they choose, so nothing
 * jumps when the answer arrives. Place it above the message box, or above
 * what is being approved.
 */
export function AlertsOffer({ approving = false, waitingFor = null }: { approving?: boolean; waitingFor?: string | null }) {
  const { actorId } = useAuthenticatedSession().user
  const shown = useHomeExperience().shows('talk.alerts_offer')
  const [offer] = useState(() => alertsOffer(actorId))
  // Who they were waiting on when it appeared.
  const [moment, setMoment] = useState<string | null>(null)
  const [done, setDone] = useState(false)
  useEffect(() => {
    if (!offer || !shown || !waitingFor || moment) return
    const timer = window.setTimeout(() => setMoment(waitingFor), WAIT_MS)
    return () => window.clearTimeout(timer)
  }, [moment, offer, shown, waitingFor])
  if (!offer || !shown || done || !(approving || moment)) return null
  return (
    <Suspense fallback={null}>
      <AlertsOfferCard actorId={actorId} offer={offer} onDone={() => setDone(true)} waitingFor={approving ? null : moment} />
    </Suspense>
  )
}
