import { useEffect, type RefObject } from 'react'
import { matchPath } from 'react-router-dom'

import { useDirectOverview } from '../direct/api'
import { actorKind, faceColor } from '../ui'
import '../styles/bubbles.css'
import '../styles/lively.css'

/** The agent a page is about: the other side of a DM, or an agent's own page. */
function useAgentHere(path: string) {
  const direct = useDirectOverview().data
  const page = matchPath('/messages/agents/:agentId', path)?.params.agentId
  if (page) return page
  const conversation = matchPath('/messages/:conversationId', path)?.params.conversationId
  const members = direct?.conversations.find((one) => one.id === conversation && one.kind === 'dm')?.members
  return members?.find((member) => actorKind(member.kind) === 'agent')?.id
}

/**
 * What a look adds beyond colours, loaded only once one asks for it: chat
 * bubbles, livelier motion, and the frame taking the colour of the agent
 * you're with.
 */
export default function LookExtras({ path, shell, vivid }: { path: string; shell: RefObject<HTMLElement | null>; vivid: boolean }) {
  const agent = useAgentHere(path)
  useEffect(() => {
    const frame = shell.current
    if (!vivid || !agent || !frame) return undefined
    frame.style.setProperty('--frame-who', faceColor(agent))
    return () => {
      frame.style.removeProperty('--frame-who')
    }
  }, [agent, shell, vivid])
  return null
}
