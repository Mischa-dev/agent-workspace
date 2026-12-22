import { useQuery, useQueryClient } from '@tanstack/react-query'
import { Bell } from 'lucide-react'
import { useState } from 'react'

import { Banner, Button, ButtonLink, describeError, showToast } from '../ui'
import { accountSettingsHref } from '../settings/paths'
import { PushPermissionDenied, enablePushHere } from '../settings/account/pushDevice'
import { listDevices, notificationKeys } from '../settings/account/usageApi'
import { type AlertsOffer, declineAlerts, deviceWord, isAppleTouch, rememberAlertsOn } from './whenToOffer'
import './alerts.css'

/** The offer itself. A computer isn't offered alerts by someone who already gets them on another device. */
export default function AlertsOfferCard({
  actorId,
  offer,
  onDone,
  waitingFor,
}: {
  actorId: string
  offer: AlertsOffer
  onDone: () => void
  /** Who they're waiting on; null when it's an approval in front of them. */
  waitingFor: string | null
}) {
  const queryClient = useQueryClient()
  const device = deviceWord()
  const elsewhere = useQuery({ queryKey: notificationKeys.devices, queryFn: listDevices, enabled: device === 'computer', staleTime: 60_000 })
  const [busy, setBusy] = useState(false)
  const [failure, setFailure] = useState<{ blocked: boolean; message: string } | null>(null)
  if (device === 'computer' && (elsewhere.isPending || (elsewhere.data?.devices.length ?? 0) > 0)) return null

  const later = () => {
    declineAlerts(actorId)
    onDone()
  }
  const turnOn = () => {
    setBusy(true)
    setFailure(null)
    enablePushHere()
      .then((added) => {
        rememberAlertsOn(actorId, added.endpointHash)
        void queryClient.invalidateQueries({ queryKey: notificationKeys.devices })
        showToast({ tone: 'success', title: `Alerts are on for this ${device}`, description: 'Choose what you hear about in notification settings.' })
        onDone()
      })
      .catch((reason: unknown) => {
        const blocked = reason instanceof PushPermissionDenied
        // The browser won't ask again, so neither does the app.
        if (blocked) declineAlerts(actorId)
        setFailure({ blocked, message: blocked ? `Alerts are blocked for this site. You can allow them in your browser’s settings.` : `Alerts weren’t turned on. ${describeError(reason).message}` })
      })
      .finally(() => setBusy(false))
  }

  if (failure?.blocked) {
    return (
      <Banner
        action={
          <Button onClick={onDone} size="sm" variant="ghost">
            Close
          </Button>
        }
        className="aw-alerts-offer"
        tone="warning"
      >
        {failure.message}
      </Banner>
    )
  }
  const title = waitingFor
    ? waitingFor === 'someone'
      ? 'Get an alert when they answer?'
      : `Get an alert when ${waitingFor} answers?`
    : 'Get an alert the next time you’re needed?'
  if (offer === 'install') {
    return (
      <Banner
        action={
          <span className="aw-alerts-offer__actions">
            <ButtonLink size="sm" to={`${accountSettingsHref('notifications')}#devices-heading`}>
              Show me how
            </ButtonLink>
            <Button onClick={later} size="sm" variant="ghost">
              Not now
            </Button>
          </span>
        }
        className="aw-alerts-offer"
        icon={Bell}
        title={title}
      >
        Add this app to your Home Screen first, then open it from there.
      </Banner>
    )
  }
  return (
    <Banner
      action={
        <span className="aw-alerts-offer__actions">
          <Button busy={busy} onClick={turnOn} size="sm">
            Turn on alerts
          </Button>
          <Button disabled={busy} onClick={later} size="sm" variant="ghost">
            Not now
          </Button>
        </span>
      }
      className="aw-alerts-offer"
      icon={Bell}
      title={title}
    >
      {failure
        ? failure.message
        : // iPhones and iPads show no buttons on a web app's alerts.
          !isAppleTouch()
          ? waitingFor
            ? `It reaches this ${device} with the app closed, and you can reply from it.`
            : `It reaches this ${device} with the app closed, and you can approve from it.`
          : `It reaches this ${device} with the app closed.`}
    </Banner>
  )
}
