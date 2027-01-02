// The panels connected modules draw in one slot (M1.14), for the shell to
// place: a space's tabs, the home page, settings. Tabs and Home cards are one
// layout part, `workspace.app_panels`, off until someone turns it on, so those
// callers pass `experience` and nothing is asked for while it's off.

import { useQuery } from '@tanstack/react-query'

import { opQuery, type OpOutput } from '../../api/ops'
import type { Experience } from '../../experience/layout'

export type PanelEntry = OpOutput<'module_panel_list'>['panels'][number]

export function useModulePanels(
  slot: string,
  options: { spaceId?: string; workspaceId?: string; experience?: Pick<Experience, 'modules' | 'shows'>; enabled?: boolean } = {},
) {
  const { spaceId, workspaceId, experience } = options
  // A layout that hasn't loaded, or couldn't, shows every part. This one is
  // off by default, so it waits for the layout's own answer.
  const on = !experience || (experience.modules === 'known' && experience.shows('workspace.app_panels'))
  const enabled = (options.enabled ?? true) && on
  const listed = useQuery({ ...opQuery('module_panel_list', { slot, spaceId }, { workspaceId }), enabled })
  return {
    panels: (enabled && listed.data?.panels) || [],
    isPending: (enabled && listed.isPending) || experience?.modules === 'loading',
    error: enabled ? listed.error : null,
    refetch: listed.refetch,
  }
}
