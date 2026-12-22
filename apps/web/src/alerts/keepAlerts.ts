import { currentEndpointHash, enablePushHere, pushSupport } from '../settings/account/pushDevice'
import { readAlerts, rememberAlertsOn } from './whenToOffer'

/**
 * Browsers drop or replace a push address without telling the app (an
 * update, cleared site data on some phones, a long time unopened), and the
 * alerts just stop. So when someone who turned them on here opens the app,
 * check, and register the address again if it changed. Never asks for
 * permission: with it taken back, alerts are off here until they choose.
 */
export async function keepAlerts(actorId: string) {
  const { on } = readAlerts(actorId)
  if (!on || pushSupport() !== 'supported') return
  if (Notification.permission !== 'granted') {
    rememberAlertsOn(actorId, null)
    return
  }
  if ((await currentEndpointHash()) === on) return
  const device = await enablePushHere()
  rememberAlertsOn(actorId, device.endpointHash)
}
