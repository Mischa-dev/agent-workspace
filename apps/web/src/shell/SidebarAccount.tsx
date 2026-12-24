import { Suspense, lazy, useState } from 'react'
import { useQueryClient } from '@tanstack/react-query'
import { useLocation, useNavigate } from 'react-router-dom'

import { isApiError } from '../api/errors'
import { started } from '../app/clientConfig'
import { spaceIdOf } from '../app/href'
import { useWorkspaceId } from '../app/workspace'
import { clearAuthenticatedQueryCache, logout, SIGNED_OUT, type SessionUser } from '../auth/session'
import { useOptionalRealtime } from '../realtime/realtimeContext'
import { shownStatus, useStatuses } from '../status/api'
import { statusLine } from '../status/statusWords'
import { Avatar, IconButton, Menu, showToast } from '../ui'
import { openCommandMenu } from './commandStore'
import { loadShellLazy } from './loadShellLazy'
import { usePausedUntil } from './pauseStatus'

// Loaded after the first paint: whether you've paused notifications.
const PausedMark = lazy(() => loadShellLazy().then((module) => ({ default: module.PausedMark })))
const StatusDialog = lazy(() => import('../status/StatusDialog').then((module) => ({ default: module.StatusDialog })))

/** You, at the foot of the sidebar: your status, notifications, settings and the way out. */
export function SidebarAccount({
  onNavigate,
  onToggleSlim,
  slim,
  user,
}: {
  onNavigate: () => void
  /** Left out where the sidebar has one width. */
  onToggleSlim?: () => void
  slim: boolean
  user: SessionUser
}) {
  const queryClient = useQueryClient()
  const navigate = useNavigate()
  const location = useLocation()
  const workspaceId = useWorkspaceId()
  // Your dot shows only when live updates have stopped reaching you: being
  // connected is the usual state and gets no mark.
  const connection = useOptionalRealtime()?.connection
  const presence = connection && connection !== 'live' ? 'away' : undefined
  const pausedUntil = usePausedUntil()
  const statuses = useStatuses(workspaceId, [user.actorId])
  const myStatus = shownStatus(statuses.data ?? [], user.actorId)
  const [statusOpen, setStatusOpen] = useState(false)
  // Settings open on the project you were in.
  const fromProjectId = spaceIdOf(location.pathname)
  const settingsState = fromProjectId ? { fromProjectId } : undefined
  const settings = (to = '/settings') => {
    onNavigate()
    navigate(to, { state: settingsState })
  }
  // The choices (an hour, until morning) and the resume live in the command menu.
  const notifications = pausedUntil ? 'Resume notifications' : 'Pause notifications'

  const signOut = async () => {
    try {
      await logout()
      clearAuthenticatedQueryCache(queryClient)
      onNavigate()
      navigate(SIGNED_OUT, { replace: true })
    } catch (reason) {
      showToast({ tone: 'danger', title: 'You’re still signed in', description: isApiError(reason) ? reason.message : 'Try again in a moment.' })
    }
  }

  return (
    <footer className="aw-sidebar__me">
      <Menu
        items={[
          {
            label: myStatus ? `Status: ${statusLine(myStatus)}` : 'Set a status',
            icon: 'smile-plus',
            disabled: !workspaceId,
            onSelect: () => setStatusOpen(true),
          },
          {
            label: notifications,
            icon: pausedUntil ? 'play' : 'moon',
            onSelect: () => {
              onNavigate()
              openCommandMenu(notifications)
            },
          },
          { label: 'Appearance', icon: 'palette', onSelect: () => settings('/settings/account/appearance') },
          { label: 'Settings', icon: 'settings', onSelect: () => settings() },
          // Offered to everyone using the app, where the operator says where it is.
          ...(started.sourceUrl
            ? [{ label: 'Source code', icon: 'external' as const, onSelect: () => void window.open(started.sourceUrl ?? '', '_blank', 'noopener,noreferrer') }]
            : []),
          { separator: true },
          { label: 'Sign out', icon: 'log-out', onSelect: () => void signOut() },
        ]}
        label="Account"
        placement={onToggleSlim ? 'top-start' : 'bottom-end'}
        trigger={
          <button aria-label={`Account: ${user.displayName}`} className="aw-sidebar__account" type="button">
            <span className="aw-sidebar__face">
              <Avatar name={user.displayName} presence={presence} seed={user.actorId} size={24} />
              <Suspense fallback={null}>
                <PausedMark />
              </Suspense>
            </span>
            <span className="aw-sidebar__name">{user.displayName}</span>
            {myStatus ? <span className="aw-sidebar__status">{statusLine(myStatus)}</span> : null}
          </button>
        }
      />
      {onToggleSlim ? <IconButton
        className="aw-sidebar__slim"
        icon="panel-left"
        label={slim ? 'Widen the sidebar' : 'Narrow the sidebar'}
        onClick={onToggleSlim}
        side={slim ? 'right' : 'top'}
      /> : null}
      {statusOpen && workspaceId ? (
        <Suspense fallback={null}>
          <StatusDialog current={myStatus} onClose={() => setStatusOpen(false)} open workspaceId={workspaceId} />
        </Suspense>
      ) : null}
    </footer>
  )
}
