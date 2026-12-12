// How a group's agents join in (AWD-269). With it off, every agent is asked
// to reply to every message. With it on, a few get a look after someone
// writes, one at a time, and each answers, reacts or stays quiet.
// `conversation_room_get` reads the setting and how the last round ended;
// `conversation_room_set` changes it, for anyone who can post in the group.
import { useQuery, useQueryClient } from '@tanstack/react-query'

import { callOp, opKey, opQuery, type OpInput, type OpOutput } from '../api/ops'
import { useWorkspaceId } from '../app/workspace'
import type { ReplyRequest } from '../conversations/types'

export type Room = OpOutput<'conversation_room_get'>
export type RoomMood = Room['mood']
type RoomChange = Omit<OpInput<'conversation_room_set'>, 'conversation'>

export function useRoom(conversationId: string, enabled = true) {
  const workspaceId = useWorkspaceId() ?? undefined
  return useQuery({
    ...opQuery('conversation_room_get', { conversation: conversationId }, { workspaceId }),
    enabled: enabled && Boolean(workspaceId) && Boolean(conversationId),
    staleTime: 30_000,
  })
}

/** Changes the setting; the answer replaces what was read. */
export function useSetRoom(conversationId: string) {
  const workspaceId = useWorkspaceId() ?? undefined
  const queryClient = useQueryClient()
  return (change: RoomChange) =>
    callOp('conversation_room_set', { conversation: conversationId, ...change }, { workspaceId }).then((room) => {
      queryClient.setQueryData(opKey('conversation_room_get', { conversation: conversationId }, workspaceId), room)
      return room
    })
}

export const MOODS: { value: RoomMood; label: string }[] = [
  { value: 'off', label: 'Every agent is asked' },
  { value: 'quiet', label: 'A couple join in' },
  { value: 'normal', label: 'A few join in' },
  { value: 'lively', label: 'Many join in' },
]

/** How readily an agent joins in, as the four choices offered. The server keeps 0 to 100. */
export const JOINS = [
  { value: 85, label: 'Often' },
  { value: 50, label: 'Sometimes' },
  { value: 20, label: 'Rarely' },
  { value: 0, label: 'Only when named' },
] as const

/** The offered choice nearest a stored value. Only 0 means "only when named". */
export function joinsChoice(chattiness: number): number {
  if (chattiness <= 0) return 0
  return JOINS.filter((choice) => choice.value > 0).reduce((best, choice) =>
    Math.abs(choice.value - chattiness) < Math.abs(best.value - chattiness) ? choice : best,
  ).value
}

/**
 * What a casual group shows under a message: only who is writing. Someone
 * who was told and hasn't looked, or looked and had nothing to say, is
 * quiet, as in any group chat.
 */
export function roomReplyLines(requests: ReplyRequest[]): ReplyRequest[] {
  return requests.filter((request) => request.status === 'claimed')
}
