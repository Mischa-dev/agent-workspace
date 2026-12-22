import { useEffect } from 'react'

import { Icon } from '../ui'
import { pausedUntilLabel, useNotificationPause } from './notificationPause'
import { publishPausedUntil } from './pauseStatus'
import './pausedMark.css'

/** A moon on your avatar while notifications are paused. */
export default function PausedMark() {
  const { until } = useNotificationPause()
  useEffect(() => publishPausedUntil(until), [until])
  if (!until) return null
  return (
    <span className="aw-sidebar__paused" title={`Notifications paused until ${pausedUntilLabel(until, new Date())}`}>
      <Icon name="moon" size={10} />
      <span className="visually-hidden">Notifications paused</span>
    </span>
  )
}
