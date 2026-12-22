import { here } from '../app/href'
import { lazy, Suspense, useEffect, useId, useMemo, useRef, useState, type KeyboardEvent, type ReactNode } from 'react'
import { Link, Navigate, useLocation, useNavigate, useParams } from 'react-router-dom'

import { useAuthenticatedSession, type AuthenticatedSession } from '../auth/session'
import { useProjectExperience, useWorkspaceExperience } from '../experience/layout'
import { ProjectPageError } from '../projects/ProjectPageStates'
import { useProject, useProjects } from '../projects/hooks'
import { projectLocationHref } from '../projects/locations'
import type { Project } from '../projects/types'
import { useShellPage } from '../shell/shellStore'
import { Banner, Button, ButtonLink, EmptyState, Icon, PageIconContext, RowLabel, SettingsSkeleton } from '../ui'
import { useSettingsRegistry } from './api'
import { isArchiving } from './archiving'
import { accountSettingsHref, projectSettingsHref, workspaceSettingsHref } from './paths'
import { GitHubReturnBanner } from './GitHubReturnBanner'
import { parseSettingsPath, workspaceSettingsSplat } from './route'
import { GROUP_LABELS, SETTINGS_PAGES, clustersIn, findPage, pageModule, pagesIn, type PageModuleState, type SettingsPage } from './registry'
import type { SettingsGroup, SettingsPageProps, SettingsVisibility } from './types'
import { defaultWorkspace, useViewedWorkspace } from './workspaceChoice'
import './settings.css'

const LAST_PROJECT_KEY = 'agent-workspace:settings:project'

function rememberedProject() {
  try {
    return window.sessionStorage.getItem(LAST_PROJECT_KEY)
  } catch {
    return null
  }
}

function rememberProject(projectId: string) {
  try {
    window.sessionStorage.setItem(LAST_PROJECT_KEY, projectId)
  } catch {
    // Only a convenience: settings open on the first project without it.
  }
}

// AWD-75: a settings page of a module that's off says so, as other pages do.
const TurnedOffPage = lazy(() => import('../modules/TurnedOffPage').then((module) => ({ default: module.TurnedOffPage })))

/**
 * The page; while the person's module settings load, a skeleton, so a page
 * that may be off never shows first; and the turned-off page when its module
 * is off for them.
 */
function OrTurnedOff({ page, children }: { page: PageModuleState; children: ReactNode }) {
  if (!page) return children
  const loading = <SettingsSkeleton label="Loading settings" />
  if (page.state === 'loading') return loading
  return (
    <Suspense fallback={loading}>
      <TurnedOffPage module={page.module} />
    </Suspense>
  )
}

/** A settings page's address; a workspace page opens in the workspace whose settings are shown. */
function hrefFor(entry: SettingsPage, projectId: string | null, workspaceSlug: string | undefined) {
  if (entry.group === 'account') return accountSettingsHref(entry.id)
  if (entry.group === 'workspace') return workspaceSettingsHref(entry.id, workspaceSlug)
  return projectId ? projectSettingsHref(projectId, entry.id) : null
}

function organizationFor(session: AuthenticatedSession, project: Project | null) {
  return project ? (session.organizations.find((organization) => organization.id === project.organizationId) ?? null) : null
}

/**
 * One area for your account (`/settings/account/...`), the workspace
 * (`/w/:ws/settings/...`) and each space in it (`/w/:ws/settings/spaces/:id/...`).
 */
export default function SettingsArea() {
  const session = useAuthenticatedSession()
  const { ws, '*': splat = '' } = useParams()
  const location = useLocation()
  const navigate = useNavigate()
  const route = parseSettingsPath(ws ? workspaceSettingsSplat(splat) : splat, location.search)
  const projectList = useProjects()
  const workspace = defaultWorkspace(session)
  const [pickedWorkspace, viewWorkspace] = useViewedWorkspace(session)
  // In a workspace's address, its settings are the ones shown, and only its spaces.
  const addressed = ws ? (session.organizations.find((organization) => organization.slug === ws) ?? null) : null
  const viewedWorkspace = addressed ?? pickedWorkspace
  const projects = useMemo(
    () => (projectList.data?.projects ?? []).filter((project) => !addressed || project.organizationId === addressed.id),
    [projectList.data, addressed],
  )
  const [navOpen, setNavOpen] = useState(false)
  const toggle = useRef<HTMLButtonElement>(null)
  useShellPage({ mainClassName: 'aw-main--page' })

  const routeProjectId = route.kind === 'page' && route.group === 'project' ? route.projectId : null
  const cameFrom = (location.state as { fromProjectId?: unknown } | null)?.fromProjectId
  const fromProjectId = typeof cameFrom === 'string' && projects.some((project) => project.id === cameFrom) ? cameFrom : null
  const preferredProjectId =
    routeProjectId ??
    fromProjectId ??
    projects.find((project) => project.id === rememberedProject())?.id ??
    projects[0]?.id ??
    null
  const remembered = routeProjectId ?? fromProjectId
  useEffect(() => {
    if (remembered) rememberProject(remembered)
  }, [remembered])

  const routeProject = useProject(routeProjectId ?? '')
  const pickerProject =
    (routeProject.data?.id === preferredProjectId ? routeProject.data : null) ??
    projects.find((project) => project.id === preferredProjectId) ??
    null

  const projectExperience = useProjectExperience(pickerProject?.id)
  // AWD-75: account pages follow your own workspace's modules; workspace
  // pages, the workspace you're looking at.
  const accountModules = useWorkspaceExperience(workspace?.id)
  const workspaceModules = useWorkspaceExperience(viewedWorkspace?.id)
  const contexts: Record<SettingsGroup, SettingsVisibility> = {
    account: { session, workspace, project: null, projects, modules: accountModules },
    workspace: { session, workspace: viewedWorkspace, project: null, projects, modules: workspaceModules },
    project: { session, workspace: organizationFor(session, pickerProject), project: pickerProject, projects, experience: projectExperience },
  }

  // Close the phone menu whenever the page changes.
  const [shownPath, setShownPath] = useState(location.pathname)
  if (shownPath !== location.pathname) {
    setShownPath(location.pathname)
    setNavOpen(false)
  }

  if (route.kind === 'redirect') {
    // Keep the old link's query, and its own place on the page over the section the redirect names.
    const [path, section] = route.to.split('#')
    const hash = location.hash || (section ? `#${section}` : '')
    return <Navigate replace state={location.state} to={`${path}${location.search}${hash}`} />
  }
  if (route.group === 'project' && !route.projectId) {
    if (projectList.isPending) return <SettingsSkeleton label="Loading projects" />
    if (preferredProjectId) return <Navigate replace to={projectSettingsHref(preferredProjectId)} />
  }

  const group = route.group
  const entry = findPage(group, route.section)
  let content
  if (group === 'project' && !route.projectId) {
    content = (
      <EmptyState
        action={
          <ButtonLink icon="plus" to={here('/projects/new')} variant="primary">
            New project
          </ButtonLink>
        }
        icon="settings"
        title="No projects yet"
      >
        Project settings appear here once you create or join a project.
      </EmptyState>
    )
  } else if (group === 'workspace' && !viewedWorkspace) {
    content = (
      <EmptyState icon="users" title="You’re not in a workspace">
        Join a workspace with an invitation link to see its settings.
      </EmptyState>
    )
  } else if (group === 'project') {
    content = (
      <ProjectScope
        entry={entry}
        projects={projects}
        query={routeProject}
        session={session}
        section={route.section}
      />
    )
  } else {
    const context = contexts[group]
    if (entry && projectList.isPending && !(entry.visible?.(context) ?? true)) {
      // Some pages depend on the person's projects; wait for them before deciding.
      content = <SettingsSkeleton label="Loading settings" />
    } else if (!entry) {
      const first = pagesIn(group, context)[0]
      return <Navigate replace to={first ? (hrefFor(first, null, viewedWorkspace?.slug) ?? accountSettingsHref('profile')) : accountSettingsHref('profile')} />
    } else if (!(entry.visible?.(context) ?? true)) {
      // A real page this person can't use: say so, rather than land them somewhere else without a word.
      content = (
        <EmptyState icon="lock" title={`${entry.label} isn’t open to your role`}>
          {group === 'workspace'
            ? 'People who manage the workspace change these settings. Ask an owner or admin if something here needs changing.'
            : 'Your role doesn’t use these settings yet.'}
        </EmptyState>
      )
    } else {
      // A new page for each workspace, so nothing typed for one is saved to the next.
      content = (
        <OrTurnedOff page={pageModule(context, group, entry.id)}>
          <PageBody entry={entry} key={context.workspace?.id} props={{ ...context, project: null }} />
        </OrTurnedOff>
      )
    }
  }

  // The phone menu's button names the page the way the nav does, with the
  // project's name in place of the group for a project page.
  const scope = group === 'project' && pickerProject ? pickerProject.name : GROUP_LABELS[group]
  const current = entry ? `${scope} · ${entry.label}` : scope

  return (
    <>
      <div
        className={navOpen ? 'aw-settings is-nav-open' : 'aw-settings'}
        onKeyDown={(event) => {
          if (event.key !== 'Escape' || !navOpen || event.defaultPrevented || event.nativeEvent.isComposing) return
          if (!(event.target instanceof Element) || !event.target.closest('#settings-nav, .aw-settings__toggle')) return
          event.preventDefault()
          setNavOpen(false)
          toggle.current?.focus()
        }}
      >
        <button
          aria-controls="settings-nav"
          aria-expanded={navOpen}
          className="aw-settings__toggle"
          onClick={() => setNavOpen((open) => !open)}
          ref={toggle}
          type="button"
        >
          <Icon name={entry?.icon ?? 'settings'} />
          <span className="aw-settings__toggle-label">{current}</span>
          <Icon name="chevron-down" />
        </button>
        <SettingsNav
          contexts={contexts}
          currentGroup={group}
          currentSection={route.section}
          onPickProject={(projectId) =>
            navigate(projectSettingsHref(projectId, group === 'project' ? route.section : 'general'))
          }
          onPickWorkspace={(organizationId) => {
            viewWorkspace(organizationId)
            const picked = session.organizations.find((organization) => organization.id === organizationId)
            if (picked) navigate(workspaceSettingsHref(group === 'workspace' ? route.section : 'general', picked.slug))
          }}
          pickerProject={pickerProject}
          projects={projects}
          session={session}
          workspace={viewedWorkspace}
        />
        <div className="aw-settings__content">
          {!(group === 'project' && route.section === 'repositories') && (
            <GitHubReturnBanner className="aw-settings__notice" key={location.pathname} />
          )}
          {content}
        </div>
      </div>
    </>
  )
}

function PageBody({ entry, props }: { entry: SettingsPage; props: SettingsPageProps }) {
  const Page = entry.component
  return (
    <div className="aw-page aw-page--settings aw-settings__page">
      <Suspense fallback={<SettingsSkeleton label={`Loading ${entry.label.toLocaleLowerCase()}`} />}>
        {/* The header shows the icon the navigation shows for this page. */}
        <PageIconContext.Provider value={entry.icon}>
          <Page {...props} />
        </PageIconContext.Provider>
      </Suspense>
    </div>
  )
}

/**
 * A project page: loads the project and checks you can use the page. It doesn't
 * remember settings as where you were, or the project's tile would lead back here.
 */
function ProjectScope({
  entry,
  projects,
  query,
  section,
  session,
}: {
  entry: SettingsPage | null
  projects: Project[]
  query: ReturnType<typeof useProject>
  section: string
  session: AuthenticatedSession
}) {
  const experience = useProjectExperience(query.data?.id)
  const project = query.data ?? null
  if (query.isPending) return <SettingsSkeleton label="Loading project" />
  if (query.isError || !project) return <ProjectPageError error={query.error ?? undefined} onRetry={() => void query.refetch()} />
  if (project.archivedAt && !isArchiving(project.id)) {
    return <Navigate replace to={projectLocationHref(project.id, { kind: 'project_overview' })} />
  }
  const workspace = organizationFor(session, project)
  const context = { session, workspace, project, projects }
  if (!entry || !(entry.visible?.(context) ?? true)) {
    if (section === 'general') return null
    return <Navigate replace to={projectSettingsHref(project.id)} />
  }
  return (
    <OrTurnedOff page={pageModule({ ...context, experience }, 'project', entry.id)}>
      <PageBody entry={entry} key={project.id} props={{ session, workspace, project, projects }} />
    </OrTurnedOff>
  )
}

function SettingsNav({
  contexts,
  currentGroup,
  currentSection,
  onPickProject,
  onPickWorkspace,
  pickerProject,
  projects,
  session,
  workspace,
}: {
  contexts: Record<SettingsGroup, SettingsVisibility>
  currentGroup: SettingsGroup
  currentSection: string
  onPickProject: (projectId: string) => void
  /** Only changes which workspace's settings show; the default stays. */
  onPickWorkspace: (organizationId: string) => void
  pickerProject: Project | null
  projects: Project[]
  session: AuthenticatedSession
  workspace: SettingsVisibility['workspace']
}) {
  const [query, setQuery] = useState('')
  const workspaceId = useId()
  const projectId = useId()
  const groupId = useId()
  const navRef = useRef<HTMLElement>(null)
  // Three groups and some forty pages don't fit a window: only the group
  // you're in starts open, and the others open from their names.
  const [openGroups, setOpenGroups] = useState<ReadonlySet<SettingsGroup>>(() => new Set([currentGroup]))
  const [shownGroup, setShownGroup] = useState(currentGroup)
  if (shownGroup !== currentGroup) {
    setShownGroup(currentGroup)
    if (!openGroups.has(currentGroup)) setOpenGroups(new Set([...openGroups, currentGroup]))
  }
  const [unfolded, setUnfolded] = useState<ReadonlySet<SettingsGroup>>(() => new Set())
  const toggleGroup = (group: SettingsGroup) =>
    setOpenGroups((current) => {
      const next = new Set(current)
      if (!next.delete(group)) next.add(group)
      return next
    })
  // The page you're on is always in sight in the list, however you got there.
  useEffect(() => {
    navRef.current?.querySelector('[aria-current="page"]')?.scrollIntoView?.({ block: 'nearest' })
  }, [currentGroup, currentSection])
  // Where Projects is off, the spaces that remain are called spaces (W1.39).
  const spaceWord = contexts.workspace.modules?.moduleOn('projects') === false ? 'space' : 'project'
  const searching = query.trim().length > 0

  const link = (entry: SettingsPage, gap: boolean) => {
    const href = hrefFor(entry, pickerProject?.id ?? null, workspace?.slug)
    if (!href) return null
    const current = entry.group === currentGroup && entry.id === currentSection
    return (
      <li className={gap ? 'aw-settings__gap' : undefined} key={`${entry.group}:${entry.id}`}>
        <Link aria-current={current ? 'page' : undefined} className="aw-settings__link" to={href}>
          <Icon name={entry.icon} />
          <RowLabel title={entry.label} wrap />
        </Link>
      </li>
    )
  }

  // What people change day to day comes first. The rest folds under "More",
  // open while you are on one of its pages. Related pages sit together.
  const links = (group: SettingsGroup) => {
    const [everyday = [], ...rest] = clustersIn(group, contexts[group])
    const more = rest.flat()
    const inMore = group === currentGroup && more.some((entry) => entry.id === currentSection)
    // Folding a single page away would save nothing.
    const open = inMore || more.length < 2 || unfolded.has(group)
    return (
      <>
        {everyday.map((entry) => link(entry, false))}
        {open ? rest.flatMap((cluster) => cluster.map((entry, index) => link(entry, index === 0))) : null}
        {inMore || more.length < 2 ? null : (
          <li className={open ? 'aw-settings__gap' : undefined}>
            <button
              aria-expanded={open}
              className="aw-settings__link aw-settings__more"
              onClick={() =>
                setUnfolded((current) => {
                  const next = new Set(current)
                  if (!next.delete(group)) next.add(group)
                  return next
                })
              }
              type="button"
            >
              <Icon name={open ? 'chevron-down' : 'more'} />
              <RowLabel title={open ? 'Show less' : `${more.length} more`} />
            </button>
          </li>
        )}
      </>
    )
  }

  // A group's name opens and closes it; beside it, which workspace or project
  // it's about, unless the open group's own picker already says so.
  const groupHead = (group: SettingsGroup, label: string, about?: string) => (
    <h2 className="aw-settings__grouplabel">
      <button aria-controls={`${groupId}-${group}`} aria-expanded={openGroups.has(group)} className="aw-settings__grouptoggle" onClick={() => toggleGroup(group)} type="button">
        <Icon name="chevron-right" size={14} />
        <span>{label}</span>
        {about ? <span className="aw-settings__groupabout">{about}</span> : null}
      </button>
    </h2>
  )

  return (
    <nav aria-label="Settings" className="aw-settings__nav" id="settings-nav" ref={navRef}>
      <SettingsSearch contexts={contexts} onQuery={setQuery} pickerProjectId={pickerProject?.id ?? null} query={query} />
      {!searching && (
        <>
          <div className="aw-settings__group">
            {groupHead('account', GROUP_LABELS.account)}
            <div hidden={!openGroups.has('account')} id={`${groupId}-account`}>
              <ul aria-label="Account settings" className="aw-settings__links">
                {links('account')}
              </ul>
            </div>
          </div>
          {workspace && (
            <div className="aw-settings__group">
              {groupHead('workspace', GROUP_LABELS.workspace, openGroups.has('workspace') && session.organizations.length > 1 ? undefined : workspace.name)}
              <div className="aw-settings__groupbody" hidden={!openGroups.has('workspace')} id={`${groupId}-workspace`}>
              {session.organizations.length > 1 && (
                <div className="aw-settings__picker">
                  <label className="visually-hidden" htmlFor={workspaceId}>
                    Workspace
                  </label>
                  <select id={workspaceId} onChange={(event) => onPickWorkspace(event.target.value)} value={workspace.id}>
                    {session.organizations.map((organization) => (
                      <option key={organization.id} value={organization.id}>
                        {organization.name}
                      </option>
                    ))}
                  </select>
                  <Icon name="chevron-down" size={14} />
                </div>
              )}
              <ul aria-label="Workspace settings" className="aw-settings__links">
                {links('workspace')}
              </ul>
              </div>
            </div>
          )}
          {projects.length > 0 && (
            <div className="aw-settings__group">
              {groupHead('project', spaceWord === 'project' ? GROUP_LABELS.project : 'Space settings', openGroups.has('project') ? undefined : pickerProject?.name)}
              <div className="aw-settings__groupbody" hidden={!openGroups.has('project')} id={`${groupId}-project`}>
              <div className="aw-settings__picker">
                <label className="visually-hidden" htmlFor={projectId}>
                  {spaceWord === 'project' ? 'Project' : 'Space'}
                </label>
                <select id={projectId} onChange={(event) => onPickProject(event.target.value)} value={pickerProject?.id ?? ''}>
                  {!pickerProject && <option value="">{`Choose a ${spaceWord}`}</option>}
                  {pickerProject && !projects.some((project) => project.id === pickerProject.id) && (
                    <option value={pickerProject.id}>{pickerProject.name}</option>
                  )}
                  {projects.map((project) => (
                    <option key={project.id} value={project.id}>
                      {project.name}
                    </option>
                  ))}
                </select>
                <Icon name="chevron-down" size={14} />
              </div>
              {pickerProject && (
                <ul aria-label={spaceWord === 'project' ? 'Project settings' : 'Space settings'} className="aw-settings__links">
                  {links('project')}
                </ul>
              )}
              </div>
            </div>
          )}
        </>
      )}
    </nav>
  )
}

type SearchResult = { id: string; href: string; title: string; detail: string; icon: SettingsPage['icon'] }

function matches(text: string, terms: string[]) {
  const haystack = text.toLocaleLowerCase()
  return terms.every((term) => haystack.includes(term))
}

/** Finds pages by name and keywords, and individual settings by their label and description. */
function SettingsSearch({
  contexts,
  onQuery,
  pickerProjectId,
  query,
}: {
  contexts: Record<SettingsGroup, SettingsVisibility>
  onQuery: (query: string) => void
  pickerProjectId: string | null
  query: string
}) {
  const navigate = useNavigate()
  const listRef = useRef<HTMLUListElement>(null)
  const terms = query.trim().toLocaleLowerCase().split(/\s+/).filter(Boolean)
  const registry = useSettingsRegistry(terms.length > 0)
  const resultsId = useId()

  const results = useMemo<SearchResult[]>(() => {
    if (!terms.length) return []
    const visible = SETTINGS_PAGES.filter(
      (entry) =>
        (entry.visible?.(contexts[entry.group]) ?? true) &&
        pageModule(contexts[entry.group], entry.group, entry.id)?.state !== 'off' &&
        hrefFor(entry, pickerProjectId, contexts.workspace.workspace?.slug),
    )
    const found: SearchResult[] = visible
      .filter((entry) => matches([entry.label, GROUP_LABELS[entry.group], ...entry.keywords].join(' '), terms))
      .map((entry) => ({
        id: `page:${entry.group}:${entry.id}`,
        href: hrefFor(entry, pickerProjectId, contexts.workspace.workspace?.slug) ?? '',
        title: entry.label,
        detail: GROUP_LABELS[entry.group],
        icon: entry.icon,
      }))
    for (const definition of registry.data ?? []) {
      if (!matches(`${definition.label} ${definition.description} ${definition.key}`, terms)) continue
      for (const entry of visible) {
        const scope = entry.group === 'project' ? 'project' : entry.group === 'workspace' ? 'workspace' : 'user'
        if (!entry.settings?.some((prefix) => definition.key.startsWith(prefix))) continue
        if (!definition.scopes.includes(scope)) continue
        found.push({
          id: `setting:${entry.group}:${definition.key}`,
          href: `${hrefFor(entry, pickerProjectId, contexts.workspace.workspace?.slug)}#setting-${definition.key}`,
          title: definition.label,
          detail: `${GROUP_LABELS[entry.group]} · ${entry.label}`,
          icon: entry.icon,
        })
      }
    }
    return found
    // `terms` is derived from `query`.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [contexts, pickerProjectId, query, registry.data])

  const onKeyDown = (event: KeyboardEvent<HTMLInputElement>) => {
    if (event.defaultPrevented || event.nativeEvent.isComposing) return
    if (event.key === 'Escape' && query) {
      event.preventDefault()
      onQuery('')
    } else if (event.key === 'Enter' && results[0]) {
      event.preventDefault()
      navigate(results[0].href)
      onQuery('')
    } else if (event.key === 'ArrowDown' && results.length) {
      event.preventDefault()
      listRef.current?.querySelector<HTMLElement>('a')?.focus()
    }
  }

  const onListKeyDown = (event: KeyboardEvent<HTMLUListElement>) => {
    if (event.defaultPrevented || event.nativeEvent.isComposing) return
    const links = [...(listRef.current?.querySelectorAll<HTMLElement>('a') ?? [])]
    const index = links.indexOf(document.activeElement as HTMLElement)
    if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
      event.preventDefault()
      const next = index + (event.key === 'ArrowDown' ? 1 : -1)
      if (next < 0) document.getElementById(`${resultsId}-input`)?.focus()
      else links[Math.min(next, links.length - 1)]?.focus()
    } else if (event.key === 'Escape') {
      event.preventDefault()
      onQuery('')
      document.getElementById(`${resultsId}-input`)?.focus()
    }
  }

  return (
    <div className="aw-settings__search">
      <div className="aw-field__control">
        <span className="aw-field__prefix">
          <Icon name="search" size={14} />
        </span>
        <input
          aria-controls={results.length ? resultsId : undefined}
          aria-label="Search settings"
          autoComplete="off"
          id={`${resultsId}-input`}
          onChange={(event) => onQuery(event.target.value)}
          onKeyDown={onKeyDown}
          placeholder="Search settings"
          type="search"
          value={query}
        />
      </div>
      {terms.length > 0 && (
        <div className="aw-settings__results">
          {results.length ? (
            <ul aria-label="Matching settings" id={resultsId} onKeyDown={onListKeyDown} ref={listRef}>
              {results.map((result) => (
                <li key={result.id}>
                  <Link className="aw-settings__link aw-settings__result" onClick={() => onQuery('')} to={result.href}>
                    <Icon name={result.icon} />
                    <RowLabel detail={result.detail} title={result.title} wrap />
                  </Link>
                </li>
              ))}
            </ul>
          ) : registry.isPending ? (
            <p className="aw-settings__noresults" role="status">
              Searching…
            </p>
          ) : registry.isError ? null : (
            <p className="aw-settings__noresults" role="status">
              Nothing matches “{query.trim()}”.
            </p>
          )}
          {registry.isError ? <Banner onRetry={() => void registry.refetch()} tone="warning">Some settings couldn’t be searched.</Banner> : null}
          <Button
            onClick={() => {
              onQuery('')
              document.getElementById(`${resultsId}-input`)?.focus()
            }}
            size="sm"
            variant="ghost"
          >
            Clear search
          </Button>
        </div>
      )}
    </div>
  )
}
