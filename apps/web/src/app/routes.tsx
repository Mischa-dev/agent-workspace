import type { ComponentType, ReactNode } from 'react'
import { matchRoutes, Navigate, type RouteObject } from 'react-router-dom'

import { SessionBoundary } from '../auth/SessionBoundary'
import {
  AuthenticatedRouteBoundary,
  AuthenticatedRouteFallback,
  PublicRouteBoundary,
  PublicRouteFallback,
  RootLayout,
  RouteErrorPage,
} from './boundaries'
import { isWorkspacePath, workspaceRoutePath } from './href'
import { lazyPart } from './lazyPart'
import type { ModuleRoute, WebModule } from '../modules/define'
import { WEB_MODULES } from '../modules/registry'
import { ShellLayout } from '../shell/ShellLayout'
import { WorkspaceBoundary, WorkspaceProvider, WorkspaceRedirect } from './WorkspaceBoundary'
import {
  DesignSystemPage,
  ThingRedirect,
  ForgotPasswordPage,
  AllDocsPage,
  DocsPage,
  HomePage,
  MySpacePage,
  JoinPage,
  NotFoundPage,
  OnboardingPage,
  PieceGallery,
  ResetPasswordPage,
  SearchPage,
  SettingsArea,
  SetupPage,
  SharedView,
  SignInPage,
  TemplatesPage,
  VerifyEmailPage,
} from './pages'


/**
 * What every route says about itself. `space` is the space its pages belong
 * to (what the rail highlights and the shell draws beside it); `layout` is
 * how it's framed: in the shell, on a full-screen canvas, as a public page
 * or as a redirect.
 */
export type RouteHandle = {
  space: 'home' | 'workspace' | 'project' | 'direct' | 'settings' | 'none'
  layout: 'shell' | 'canvas' | 'public' | 'redirect'
  /** Loads the page's code. */
  load?: () => Promise<unknown>
}

type AppRoute = RouteObject & { handle?: RouteHandle }

/** A page's component: `waiting` shows while its code loads. */
type Page = ComponentType<{ waiting?: ReactNode }> & { load?: RouteHandle['load'] }

function publicPage(path: string, Page: Page): AppRoute {
  return {
    path,
    element: (
      <PublicRouteBoundary>
        <Page waiting={<PublicRouteFallback />} />
      </PublicRouteBoundary>
    ),
    handle: { space: 'none', layout: 'public' },
  }
}

function page(
  path: string,
  Page: Page,
  space: RouteHandle['space'],
  layout: RouteHandle['layout'] = 'shell',
): AppRoute {
  return {
    path,
    element: (
      <AuthenticatedRouteBoundary>
        <Page waiting={<AuthenticatedRouteFallback />} />
      </AuthenticatedRouteBoundary>
    ),
    handle: { space, layout, load: Page.load },
  }
}

/** A module's page (M1.4), loaded when first shown. */
function modulePage(route: ModuleRoute): AppRoute {
  const Page = lazyPart(route.page)
  return route.layout === 'public' ? publicPage(route.path, Page) : page(route.path, Page, route.space, route.layout)
}

/** Every module's pages, from their registrations (`<folder>/module.ts`). */
export const moduleRoutes = (key: 'routes' | 'publicRoutes', modules: readonly WebModule[] = WEB_MODULES): AppRoute[] =>
  modules.flatMap((module) => (module[key] ?? []).map(modulePage))

/** Signed out: these pages need no session. */
const publicRoutes: AppRoute[] = [
  publicPage('/sign-in', SignInPage),
  publicPage('/setup', SetupPage),
  publicPage('/forgot-password', ForgotPasswordPage),
  publicPage('/reset-password', ResetPasswordPage),
  publicPage('/verify-email', VerifyEmailPage),
  publicPage('/join', JoinPage),
  // What a share link opens, whatever kind of thing it is.
  publicPage('/p/:token', SharedView),
  ...moduleRoutes('publicRoutes'),
]

/**
 * Signed in: every page needs the session. A workspace's own pages are listed
 * here by their old root paths and served under `/w/:ws` (W1.14a), a
 * space's under `/w/:ws/s/:projectId` (W1.14b, `/projects/:projectId/work-items`
 * becoming `/s/:projectId/tasks`; app/href.ts has the words), the old path
 * redirecting there; `public/sw.js` lists the first segments it serves
 * offline. The workspace's own pages are here; each module's come from its
 * registration. The router ranks routes by how specific they are, so their
 * order doesn't matter.
 */
const sessionRoutes: AppRoute[] = [
  // Account settings, and old workspace settings links (they redirect).
  page('/settings/*', SettingsArea, 'settings'),
  page('/home', HomePage, 'home'),
  page('/docs', AllDocsPage, 'home'),
  page('/my-space', MySpacePage, 'workspace'),
  page('/projects/:projectId/docs', DocsPage, 'project'),
  page('/projects/:projectId/templates', TemplatesPage, 'project'),
  page('/welcome', OnboardingPage, 'workspace'),
  page('/search', SearchPage, 'workspace'),
  page('/design-system', DesignSystemPage, 'workspace'),
  page('/design-system/pieces', PieceGallery, 'workspace'),
  ...moduleRoutes('routes'),
  page('*', NotFoundPage, 'workspace'),
]

const inWorkspace = (route: AppRoute) => Boolean(route.path && isWorkspacePath(route.path))
/** In the persistent shell: shell pages and canvases (a canvas draws the rail but no sidebar). */
const framed = (route: AppRoute) => route.handle?.layout === 'shell' || route.handle?.layout === 'canvas'

const redirect = (path: string, space: RouteHandle['space'] = 'workspace'): AppRoute => ({
  path,
  element: <WorkspaceRedirect />,
  handle: { space, layout: 'redirect' },
})

/**
 * Old root addresses that still open their page in the current workspace
 * (a space's in its own workspace). Since K4.19 the server writes every link
 * as a workspace address, so W1.14d kept only what can still arrive in the
 * old shape: `/`, any space address and the DM pages (hrefs stored in old
 * messages and quotes), and the share target the installed app posts to.
 */
const KEPT_OLD_ADDRESSES = ['/projects', '/messages', '/dm', '/share']
const keptOld = (path: string) => KEPT_OLD_ADDRESSES.some((kept) => path === kept || path.startsWith(`${kept}/`))

const workspaceRedirects: AppRoute[] = [
  redirect('/'),
  redirect('/projects/:projectId/*', 'project'),
  ...sessionRoutes.filter((route) => inWorkspace(route) && keptOld(route.path ?? '')).map((route) => ({
    path: route.path,
    element: <WorkspaceRedirect />,
    handle: { space: route.handle?.space ?? 'workspace', layout: 'redirect' as const },
  })),
]

/** `/w/:ws` and the workspace pages under it, in the shell or not (redirects). */
function workspaceRoutes(shell: boolean): AppRoute {
  const children: AppRoute[] = sessionRoutes
    .filter((route) => inWorkspace(route) && framed(route) === shell)
    .map((route) => ({ ...route, path: workspaceRoutePath(route.path ?? '').slice(1) }))
  if (shell) {
    children.unshift({ index: true, element: <Navigate replace to="home" />, handle: { space: 'home', layout: 'redirect' } })
    // The workspace's settings and its spaces' (`settings/spaces/:id/...`), and any thing by its permanent address.
    children.push(page('settings/*', SettingsArea, 'settings'), { ...page('t/:kind/:id', ThingRedirect, 'workspace') })
  }
  return { path: '/w/:ws', element: <WorkspaceBoundary />, children }
}

const atRoot = sessionRoutes.filter((route) => !inWorkspace(route))
/** Workspace pages outside the shell (redirects), if any. */
const offShell = workspaceRoutes(false)

/** The whole app's addresses, as data (W1.10). */
export const appRoutes: RouteObject[] = [
  {
    element: <RootLayout />,
    errorElement: <RouteErrorPage />,
    children: [
      ...publicRoutes,
      {
        element: <SessionBoundary />,
        children: [
          {
            element: <WorkspaceProvider />,
            children: [
              // W1.11: every shell page inside one persistent shell, so the rail
              // and sidebar stay mounted from page to page.
              { element: <ShellLayout />, children: [...atRoot.filter(framed), workspaceRoutes(true)] },
              ...atRoot.filter((route) => !framed(route)),
              ...(offShell.children?.length ? [offShell] : []),
              ...workspaceRedirects,
            ],
          },
        ],
      },
    ],
  },
]

const joined = (parent: string, path: string) => (path.startsWith('/') || !parent ? path : `${parent.replace(/\/$/, '')}/${path}`)

/** Every page's route, with its whole path, in table order: what the module guards read. Layout routes (no page of their own) are left out. */
export function routesWithHandles(routes: RouteObject[] = appRoutes, parent = ''): AppRoute[] {
  return routes.flatMap((route): AppRoute[] => {
    const path = route.path ? joined(parent, route.path) : parent
    if (route.children?.length) return routesWithHandles(route.children, path)
    return route.path || route.index ? [{ ...(route as AppRoute), path }] : []
  })
}

/** Every page's whole path, in table order. */
export function routePaths(routes: RouteObject[] = appRoutes): string[] {
  return routesWithHandles(routes).map((route) => route.path ?? '')
}

/** Starts loading the code of the page at an address, so it is there when the page opens. */
export function loadPage(address: string) {
  const handle = matchRoutes(appRoutes, address)?.at(-1)?.route.handle as RouteHandle | undefined
  void handle?.load?.()
}
