import { useEffect } from 'react'

import { keepAlerts } from '../alerts/keepAlerts'
import { useAuthenticatedSession } from '../auth/session'
import { Icon } from '../ui'
import { pausedUntilLabel, useNotificationPause } from './notificationPause'
import { publishPausedUntil } from './pauseStatus'
import './pausedMark.css'

/**
 * A moon on your avatar while notifications are paused. It is on every page
 * and loads after it, so it also keeps this device's alerts registered.
 */
export default function PausedMark() {
  const { actorId } = useAuthenticatedSession().user
  const { until } = useNotificationPause()
  useEffect(() => void keepAlerts(actorId).catch(() => undefined), [actorId])
  useEffect(() => publishPausedUntil(until), [until])
  if (!until) return null
  return (
    <span className="aw-sidebar__paused" title={`Notifications paused until ${pausedUntilLabel(until, new Date())}`}>
      <Icon name="moon" size={10} />
      <span className="visually-hidden">Notifications paused</span>
    </span>
  )
}
