import { useCallback, useEffect, useMemo, useState } from 'react'
import { useQueryClient, type QueryClient } from '@tanstack/react-query'
import { useLocation, useNavigate } from 'react-router-dom'
import paletteClaims from 'virtual:modules/slots/palette'
import slashClaims from 'virtual:modules/slots/slash'

import { assistantReachable, useAssistant } from '../agents/assistant'
import { clearAuthenticatedQueryCache, logout, SIGNED_OUT, useAuthenticatedSession } from '../auth/session'
import { useProjectConversationSidebar } from '../conversations/hooks'
import { MESSAGE_SHORTCUTS } from '../conversations/messageShortcuts'
import { isWorkspacePath, legacyPathOf } from '../app/href'
import { useWorkspace, useWorkspaceHref, useWorkspaceId } from '../app/workspace'
import { can } from '../auth/can'
import { useHomeExperience, useProjectExperience, type Experience } from '../experience/layout'
import { conversationTitle, openDm, useDirectOverview } from '../direct/api'
import { projectLocationHref } from '../projects/locations'
import { projectSettingsHref, workspaceSettingsHref } from '../settings/paths'
import { useProjects, useSwitchProject, useUpdateProjectNavigation } from '../projects/hooks'
import type { PaletteEntry } from '../modules/define'
import { moduleSwitchable, ownerOf } from '../modules/ownership'
import { MODULE_IDS, moduleName } from '../modules/names'
import { moduleOfPath } from '../modules/pageOwners'
import { paletteEntries } from '../modules/registry'
import { ProjectInitials } from '../projects/ProjectInitials'
import { chooseLight, chooseTheme, lookInUse, lookOf, LOOKS, themeFor, type Light } from '../theme/lookChoice'
import { THEME_PRESETS } from '../theme/slots'
import { useTheme } from '../theme/themeContext'
import { Avatar, Button, Dialog, countLabel, isMac, showToast, type CommandItem } from '../ui'
import { CommandMenu } from '../ui/commandMenu'
import { SLASH_COMMANDS } from '../later/slashCommands'
import { useSavedSearches } from '../memory/savedSearches'
import { createTaskHref } from '../work-items/links'
import { closeCommandMenu, openMarkAllRead, openShortcutSheet, pageCommands, useCommandState } from './commandStore'
import { markAllRead } from './markAllRead'
import { pauseChoices, pausedUntilLabel, useNotificationPause } from './notificationPause'
import { AFTER_RESULTS, stillFits, useQuickSearch, withResults } from './quickResults'
import { placeIcon, readRecentPlaces } from './recentPlaces'
import { shortcutOn } from './shortcutModules'
import { SHORTCUTS } from './shortcutSheet'
import { VIEW_NAMES, viewKeys, type KeyedView } from '../views/viewKeys'
import { parseTaskKey } from './shortcuts'
import { projectPath, useRouteProject } from './useRouteProject'

const LIGHTS = [
  { id: 'light:light', light: 'light', label: 'Use light mode', said: 'Light mode is on', icon: 'palette', keywords: ['light', 'theme', 'light mode'] },
  { id: 'light:dark', light: 'dark', label: 'Use dark mode', said: 'Dark mode is on', icon: 'moon', keywords: ['dark', 'theme', 'dark mode', 'night'] },
  { id: 'light:device', light: 'device', label: 'Match the device’s light or dark', said: 'Light or dark follows the device', icon: 'palette', keywords: ['theme', 'system', 'dark mode', 'light mode'] },
] as const satisfies readonly { id: string; light: Light; label: string; said: string; icon: string; keywords: string[] }[]

/** A module's palette entry (M1.4), as the menu lists it. */
function paletteItem(entry: PaletteEntry) {
  return { id: entry.id, label: entry.label, icon: entry.icon, shortcut: entry.shortcut, keywords: entry.keywords }
}

function useSettled(value: string, delay = 90) {
  const [settled, setSettled] = useState(value)
  useEffect(() => {
    const timer = window.setTimeout(() => setSettled(value), delay)
    return () => window.clearTimeout(timer)
  }, [delay, value])
  return settled
}

/**
 * The command menu and the shortcut sheet. Loaded on first open (and
 * prefetched when the browser is idle) by CommandCenter, which owns the
 * shortcuts that open them.
 */
export function CommandPalette() {
  const session = useAuthenticatedSession()
  const navigate = useNavigate()
  const location = useLocation()
  const queryClient = useQueryClient()
  const theme = useTheme()
  const notificationPause = useNotificationPause()
  const state = useCommandState()
  const projectsQuery = useProjects()
  const projects = useMemo(
    () => (projectsQuery.data?.projects ?? []).filter((project) => !project.archivedAt),
    [projectsQuery.data?.projects],
  )
  const current = useRouteProject(projects)
  // AWD-75: entries of modules that are off for the person don't show, nor
  // those of a module that can be off while the person's settings load.
  const projectExperience = useProjectExperience(current?.id)
  const homeExperience = useHomeExperience()
  const homeId = useWorkspaceId()
  const toWorkspace = useWorkspaceHref()
  const direct = useDirectOverview()
  // AWD-57: whatever is typed can go to the workspace's assistant.
  const workspace = useWorkspace()
  const assistantShown = homeExperience.shows('workspace.assistant') && homeExperience.moduleOn('agents')
  const assistant = useAssistant(state.open === 'commands' && assistantShown)
  const canAsk = assistantShown && assistantReachable(assistant.data, can(workspace, 'agents.create'))
  const { mutateAsync: updateNavigation } = useUpdateProjectNavigation()
  const { mutateAsync: switchProject } = useSwitchProject()
  const sidebar = useProjectConversationSidebar(
    state.open === 'commands' && !current?.modulesOff?.includes('channels') ? current?.id ?? '' : '',
  )
  const [query, setQuery] = useState('')
  const typed = query.trim()
  const searching = state.open === 'commands'
  // AWD-348: one search for everything with a name or with the words in it.
  const settled = useSettled(typed)
  const search = useQuickSearch(settled, current?.id, searching)
  const hits = useMemo(() => {
    if (typed.length < 2) return []
    const answered = search.data?.hits ?? []
    // While the letters just typed are being searched, what still fits them stays.
    return settled === typed && !search.isPlaceholderData ? answered : answered.filter((hit) => stillFits(hit, typed))
  }, [search.data, search.isPlaceholderData, settled, typed])
  const savedSearches = useSavedSearches(state.open === 'commands')
  // Open with the requested text each time; forget it on close.
  const [openedWith, setOpenedWith] = useState<string | null>(null)
  if (state.open === 'commands' && openedWith === null) {
    setOpenedWith(state.initialQuery)
    setQuery(state.initialQuery)
  } else if (state.open !== 'commands' && openedWith !== null) {
    setOpenedWith(null)
    setQuery('')
  }


  const messagePerson = useCallback(
    (id: string, name: string) => {
      void openDm(id, homeId)
        .then((conversationId) => navigate(`/messages/${encodeURIComponent(conversationId)}`))
        .catch((reason: unknown) =>
          showToast({ tone: 'danger', title: `The conversation with ${name} didn’t open`, description: reason instanceof Error ? reason.message : 'Try again.' }),
        )
    },
    [homeId, navigate],
  )

  const items = useMemo<CommandItem[]>(() => {
    if (state.open !== 'commands') return []
    // A workspace's pages open in the workspace the person is in.
    const go = (to: string) => () => navigate(isWorkspacePath(to) ? toWorkspace(to) : to)
    const list: CommandItem[] = []

    // Where you were last, for opening the menu and pressing Enter; once you
    // type, every place this browser remembers, by its name.
    {
      const here = location.pathname
      const elsewhere = readRecentPlaces(session.user.actorId).filter((place) => place.path !== here)
      for (const place of typed ? elsewhere : elsewhere.slice(0, 6)) {
        list.push({ id: `r:${place.path}`, group: 'Recent', label: place.title, icon: placeIcon(place.path), onSelect: go(place.path), ...destination(place.path, queryClient, homeId) })
      }
    }

    if (current) {
      const id = current.id
      list.push(
        { id: 'p:overview', group: current.name, label: 'Overview', icon: 'home', onSelect: go(projectPath(id)) },
        ...paletteEntries('project').filter((entry) => !entry.part || projectExperience.shows(entry.part)).map((entry) => ({ ...paletteItem(entry), group: current.name, onSelect: go(projectPath(id, entry.path)) })),
        { id: 'p:settings', group: current.name, label: 'Project settings', icon: 'settings', shortcut: 'G S', keywords: ['members', 'invite', 'repositories', 'github', 'agents', 'automation', 'environments'], onSelect: go(projectSettingsHref(id)) },
      )
      for (const channel of sidebar.data?.channels ?? []) {
        if (channel.archivedAt) continue
        list.push({
          id: `c:${channel.id}`,
          group: 'Channels',
          label: `#${channel.name}`,
          icon: 'hash',
          hint: channel.unread ? 'New messages' : undefined,
          onSelect: go(projectPath(id, `/channels/${encodeURIComponent(channel.id)}`)),
        })
        for (const thread of channel.threads) {
          if (thread.archivedAt) continue
          list.push({
            id: `t:${thread.id}`,
            group: 'Threads',
            label: thread.name,
            icon: 'messages',
            hint: `in #${channel.name}`,
            onSelect: go(projectPath(id, `/threads/${encodeURIComponent(thread.id)}`)),
          })
        }
      }
    }

    const typedKey = parseTaskKey(query)
    // A task's own page finds its project, and says when no task has that key.
    if (typedKey && !hits.some((hit) => hit.kind === 'task' && hit.detail?.startsWith(typedKey.key))) {
      list.push({ id: `k:${typedKey.key}`, group: 'Tasks', label: `Open ${typedKey.key}`, icon: 'checklist', matched: true, onSelect: go(`/${typedKey.key}`) })
    }

    for (const saved of savedSearches.data?.searches ?? []) {
      list.push({
        id: `ss:${saved.id}`,
        group: 'Saved searches',
        label: saved.name,
        hint: saved.name === saved.query ? undefined : saved.query,
        icon: 'search',
        keywords: [saved.query],
        onSelect: go(`/search?${new URLSearchParams({ q: saved.query })}`),
      })
    }

    // The first results are in the menu; the rest, with dates and filters, on the search page.
    if (typed) {
      const words = new URLSearchParams({ q: typed })
      if (current) {
        list.push({
          id: 's:project',
          group: 'Search',
          label: `See every result in ${current.name}`,
          icon: 'search',
          matched: true,
          score: AFTER_RESULTS,
          onSelect: go(`/search?${words}&projectId=${encodeURIComponent(current.id)}`),
        })
      }
      // Two words or more can be a question.
      if (homeExperience.shows('search.answers') && /\S\s+\S/.test(typed)) {
        list.push({ id: 's:answer', group: 'Search', label: `Answer “${typed.length > 60 ? `${typed.slice(0, 60)}…` : typed}”`, hint: 'With sources', icon: 'message', matched: true, score: AFTER_RESULTS, onSelect: go(`/search?${words}&ask=1`) })
      }
      list.push({ id: 's:everywhere', group: 'Search', label: `See every result for “${typed}”`, icon: 'search', matched: true, score: AFTER_RESULTS, onSelect: go(`/search?${words}`) })
    }

    list.push(...pageCommands(state.page))

    if (current) {
      list.push({
        id: 'a:create-task',
        group: 'Actions',
        label: 'Create task',
        icon: 'plus',
        shortcut: 'C',
        keywords: ['new task', 'work item', 'issue'],
        // Keeps the open tasks view (filters, board, open task) behind the dialog.
        onSelect: () => navigate(createTaskHref(current.id, window.location)),
      })
    }
    for (const project of projects) {
      if (project.id === current?.id) continue
      list.push({
        id: `a:create-task:${project.id}`,
        project: project.id,
        group: 'Actions',
        label: `Create task in ${project.name}`,
        icon: 'plus',
        keywords: ['new task'],
        onSelect: go(projectPath(project.id, '/work-items?create=task')),
      })
    }
    if (current?.capabilities.navigationWrite) {
      const project = current
      const pinned = project.navigation.pinned
      list.push({
        id: 'a:pin',
        group: 'Actions',
        label: pinned ? `Unpin ${project.name}` : `Pin ${project.name} to the top`,
        icon: 'star',
        keywords: ['pin', 'favorite', 'sidebar'],
        onSelect: () => {
          updateNavigation({ projectId: project.id, expectedVersion: project.navigation.version, navigation: project.navigation, pinned: !pinned })
            .then(() => showToast({ tone: 'success', title: pinned ? `${project.name} unpinned` : `${project.name} pinned` }))
            .catch((reason: unknown) =>
              showToast({ tone: 'danger', title: 'The pin didn’t change', description: reason instanceof Error ? reason.message : 'Try again.' }),
            )
        },
      })
    }
    if (session.user.capabilities.createProject) {
      list.push({ id: 'a:create-project', group: 'Actions', label: 'New project', icon: 'plus', keywords: ['create project'], onSelect: go('/projects/new') })
    }
    list.push({ id: 'a:setup', group: 'Actions', label: 'Workspace setup', icon: 'checklist', keywords: ['onboarding', 'welcome', 'getting started', 'set up'], onSelect: go('/welcome') })
    if (direct.data?.capabilities.startConversation) {
      list.push({ id: 'a:new-message', group: 'Actions', label: 'New message', icon: 'compose', keywords: ['dm', 'group'], onSelect: go('/messages/new') })
    }
    // The composer's slash commands that have a place outside a conversation.
    for (const command of SLASH_COMMANDS) {
      if (!command.paletteHref) continue
      list.push({
        id: `slash:${command.name}`,
        group: 'Actions',
        label: command.description,
        icon: command.icon,
        hint: `/${command.name}`,
        keywords: [`/${command.name}`, command.name],
        onSelect: go(command.paletteHref),
        // AWD-75: these lead to Later, so they follow Home's Inbox, not the open project.
        ...destination(command.paletteHref, queryClient, homeId),
      })
    }
    list.push({
      id: 'a:mark-all-read',
      group: 'Actions',
      label: 'Mark all messages read',
      icon: 'check',
      shortcut: '⇧ Esc',
      keywords: ['read all', 'clear unread', 'catch up'],
      onSelect: openMarkAllRead,
    })
    if (notificationPause.available) {
      const pauseFailed = (reason: unknown) =>
        showToast({ tone: 'danger', title: 'Notifications didn’t change', description: reason instanceof Error ? reason.message : 'Try again.' })
      const pauseWords = ['pause', 'do not disturb', 'dnd', 'snooze', 'quiet', 'mute', 'notifications']
      if (notificationPause.until) {
        list.push({
          id: 'a:resume-notifications',
          group: 'Actions',
          label: 'Resume notifications',
          hint: `Paused until ${pausedUntilLabel(notificationPause.until, new Date())}`,
          icon: 'play',
          keywords: pauseWords,
          onSelect: () => void notificationPause.resume().then(() => showToast({ tone: 'success', title: 'Notifications are back on' }), pauseFailed),
        })
      } else {
        for (const choice of pauseChoices(new Date())) {
          list.push({
            id: `a:pause-notifications:${choice.id}`,
            group: 'Actions',
            label: `Pause notifications ${choice.label.charAt(0).toLowerCase()}${choice.label.slice(1)}`,
            icon: 'moon',
            keywords: pauseWords,
            onSelect: () =>
              void notificationPause
                .pause(choice.until)
                .then(() => showToast({ tone: 'success', title: `Notifications paused until ${pausedUntilLabel(choice.until, new Date())}` }), pauseFailed),
          })
        }
      }
    }
    list.push({ id: 'a:shortcuts', group: 'Actions', label: 'Keyboard shortcuts', icon: 'info', shortcut: '?', onSelect: openShortcutSheet })
    list.push({
      id: 'a:sign-out',
      group: 'Actions',
      label: 'Sign out',
      icon: 'log-out',
      onSelect: () => {
        void logout()
          .then(() => {
            clearAuthenticatedQueryCache(queryClient)
            navigate(SIGNED_OUT, { replace: true })
          })
          .catch((reason: unknown) =>
            showToast({ tone: 'danger', title: 'You’re still signed in', description: reason instanceof Error ? reason.message : 'Try again.' }),
          )
      },
    })

    list.push(
      { id: 'g:home', group: 'Go to', label: 'Home', icon: 'home', shortcut: 'G H', onSelect: go('/home') },
      ...(homeExperience.shows('workspace.my_space')
        ? [{ id: 'g:my-space', group: 'Go to', label: 'My space', icon: 'user' as const, keywords: ['private', 'personal', 'drafts', 'notes', 'only me'], onSelect: go('/my-space') }]
        : []),
      ...paletteEntries('workspace').filter((entry) => !entry.part || homeExperience.shows(entry.part)).map((entry) => ({ ...paletteItem(entry), group: 'Go to', onSelect: go(entry.path) })),
      { id: 'g:search', group: 'Go to', label: 'Search', icon: 'search', shortcut: '/', onSelect: go('/search') },
      { id: 'g:appearance', group: 'Go to', label: 'Appearance', icon: 'palette', shortcut: 'G A', keywords: ['theme', 'colors', 'density', 'text size'], onSelect: go('/settings/account/appearance') },
      // Found by the name of anything that's off, too: this is where it's turned on.
      { id: 'g:features', group: 'Go to', label: 'Features', icon: 'settings', hint: 'Workspace settings', keywords: ['modules', 'turn on', 'turn off', 'layout', ...MODULE_IDS.filter((module) => !homeExperience.moduleOn(module)).map(moduleName)], onSelect: go(workspaceSettingsHref('features')) },
      { id: 'g:settings', group: 'Go to', label: 'Settings', icon: 'settings', keywords: ['account', 'profile', 'workspace', 'security', 'tokens'], onSelect: go('/settings') },
    )

    // Only the workspace you're in: another workspace's projects open from its own menu (W1.39).
    for (const project of projects.filter((project) => !homeId || project.organizationId === homeId)) {
      list.push({
        id: `pr:${project.id}`,
        project: project.id,
        group: 'Projects',
        label: project.name,
        hint: project.key,
        mark: <ProjectInitials project={project} size={20} />,
        keywords: [project.key],
        onSelect: () => {
          navigate(projectLocationHref(project.id, project.navigation.location))
          // Recorded in the background, so the rail knows it was opened.
          if (project.capabilities.navigationWrite) {
            switchProject({ projectId: project.id, expectedVersion: project.navigation.version, navigation: project.navigation }).catch(() => undefined)
          }
        },
      })
    }

    for (const conversation of direct.data?.conversations ?? []) {
      const title = conversationTitle(conversation, session.user.actorId)
      list.push({
        id: `d:${conversation.id}`,
        group: 'Messages',
        label: title,
        icon: conversation.kind === 'group' ? 'users' : 'message',
        hint: conversation.unread ? 'Unread' : undefined,
        onSelect: go(`/messages/${encodeURIComponent(conversation.id)}`),
      })
    }
    if (direct.data?.capabilities.startConversation) {
      // Someone you have a DM with is found as that DM.
      const inDms = new Set(direct.data.conversations.filter((conversation) => conversation.kind === 'dm').flatMap((conversation) => conversation.members.map((member) => member.id)))
      for (const person of direct.data.people) {
        if (person.id === session.user.actorId || (typed && inDms.has(person.id))) continue
        list.push({
          id: `u:${person.id}`,
          group: 'People',
          label: typed ? person.displayName : `Message ${person.displayName}`,
          hint: `@${person.handle}`,
          mark: <Avatar name={person.displayName} seed={person.id} size={20} />,
          keywords: [person.displayName, person.handle],
          onSelect: () => messagePerson(person.id, person.displayName),
        })
      }
    }

    const inUse = lookInUse(theme)
    for (const look of LOOKS) {
      list.push({
        id: `look:${look.id}`,
        group: 'Look',
        label: `Switch to ${look.name}`,
        icon: 'palette',
        keywords: ['look', 'theme', 'appearance', 'style', look.name],
        hint: inUse.look === look.id ? 'Current' : look.note,
        onSelect: () => chooseTheme(theme, themeFor(look.id, inUse.light), `${look.name} is on`),
      })
    }
    for (const { light, said, ...entry } of LIGHTS) {
      list.push({
        ...entry,
        group: 'Look',
        keywords: [...entry.keywords],
        hint: inUse.light === light ? 'Current' : undefined,
        onSelect: () => chooseLight(theme, light, said),
      })
    }
    for (const preset of THEME_PRESETS) {
      if (lookOf(preset.id)) continue
      list.push({
        id: `theme:${preset.id}`,
        group: 'Colors',
        label: `Use the ${preset.name} colors`,
        icon: 'palette',
        keywords: ['theme', 'colors', preset.name, preset.scheme === 'dark' ? 'dark mode' : 'light mode'],
        hint: theme.theme === preset.id && !theme.customTheme ? 'Current' : undefined,
        onSelect: () => chooseTheme(theme, preset.id, `${preset.name} colors are on`),
      })
    }
    // Typed words that aren't a place or a command: ask the assistant, in your DM with it.
    const asked = query.trim()
    if (canAsk && asked.length >= 2) {
      const name = assistant.data?.assistant?.name ?? 'the assistant'
      list.push({
        id: 'ask:assistant',
        group: 'Assistant',
        label: `Ask ${name}: “${asked.length > 80 ? `${asked.slice(0, 80)}…` : asked}”`,
        icon: 'bot',
        fallback: true,
        onSelect: () => navigate(toWorkspace('/assistant'), { state: { ask: asked } }),
      })
    }
    return list
  }, [assistant.data, canAsk, current, direct.data, hits, homeExperience, homeId, location.pathname, messagePerson, navigate, toWorkspace, notificationPause, projectExperience, projects, query, queryClient, savedSearches.data, session.user, sidebar.data, state.open, state.page, switchProject, theme, typed, updateNavigation])

  // AWD-75: an entry follows the module of where it leads, there: in another
  // project, that project's modules off (from the projects lists, so no
  // request per project); the open project's own entries, its settings; and
  // the rest, Home's. Not while those settings load. A typed task key opens
  // its task's project, whose own page decides.
  const shownItems = useMemo(() => {
    const listed = new Map(projects.map((project) => [project.id, project]))
    return items.filter((item) => {
      const module = item.module ?? paletteModule(item.id)
      if (!module || !moduleSwitchable(module) || item.ownerUnknown || item.id.startsWith('k:')) return true
      if (item.project && item.project !== current?.id) return !listed.get(item.project)?.modulesOff?.includes(module)
      const there = current && (item.project || IN_PROJECT.test(item.id)) ? projectExperience : homeExperience
      return there.modules !== 'loading' && there.moduleOn(module)
    })
  }, [current, homeExperience, items, projectExperience, projects])

  // With nothing typed, show where you'd most likely go; everything else is a search away.
  const visibleItems = useMemo(() => {
    if (typed) {
      return withResults({
        hits,
        items: shownItems,
        places: readRecentPlaces(session.user.actorId),
        typed,
        open: (hit) => {
          if (hit.path) navigate(isWorkspacePath(hit.path) ? toWorkspace(hit.path) : hit.path)
          else messagePerson(hit.id, hit.title)
        },
      })
    }
    const quiet = new Set(['Threads', 'People', 'Look', 'Colors'])
    // The project's main places; the rest (Timeline, Graph, Import a plan…) come up as you type.
    const projectFirst = new Set(['p:overview', 'p:tasks', 'p:board', 'p:pages'])
    return shownItems.filter(
      (item) =>
        !quiet.has(item.group) &&
        !(item.id.startsWith('p:') && !projectFirst.has(item.id)) &&
        item.id !== 'a:setup' &&
        item.id !== 'g:features' &&
        !item.id.startsWith('a:create-task:') &&
        !item.id.startsWith('a:pause-notifications:'),
    )
  }, [hits, messagePerson, navigate, session.user.actorId, shownItems, toWorkspace, typed])

  return (
    <>
      {state.open === 'commands' ? (
        <CommandMenu
          footer={
            <>
              <span>↑↓ to move</span>
              <span>↵ to open</span>
              {(current ? projectExperience : homeExperience).moduleOn('tasks') ? <span>Type a task key, like {current?.key ?? 'AWD'}-12</span> : null}
            </>
          }
          items={visibleItems}
          label="Command menu"
          loading={search.isFetching}
          onClose={closeCommandMenu}
          onQueryChange={setQuery}
          placeholder="Search everything, or run a command"
          query={query}
        />
      ) : null}
      <ShortcutSheet
        home={homeExperience}
        inProject={Boolean(current)}
        onClose={closeCommandMenu}
        open={state.open === 'shortcuts'}
        project={current ? projectExperience : null}
        taskView={viewAt(location.pathname, location.search)}
      />
      <MarkAllReadDialog onClose={closeCommandMenu} open={state.open === 'mark-all-read'} workspaceIds={[...(homeId ? [homeId] : []), ...projects.map((project) => project.organizationId)]} />
    </>
  )
}

/** The view on screen (a task list or board, or a collection), whose own keys the sheet lists too. */
function viewAt(pathname: string, search: string): KeyedView | null {
  if (/^\/projects\/[^/]+\/collections\/[^/]+\/?$/.test(legacyPathOf(pathname))) return 'table'
  if (!/^\/projects\/[^/]+\/work-items\/?$/.test(legacyPathOf(pathname))) return null
  return new URLSearchParams(search).get('view') === 'board' ? 'board' : 'list'
}

function ShortcutSheet({
  home,
  inProject,
  onClose,
  open,
  project,
  taskView,
}: {
  /** AWD-75: the settings the keys follow (shortcutOn), so the sheet lists what they do. */
  home: Experience
  inProject: boolean
  onClose: () => void
  open: boolean
  project: Experience | null
  taskView: KeyedView | null
}) {
  const groups = ['General', 'Go to', 'Conversations'] as const
  // The sheet already says how to open itself.
  const taskKeys = taskView ? viewKeys(taskView).filter((shortcut) => shortcut.keys.join() !== '?') : []
  return (
    <Dialog
      description={
        !inProject
          ? 'Open a project for its Tasks, Board, Pages and settings shortcuts.'
          : !taskView
            ? 'The task list and board have keys of their own, shown here when one is open.'
            : undefined
      }
      footer={<Button onClick={onClose}>Close</Button>}
      onClose={onClose}
      open={open}
      title="Keyboard shortcuts"
      width={640}
    >
      <div className="aw-shortcuts">
        {taskView ? (
          <section>
            <h3>{VIEW_NAMES[taskView]}</h3>
            <dl>
              {taskKeys.map((shortcut) => (
                <div className="aw-shortcuts__row" key={shortcut.label} style={{ display: 'contents' }}>
                  <dt>{shortcut.label}</dt>
                  <dd>
                    {shortcut.keys.map((key, index) => (
                      <kbd key={index}>{shownKey(key)}</kbd>
                    ))}
                  </dd>
                </div>
              ))}
            </dl>
          </section>
        ) : null}
        <section>
          <h3>Focused message</h3>
          <dl>
            {MESSAGE_SHORTCUTS.map((shortcut) => (
              <div className="aw-shortcuts__row" key={shortcut.label} style={{ display: 'contents' }}>
                <dt>{shortcut.label}</dt>
                <dd>
                  {shortcut.keys.map((key, index) => (
                    <kbd key={index}>{key}</kbd>
                  ))}
                </dd>
              </div>
            ))}
          </dl>
        </section>
        {groups.map((group) => (
          <section key={group}>
            <h3>{group}</h3>
            <dl>
              {SHORTCUTS.filter((shortcut) => shortcut.group === group && shortcutOn(shortcut.action, project, home)).map((shortcut) => (
                <div className="aw-shortcuts__row" key={shortcut.action} style={{ display: 'contents' }}>
                  <dt>{shortcut.label}</dt>
                  <dd aria-label={shortcut.keys.length === 2 && shortcut.keys[0] === 'G' ? `G then ${shortcut.keys[1]}` : shortcut.keys.map(spokenKey).join(' ')}>
                    {shortcut.keys.map((key, index) => (
                      <kbd key={index}>{shownKey(key)}</kbd>
                    ))}
                  </dd>
                </div>
              ))}
            </dl>
          </section>
        ))}
      </div>
    </Dialog>
  )
}

const SPOKEN_KEYS: Record<string, string> = isMac
  ? { '⌘': 'Command', '⌥': 'Option', '⇧': 'Shift', '↑': 'Up', '↓': 'Down', Esc: 'Escape' }
  : { '⌘': 'Control', '⌥': 'Alt', '⇧': 'Shift', '↑': 'Up', '↓': 'Down', Esc: 'Escape' }

/** The sheet's keys are written for a Mac; elsewhere they read Ctrl, Alt and Shift. */
const OTHER_KEYS: Record<string, string> = { '⌘': 'Ctrl', '⌥': 'Alt', '⇧': 'Shift' }

function shownKey(key: string) {
  return isMac ? key : (OTHER_KEYS[key] ?? key)
}

function spokenKey(key: string) {
  return SPOKEN_KEYS[key] ?? key
}

/** Asks first: there's no undo for marking everything read. */
function MarkAllReadDialog({ onClose, open, workspaceIds }: { onClose: () => void; open: boolean; workspaceIds: string[] }) {
  const queryClient = useQueryClient()
  const [busy, setBusy] = useState(false)
  const run = async () => {
    setBusy(true)
    try {
      const { marked, failed } = await markAllRead(workspaceIds)
      await queryClient.invalidateQueries()
      if (failed) {
        showToast({ tone: 'danger', title: `${countLabel(marked, 'conversation')} marked read, but some weren’t`, description: 'Try again in a moment.' })
      } else {
        showToast({ tone: 'success', title: marked ? `${countLabel(marked, 'conversation')} marked read` : 'Everything was already read' })
      }
      onClose()
    } catch (reason) {
      showToast({ tone: 'danger', title: 'Conversations weren’t marked read', description: reason instanceof Error ? reason.message : 'Try again.' })
    } finally {
      setBusy(false)
    }
  }
  return (
    <Dialog
      description="Every channel, thread, DM and group you can see will be marked read, and their notifications in your inbox with them."
      footer={
        <>
          <Button onClick={onClose}>Cancel</Button>
          <Button busy={busy} onClick={() => void run()} variant="primary">
            Mark messages read
          </Button>
        </>
      }
      onClose={onClose}
      open={open}
      title="Mark all messages read?"
    />
  )
}

/** AWD-75: entries that act in the open project; the rest lead across the workspace. */
const IN_PROJECT = /^(p:|c:|t:|s:project$|a:create-task$|a:pin$)/

/** Where a board or run is, as its page's cached answer says. */
type Owner = { projectId?: string | null; organizationId?: string; whiteboard?: Owner }

/**
 * AWD-75: where a place leads: its page's module, and its project. A run's
 * or a board's comes from its page's cached answer (no request here); a
 * board across Home's workspace follows Home; one not known here is left to
 * its own page.
 */
function destination(href: string, queryClient: QueryClient, homeId: string | null): Pick<CommandItem, 'module' | 'project' | 'ownerUnknown'> {
  const path = legacyPathOf(href.split(/[?#]/)[0])
  const module = moduleOfPath(path) ?? undefined
  const project = /^\/projects\/([^/]+)/.exec(path)?.[1]
  if (project) return { module, project }
  const [, kind, id] = /^\/(runs|whiteboards)\/([^/]+)/.exec(path) ?? []
  if (!kind) return { module }
  const cached = queryClient.getQueryData<Owner>([kind, 'detail', id])
  const owner = cached?.whiteboard ?? cached
  if (owner?.projectId) return { module, project: owner.projectId }
  return owner?.organizationId && owner.organizationId === homeId ? { module } : { module, ownerUnknown: true }
}

/** The module a palette entry belongs to; slash commands follow their own. */
function paletteModule(id: string) {
  return id.startsWith('slash:') ? ownerOf(slashClaims, id.slice('slash:'.length)) : ownerOf(paletteClaims, id)
}
