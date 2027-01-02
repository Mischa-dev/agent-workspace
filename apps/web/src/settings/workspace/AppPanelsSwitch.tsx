import { useMutation, useQueryClient } from '@tanstack/react-query'

import { toastError } from '../../app/toastError'
import { readWorkspaceLayout, refreshLayouts, useWorkspaceLayout, writeWorkspaceLayout } from '../../experience/api'
import { layoutShape } from '../../experience/registry'
import { Switch } from '../../ui'
import { layoutWithPart } from './featureModel'

const PART = 'workspace.app_panels'

/**
 * Whether connected apps' tabs and Home cards show. It is the layout's
 * `workspace.app_panels` part, which is off by default, offered here too:
 * someone who just connected an app looks for it beside the app.
 */
export function AppPanelsSwitch({ workspaceId }: { workspaceId: string }) {
  const queryClient = useQueryClient()
  const layout = useWorkspaceLayout(workspaceId)
  const change = useMutation({
    // Worked out from the layout as it is now, not the one on screen.
    mutationFn: async (shown: boolean) => {
      const now = await readWorkspaceLayout(workspaceId)
      return writeWorkspaceLayout(workspaceId, layoutWithPart(now.layout, now.savedPresets, PART, shown), now.version)
    },
    onError: (error) => toastError('That didn’t change', error),
    onSettled: () => refreshLayouts(queryClient),
  })
  return (
    <Switch
      checked={layout.data ? layoutShape(layout.data.layout, layout.data.savedPresets).visible.has(PART) : false}
      description="Apps can add tabs to each project’s sidebar and cards to Home, for everyone here. Projects with their own layout keep it."
      disabled={!layout.data?.capabilities.manageWorkspace || change.isPending}
      label="Show tabs and cards from connected apps"
      onChange={(shown) => change.mutate(shown)}
    />
  )
}
