import { useOp } from '../../api/ops'
import { useWorkspaceId } from '../../app/workspace'
import { toastError } from '../../app/mutations'
import { Button } from '../../ui'
import { circling, namesOf, type ChainSummary } from './words'

/**
 * Stop agents that keep waking each other, or let stopped ones go on. What
 * it sits beside says how things stand, so it says nothing when it works.
 * Nothing for who may do neither.
 */
export function SteerChain({ chain, size }: { chain: ChainSummary; size?: 'sm' }) {
  const workspaceId = useWorkspaceId() ?? undefined
  const stop = useOp('wake_chain_stop', { workspaceId, invalidates: ['wake_chain_list', 'wake_chain_get', 'wake_list'] })
  const resume = useOp('wake_chain_resume', { workspaceId, invalidates: ['wake_chain_list', 'wake_chain_get', 'wake_list'] })
  if (!chain.steerIn) return null
  const input = { chainId: chain.chainId, ...chain.steerIn }
  const who = namesOf(circling(chain)) || 'They'
  if (chain.stopped) {
    return (
      <Button busy={resume.isPending} onClick={() => resume.mutate(input, { onError: (reason) => toastError(`${who} weren’t let go on`, reason) })} size={size}>
        Let them go on
      </Button>
    )
  }
  return (
    <Button busy={stop.isPending} icon="stop" onClick={() => stop.mutate(input, { onError: (reason) => toastError(`${who} weren’t stopped`, reason) })} size={size}>
      Stop them
    </Button>
  )
}
