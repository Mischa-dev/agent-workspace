import { here, legacyPathOf, spaceHref } from '../app/href'
import { Suspense, lazy, useState } from 'react'
import { useQuery } from '@tanstack/react-query'
import { Link, useNavigate, useParams } from 'react-router-dom'

import { can } from '../auth/can'
import { requestJson } from '../api/client'
import { opQuery } from '../api/ops'
import { toastError } from '../app/mutations'
import { useWorkspaceId } from '../app/workspace'
import { docHref, kindIcon } from '../docs/docsModel'
import { useProjectExperience, type Experience } from '../experience/layout'
import { useProjectConversationSidebar } from '../conversations/hooks'
import type { SidebarChannel, SidebarThread } from '../conversations/types'
import { inboxKeys, isExternalHref, normalizePage, useUpdateInbox, type InboxNotification } from '../inbox/api'
import { projectSettingsHref } from '../settings/paths'
import { useShellPage } from '../shell/shellStore'
import {
  Avatar,
  Banner,
  Button,
  ButtonLink,
  Dots,
  EmptyState,
  Icon,
  ListSkeleton,
  PageHeader,
  Row,
  RowList,
  Section,
  actorKind,
  countLabel,
  formatFullDate,
  formatRelative,
  formatRelativeShort,
  showToast,
} from '../ui'
import { useWorkItems } from '../work-items/hooks'
import { StatusIcon } from '../work-items/WorkItemIcons'
import { useProject, useProjects, useRestoreProject } from './hooks'
import { MoreLink } from './MoreLink'
import { Mark } from './HomeQueueList'
import { queueWords } from './homeQueue'
import './overview.css'
import { ProjectInitials } from './ProjectInitials'
import { ProjectPageError, ProjectPageLoading } from './ProjectPageStates'
import type { Project } from './types'
import { useRememberProjectLocation } from './useRememberProjectLocation'
import '../styles/pages.css'

// The project's whiteboards and the New channel dialog load in their own small chunks.
const ProjectWhiteboards = lazy(() => import('./ProjectWhiteboards'))
const ChannelCreator = lazy(() => import('../shell/ChannelCreator'))
const ProjectsInside = lazy(() => import('./ProjectsInside'))
const ProjectAgents = lazy(() => import('../agents/ProjectAgents'))
const ProjectStatus = lazy(() => import('../work-items/ProjectStatus'))

const LATEST_WORK = { limit: 6, sort: 'updated', includeDone: 'false' } as const
const LATEST_DOCS = 5
const SHOWN = 5

export function ProjectOverviewPage() {
  const { projectId = '' } = useParams()
  const project = useProject(projectId)
  const experience = useProjectExperience(projectId)
  const projects = useProjects()
  useRememberProjectLocation(
    projectId,
    { kind: 'project_overview' },
    project.isSuccess && !project.data.archivedAt && project.data.capabilities.navigationWrite,
    project.data?.navigation,
  )

  // While it loads, the shell finds the project from the address, so its sidebar stays put.
  useShellPage({ project: project.data })
  if (project.isPending) {
    return (
      <ProjectPageLoading />
    )
  }
  if (project.isError) {
    return (
      <ProjectPageError error={project.error} onRetry={() => void project.refetch()} />
    )
  }

  const base = spaceHref(project.data.id)
  const parentId = project.data.parentId
  const parent = parentId ? projects.data?.projects.find((candidate) => candidate.id === parentId) : undefined
  const canCreate = experience.shows('area.tasks') && can(project.data, 'tasks.create') && !project.data.archivedAt
  return (
    <>
      <div className="aw-page aw-page--overview">
        <PageHeader
          actions={
            project.data.archivedAt ? null : (
              <>
                {project.data.capabilities.manage ? (
                  <ButtonLink icon="settings" to={projectSettingsHref(project.data.id)} variant="ghost">
                    Project settings
                  </ButtonLink>
                ) : null}
                {canCreate ? (
                  <ButtonLink icon="plus" to={`${base}/tasks?create=task`} variant="primary">
                    New {experience.word('task')}
                  </ButtonLink>
                ) : null}
              </>
            )
          }
          mark={<ProjectInitials project={project.data} size={40} />}
          title={project.data.name}
        >
          {parent || experience.shows('tech.task_keys') ? (
            <>
              {experience.shows('tech.task_keys') ? project.data.key : null}
              {parent ? (
                <>
                  {experience.shows('tech.task_keys') ? ' · Inside ' : 'Inside '}
                  <Link to={spaceHref(parent.id)}>{parent.name}</Link>
                </>
              ) : null}
            </>
          ) : null}
        </PageHeader>
        {project.data.archivedAt && <ArchivedBanner project={project.data} />}
        {experience.shows('area.subprojects') ? (
          <Suspense fallback={null}>
            <ProjectsInside project={project.data} tasks={experience.shows('area.tasks')} />
          </Suspense>
        ) : null}
        <div className="aw-overview">
          <div className="aw-overview__column">
            <NeedsYouHere base={base} project={project.data} />
            {experience.shows('area.chat') ? <WorkingHere base={base} project={project.data} /> : null}
            {experience.shows('area.tasks') ? <LatestTasks base={base} canCreate={canCreate} experience={experience} projectId={project.data.id} /> : null}
          </div>
          <div className="aw-overview__column aw-overview__side">
            {experience.shows('area.tasks') && experience.shows('workspace.project_updates') ? (
              <Suspense fallback={null}>
                <ProjectStatus projectId={project.data.id} projectName={project.data.name} />
              </Suspense>
            ) : null}
            {experience.shows('area.chat') ? <Channels base={base} project={project.data} /> : null}
            {experience.shows('area.agents') ? (
              <Suspense fallback={null}>
                <ProjectAgents projectId={project.data.id} />
              </Suspense>
            ) : null}
            {experience.shows('workspace.latest_docs') && DOC_PARTS.some(experience.shows) ? <LatestDocs base={base} projectId={project.data.id} /> : null}
            {experience.shows('area.whiteboards') ? (
              <Suspense fallback={null}>
                <ProjectWhiteboards canEdit={can(project.data, 'whiteboards.edit') && !project.data.archivedAt} projectId={project.data.id} />
              </Suspense>
            ) : null}
          </div>
        </div>
      </div>
    </>
  )
}

const WAITING: SidebarThread['attention'][] = ['response_required', 'failed']

type ThreadInChannel = SidebarThread & { channelName: string }

function liveThreads(channels: SidebarChannel[]): ThreadInChannel[] {
  return channels.flatMap((channel) =>
    channel.threads.filter((thread) => !thread.archivedAt).map((thread) => ({ ...thread, channelName: channel.name })),
  )
}

/** The page a notification opens, without the message it points at. */
function pathOf(href: string) {
  return href.split(/[?#]/)[0]
}

/** This project's unread inbox items, under the inbox's key so reading one anywhere refreshes it. */
function useProjectUnread(projectId: string) {
  return useQuery({
    queryKey: inboxKeys.project(projectId),
    queryFn: async () => {
      const search = new URLSearchParams({ view: 'unread', category: 'all', projectId, limit: '20' })
      return normalizePage(await requestJson<unknown>(`/api/v1/inbox?${search}`))
    },
  })
}

/** Says an archived project is read-only, with a way back for whoever manages it. */
function ArchivedBanner({ project }: { project: Project }) {
  const restore = useRestoreProject()
  return (
    <Banner
      action={
        project.capabilities.manage ? (
          <Button
            busy={restore.isPending}
            icon="undo"
            onClick={() =>
              restore.mutate(
                { projectId: project.id, expectedVersion: project.version },
                {
                  onSuccess: () => showToast({ tone: 'success', title: `${project.name} is back` }),
                  onError: (error) => toastError(`${project.name} wasn’t restored`, error),
                },
              )
            }
            size="sm"
          >
            Restore
          </Button>
        ) : null
      }
      className="aw-page__banner"
      icon="archive"
      title="This project is archived."
    >
      You can read everything in it, but nothing new can be added.
    </Banner>
  )
}

/**
 * What needs you in this project, from the same places the header, the sidebar
 * count and the Inbox count: unread inbox items here, then threads waiting on
 * an answer that the inbox doesn't already list.
 */
function NeedsYouHere({ base, project }: { base: string; project: Project }) {
  const unread = useProjectUnread(project.id)
  const channelsOn = !project.modulesOff?.includes('channels')
  const sidebar = useProjectConversationSidebar(channelsOn ? project.id : '')
  const update = useUpdateInbox('unread', 'all')
  if (unread.isPending || (channelsOn && sidebar.isPending)) {
    return (
      <Section title="Needs you">
        <ListSkeleton label="Loading what needs you" rows={2} />
      </Section>
    )
  }
  const notifications = unread.data?.notifications ?? []
  const listed = new Set(notifications.map((item) => legacyPathOf(pathOf(item.href))))
  const waiting = liveThreads((sidebar.data?.channels ?? []).filter((channel) => !channel.archivedAt)).filter(
    (thread) => WAITING.includes(thread.attention) && !listed.has(legacyPathOf(`${base}/threads/${encodeURIComponent(thread.id)}`)),
  )
  const total = notifications.length + waiting.length
  const shownNotifications = notifications.slice(0, SHOWN)
  const shownThreads = waiting.slice(0, Math.max(0, SHOWN - shownNotifications.length))
  const hidden = total - shownNotifications.length - shownThreads.length
  const markRead = (item: InboxNotification) => {
    if (!item.read) update.mutate({ action: 'read', ids: [item.id] })
  }
  return (
    <Section actions={<MoreLink to={here('/inbox')}>Inbox</MoreLink>} id="overview-needs-you" title="Needs you">
      {unread.isError || sidebar.isError ? (
        <Banner
          onRetry={() => {
            if (unread.isError) void unread.refetch()
            if (sidebar.isError) void sidebar.refetch()
          }}
          tone="danger"
        >
          {unread.isError ? 'The inbox didn’t load.' : 'Conversations didn’t load.'}
        </Banner>
      ) : null}
      {total === 0 && !unread.isError && !sidebar.isError ? <p className="aw-quiet">Nothing here needs you.</p> : null}
      {shownNotifications.length + shownThreads.length > 0 ? (
        <RowList label="Needs you">
          {shownNotifications.map((item) => {
            const { title, detail } = queueWords(item, true)
            return (
              <Row
                className="aw-row--link"
                key={item.id}
                leading={<Mark item={item} />}
                meta={
                  <span title={formatFullDate(item.at)}>
                    {detail ? `${detail} · ` : ''}
                    {formatRelative(item.at)}
                  </span>
                }
                title={
                  isExternalHref(item.href) ? (
                    <a className="aw-row__link" href={item.href} onClick={() => markRead(item)} rel="noopener noreferrer" target="_blank">
                      {title}
                    </a>
                  ) : (
                    <Link className="aw-row__link" onClick={() => markRead(item)} to={item.href}>
                      {title}
                    </Link>
                  )
                }
              />
            )
          })}
          {shownThreads.map((thread) => (
            <ThreadRow base={base} key={thread.id} thread={thread} />
          ))}
        </RowList>
      ) : null}
      {/* Only the first page of the inbox is read here, so past it there is no number to give. */}
      {unread.data?.nextCursor || hidden > 0 ? (
        <p className="aw-overview__more">
          <Link to={here('/inbox')}>{unread.data?.nextCursor ? 'See the rest in your inbox' : `See ${hidden} more in your inbox`}</Link>
        </p>
      ) : null}
    </Section>
  )
}

/** Every channel reads the same way: anything new first, then how many threads it has. */
function channelMeta(channel: SidebarChannel) {
  const count = channel.threads.filter((thread) => !thread.archivedAt).length
  const threads = count ? (channel.hasMoreThreads ? `${count}+ threads` : countLabel(count, 'thread')) : null
  return [channel.unread ? 'New messages' : null, threads].filter(Boolean).join(' · ') || null
}

/** The threads where somebody is at work in this project now. */
function WorkingHere({ base, project }: { base: string; project: Project }) {
  const sidebar = useProjectConversationSidebar(project.modulesOff?.includes('channels') ? '' : project.id)
  const working = liveThreads((sidebar.data?.channels ?? []).filter((channel) => !channel.archivedAt)).filter((thread) => thread.attention === 'active')
  if (!working.length) return null
  return (
    <Section title="Working now">
      <RowList label="Threads with work running">
        {working.map((thread) => (
          <ThreadRow base={base} key={thread.id} thread={thread} />
        ))}
      </RowList>
    </Section>
  )
}

function Channels({ base, project }: { base: string; project: Project }) {
  const sidebar = useProjectConversationSidebar(project.modulesOff?.includes('channels') ? '' : project.id)
  const navigate = useNavigate()
  const [creating, setCreating] = useState(false)
  const canCreate = Boolean(sidebar.data?.capabilities.createChannel) && !project.archivedAt
  const channels = (sidebar.data?.channels ?? []).filter((channel) => !channel.archivedAt)
  return (
    <>
      <Section
        actions={
          canCreate && channels.length > 0 ? (
            <Button icon="plus" onClick={() => setCreating(true)} size="sm" variant="ghost">
              New channel
            </Button>
          ) : null
        }
        title="Channels"
      >
        {sidebar.isPending ? <ListSkeleton label="Loading channels" rows={3} /> : null}
        {sidebar.isError ? (
          <Banner onRetry={() => void sidebar.refetch()} tone="danger">
            Channels didn’t load.
          </Banner>
        ) : null}
        {sidebar.isSuccess && channels.length === 0 ? (
          <EmptyState
            action={
              canCreate ? (
                <Button icon="plus" onClick={() => setCreating(true)}>
                  New channel
                </Button>
              ) : null
            }
            icon="hash"
            title="No channels yet"
          >
            Channels are where this project’s conversations happen.
          </EmptyState>
        ) : null}
        {channels.length > 0 ? (
          <ul className="aw-overview__lines">
            {channels.map((channel) => (
              <li key={channel.id}>
                <Link className={channel.unread ? 'is-unread' : undefined} to={`${base}/chat/${encodeURIComponent(channel.id)}`}>
                  <Icon name={channel.private ? 'lock' : 'hash'} size={16} />
                  <span>{channel.name}</span>
                  <small>{channelMeta(channel)}</small>
                </Link>
              </li>
            ))}
          </ul>
        ) : null}
      </Section>
      {creating ? (
        <Suspense fallback={null}>
          <ChannelCreator onClose={() => setCreating(false)} onCreated={(to) => navigate(to)} open projectId={project.id} />
        </Suspense>
      ) : null}
    </>
  )
}

function ThreadRow({ base, thread }: { base: string; thread: ThreadInChannel }) {
  return (
    <Row
      actions={<Icon className="aw-row__chev" name="chevron-right" />}
      className="aw-row--link"
      leading={
        <span className={`aw-row__tile aw-row__tile--${thread.attention}`}>
          {thread.attention === 'active' ? (
            <Dots />
          ) : (
            <Icon name={thread.attention === 'failed' ? 'triangle-alert' : 'messages'} size={16} />
          )}
        </span>
      }
      meta={thread.attention === 'active' ? `#${thread.channelName}` : `#${thread.channelName} · ${thread.attentionLabel}`}
      title={
        <Link className="aw-row__link" to={`${base}/threads/${encodeURIComponent(thread.id)}`}>
          {thread.name}
        </Link>
      }
    />
  )
}

/** Where a project's documents show; with none of them, neither do the latest. */
const DOC_PARTS = ['area.docs', 'area.pages', 'area.sheets', 'area.whiteboards', 'area.collections', 'area.dashboards'] as const

/** The documents changed last in this project. */
function LatestDocs({ base, projectId }: { base: string; projectId: string }) {
  const workspaceId = useWorkspaceId() ?? undefined
  const recent = useQuery({ ...opQuery('doc_recent_list', { limit: LATEST_DOCS, spaceId: projectId }, { workspaceId }), staleTime: 30_000 })
  const docs = recent.data?.docs ?? []
  if (!docs.length) return null
  return (
    <Section actions={<MoreLink to={`${base}/docs`}>All docs</MoreLink>} title="Latest docs">
      <ul className="aw-overview__lines">
        {docs.map((doc) => (
          <li key={doc.id}>
            <Link to={docHref(doc.spaceId, doc) ?? `${base}/docs`}>
              <Icon name={kindIcon(doc.kind)} size={16} />
              <span>{doc.title}</span>
              <small title={formatFullDate(doc.updatedAt)}>{formatRelativeShort(doc.updatedAt)}</small>
            </Link>
          </li>
        ))}
      </ul>
    </Section>
  )
}

function LatestTasks({ base, canCreate, experience, projectId }: { base: string; canCreate: boolean; experience: Experience; projectId: string }) {
  const work = useWorkItems(projectId, LATEST_WORK)
  const many = experience.word('task', 'many')
  return (
    <Section actions={<MoreLink to={`${base}/tasks`}>{`All ${many}`}</MoreLink>} title={`Latest ${many}`}>
      {work.isPending && <ListSkeleton label={`Loading ${many}`} rows={3} />}
      {work.isError && (
        <Banner onRetry={() => void work.refetch()} tone="danger">
          {experience.label('task', 'many')} didn’t load.
        </Banner>
      )}
      {work.isSuccess && !work.data.items.length && (
        <EmptyState
          action={
            canCreate ? (
              <ButtonLink icon="plus" to={`${base}/tasks?create=task`} variant="primary">
                New {experience.word('task')}
              </ButtonLink>
            ) : null
          }
          icon="work"
          title={`No open ${many}`}
        >
          Track what needs doing here, then hand it to a person or an agent.
        </EmptyState>
      )}
      {work.isSuccess && work.data.items.length > 0 && (
        <RowList label={`Latest ${many}`}>
          {work.data.items.map((item) => (
            <Row
              actions={
                item.assignee ? (
                  <Avatar kind={actorKind(item.assignee.kind)} name={item.assignee.displayName} seed={item.assignee.actorId} size={20} />
                ) : null
              }
              className="aw-row--link"
              key={item.id}
              leading={<StatusIcon category={item.status.semanticCategory} label={item.status.name} />}
              meta={experience.shows('tech.task_keys') ? `${item.key} · ${item.status.name}` : item.status.name}
              title={
                <Link className="aw-row__link" to={`${base}/tasks/${encodeURIComponent(item.id)}`}>
                  {item.title}
                </Link>
              }
            />
          ))}
        </RowList>
      )}
    </Section>
  )
}
