import { useMutation, useQuery, useQueryClient, type QueryKey } from '@tanstack/react-query'

import { callOp } from '../../api/ops'
import { useWorkspaceId } from '../../app/workspace'
import type { Controls } from './model'

// An agent's settings on the computer it runs on (AWD-351). They live
// there, not here: each question goes to the computer as a host action and
// the answer comes back in a second or two. Nothing is stored on the way.

const SETTLED = new Set(['acked', 'refused', 'expired', 'superseded', 'failed'])
/** How long a computer may take: asking its program can start it first. */
const PATIENCE_MS = 45_000

/** What a computer said no to, or that it didn't answer, in words. */
export class ComputerRefused extends Error {}

const pause = (ms: number, signal?: AbortSignal) =>
  new Promise<void>((resolve, reject) => {
    const timer = window.setTimeout(resolve, ms)
    signal?.addEventListener('abort', () => {
      window.clearTimeout(timer)
      reject(signal.reason instanceof Error ? signal.reason : new DOMException('Stopped', 'AbortError'))
    })
  })

/** Ask the agent's computer, and wait for its answer. */
export async function askComputer<T>(
  account: string,
  actionId: 'controls_get' | 'controls_set',
  input: Record<string, unknown>,
  { signal, workspaceId }: { signal?: AbortSignal; workspaceId?: string } = {},
): Promise<T> {
  const { commandId } = await callOp('agent_action_run', { account, actionId, input }, { workspaceId, signal })
  const until = Date.now() + PATIENCE_MS
  for (let wait = 250; Date.now() < until; wait = Math.min(wait * 1.5, 1500)) {
    await pause(wait, signal)
    const { reply, state } = await callOp('agent_action_get', { commandId }, { workspaceId, signal })
    if (!SETTLED.has(state)) continue
    const answer = (reply ?? {}) as { message?: unknown; result?: unknown }
    if (state === 'acked') return (answer.result ?? {}) as T
    throw new ComputerRefused(typeof answer.message === 'string' && answer.message ? answer.message : 'The computer didn’t do it.')
  }
  throw new ComputerRefused('The computer didn’t answer. Check that it’s on and online, then try again.')
}

export const controlKey = (workspaceId: string | undefined, account: string, part: string): QueryKey => ['agent-controls', workspaceId ?? null, account, part]

/** One part of an agent's settings, read from its computer. */
export function useControl<P extends keyof Controls>(account: string, part: P, enabled = true) {
  const workspaceId = useWorkspaceId() ?? undefined
  return useQuery({
    queryKey: controlKey(workspaceId, account, part),
    queryFn: ({ signal }) => askComputer<Controls[P]>(account, 'controls_get', { part }, { signal, workspaceId }),
    enabled,
    // Asked again when the page is opened again, not on every focus: each question starts a program there.
    staleTime: 60_000,
    refetchOnWindowFocus: false,
    retry: false,
  })
}

/** Change one part (or, from the overview, the part `input` names). `fold` puts the answer into what is on screen; without it the part is asked again. */
export function useChangeControl<P extends keyof Controls>(account: string, part: P, fold?: (now: Controls[P] | undefined, answer: unknown) => Controls[P] | undefined) {
  const workspaceId = useWorkspaceId() ?? undefined
  const queryClient = useQueryClient()
  return useMutation({
    mutationFn: (input: Record<string, unknown>) => askComputer<unknown>(account, 'controls_set', { part, ...input }, { workspaceId }),
    onSuccess: (answer) => {
      const key = controlKey(workspaceId, account, part)
      const next = fold?.(queryClient.getQueryData<Controls[P]>(key), answer)
      if (next) queryClient.setQueryData(key, next)
      else void queryClient.invalidateQueries({ queryKey: key })
      if (part !== 'overview') void queryClient.invalidateQueries({ queryKey: controlKey(workspaceId, account, 'overview') })
    },
  })
}

/** The words a failure gets: the computer's own, or what went wrong on the way. */
export function saidBy(error: unknown, describe: (error: unknown) => { message: string }): string {
  return error instanceof ComputerRefused ? error.message : describe(error).message
}
