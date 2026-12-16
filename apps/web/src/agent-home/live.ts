import type { LiveHandler } from '../modules/define'
import { agentHomeKeys } from './keys'

/** Pins changed in another tab, or an agent changed its views: refresh exactly those reads. */
const handle: LiveHandler = (queryClient, event) => {
  if (event.type === 'agent_home.pins_changed') {
    void queryClient.invalidateQueries({ queryKey: agentHomeKeys.pinsAll() })
    void queryClient.invalidateQueries({ queryKey: agentHomeKeys.homesAll() })
  } else if (event.type === 'agent_home.views_changed') {
    void queryClient.invalidateQueries({ queryKey: agentHomeKeys.homesAll() })
  }
}

export default handle
