import type { LiveHandler } from '../modules/define'
import { agentHomeKeys } from './keys'

/**
 * Pins changed in another tab, or an agent changed its views: refresh the
 * pin list and the home of the agent the event names, nothing else.
 */
const handle: LiveHandler = (queryClient, event) => {
  const agentId = typeof event.payload.agentId === 'string' ? event.payload.agentId : null
  if (event.type === 'agent_home.pins_changed') {
    void queryClient.invalidateQueries({ queryKey: agentHomeKeys.pinsAll() })
  } else if (event.type !== 'agent_home.views_changed') {
    return
  }
  if (agentId) void queryClient.invalidateQueries({ predicate: agentHomeKeys.isHomeOf(agentId) })
}

export default handle
