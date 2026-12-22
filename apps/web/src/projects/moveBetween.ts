// Moving something between spaces (AWD-340): where it can go, with the
// person's own space first, and who can open it before and after. Docs and
// artifacts share these, so a move reads the same whatever is moved.
import { useQuery } from '@tanstack/react-query'

import type { SpaceAudience } from '../api/generated/operations'
import { opQuery } from '../api/ops'
import { countLabel } from '../ui'

/** What the person's own space is called wherever a space is picked. */
export const MY_SPACE_CHOICE = 'My space (only you)'

/** Who can open what is in a space, as one plain sentence. */
export function audienceLine(audience: SpaceAudience): string {
  if (audience.private) return 'Only you can open it'
  const members = countLabel(audience.members, 'member')
  return audience.openToWorkspace
    ? `Anyone in the workspace can open it (${audience.spaceName} is open)`
    : `The ${members} of ${audience.spaceName} can open it`
}

export type MoveDestination = { id: string; name: string; mine: boolean }

/** The spaces something in `from` can move to: the person's own first, then the others they are in. */
export function useMoveDestinations(from: string): { destinations: MoveDestination[]; pending: boolean; error: unknown } {
  const spaces = useQuery(opQuery('space_list', {}))
  const mine = useQuery(opQuery('space_personal_get', {}))
  const destinations: MoveDestination[] = [
    ...(mine.data && mine.data.id !== from ? [{ id: mine.data.id, name: MY_SPACE_CHOICE, mine: true }] : []),
    ...(spaces.data?.spaces ?? [])
      .filter((space) => !space.archived && space.id !== from && space.id !== mine.data?.id && space.kind !== 'personal')
      .map((space) => ({ id: space.id, name: space.name, mine: false })),
  ]
  return { destinations, pending: spaces.isPending || mine.isPending, error: spaces.error ?? null }
}
