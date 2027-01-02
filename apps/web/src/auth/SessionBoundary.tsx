import { lazy, Suspense, useEffect, useRef } from 'react'
import { useQueryClient } from '@tanstack/react-query'
import { Navigate, Outlet, useLocation } from 'react-router-dom'

import { setLocalDraftOwner } from '../app/localDrafts'
import { BrandMark } from './AuthLayout'

import {
  AuthenticatedSessionProvider,
  clearAuthenticatedQueryCache,
  isAuthenticatedSession,
  useSession,
} from './session'
import { RealtimeProvider } from '../realtime/RealtimeProvider'
import { Button } from '../ui'

// Loads after the page: it only keeps the account's saved theme in step.
const AppearanceSync = lazy(() => import('../theme/AppearanceSync'))
const CustomThemeSync = lazy(() => import('../theme/CustomThemeSync'))
// Loads after the page too: it sends what was written offline once the connection is back.
const Outbox = lazy(() => import('../app/Outbox'))
// A run you asked for that finishes elsewhere says so.
// The tab's title follows the page from just after the first paint.
const DocumentTitle = lazy(() => import('../shell/DocumentTitle').then((module) => ({ default: module.DocumentTitle })))
const RunFinishedToasts = lazy(() => import('../runs/RunFinishedToasts'))

/** Matches the first paint in index.html, through offline restore and session verification. */
export function OpeningWorkspace() {
  return (
    <main className="aw-boot" aria-busy="true">
      <BrandMark />
      <p>Opening your workspace…</p>
    </main>
  )
}

export function SessionBoundary() {
  const session = useSession()
  const queryClient = useQueryClient()
  const location = useLocation()
  const signedOutCacheCleared = useRef(false)

  useEffect(() => {
    const requireAuthentication = () => {
      signedOutCacheCleared.current = true
      clearAuthenticatedQueryCache(queryClient)
    }
    window.addEventListener(
      'agent-workspace:authentication-required',
      requireAuthentication,
    )
    return () =>
      window.removeEventListener(
        'agent-workspace:authentication-required',
        requireAuthentication,
      )
  }, [queryClient])

  useEffect(() => {
    if (!session.isSuccess) return
    if (isAuthenticatedSession(session.data)) {
      signedOutCacheCleared.current = false
      return
    }
    if (signedOutCacheCleared.current) return
    signedOutCacheCleared.current = true
    clearAuthenticatedQueryCache(queryClient)
  }, [queryClient, session.data, session.isSuccess])

  if (session.isPending) return <OpeningWorkspace />

  // A session kept for reading offline (W1.31) still opens the app when the check can't reach the server.
  if (session.isError && !session.data) {
    return (
      <main className="aw-boot">
        <BrandMark />
        <h1>Workspace unavailable</h1>
        <p>We couldn’t confirm your session. Check your connection and try again.</p>
        <Button onClick={() => void session.refetch()} variant="primary">
          Try again
        </Button>
      </main>
    )
  }

  if (!isAuthenticatedSession(session.data)) {
    const returnTo = `${location.pathname}${location.search}${location.hash}`
    return (
      <Navigate
        replace
        to={`/sign-in?returnTo=${encodeURIComponent(returnTo)}`}
      />
    )
  }

  // A session kept for reading offline (W1.31) shows before the server is
  // asked, so its person's drafts and waiting writes are read from here too,
  // never left with no owner (which would drop them as someone else's).
  setLocalDraftOwner(session.data.user.actorId)

  return (
    <AuthenticatedSessionProvider session={session.data}>
      <RealtimeProvider>
        <Outlet />
        <Suspense fallback={null}>
          <DocumentTitle />
          <AppearanceSync />
          <CustomThemeSync />
          <Outbox />
          <RunFinishedToasts />
        </Suspense>
      </RealtimeProvider>
    </AuthenticatedSessionProvider>
  )
}
