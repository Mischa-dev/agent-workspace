import { Suspense, lazy, useCallback, useMemo, useRef, useState } from 'react'
import { useQuery, useQueryClient } from '@tanstack/react-query'
import { Navigate, useNavigate, useParams } from 'react-router-dom'

import { AlertsOffer } from '../alerts/AlertsOffer'
import { waitingOn } from '../alerts/whenToOffer'
import { isApiError } from '../api/errors'
import { callOp } from '../api/ops'
import { toastError } from '../app/mutations'
import { queryKeys } from '../api/queryKeys'
import { useAuthenticatedSession } from '../auth/session'
import { useProjectExperience } from '../experience/layout'
import { ProjectPageError, ProjectPageLoading } from '../projects/ProjectPageStates'
import { useProject } from '../projects/hooks'
import { useRememberProjectLocation } from '../projects/useRememberProjectLocation'
import { useShellPage } from '../shell/shellStore'
import { Banner, Button, ConversationIntro, DocumentSkeleton, ErrorState, IconButton, MessageSkeleton, showToast } from '../ui'
import { searchWorkItemReferences } from '../work-items/api'
import { useTimeToShow } from '../telemetry/useTimeToShow'
import { getConversationTimeline, retryReplyRequest, searchMentionableActors, stopAllReplies, stopReplyRequest } from './api'
import { useArchiveConversation, useRestoreConversation } from './useArchiveConversation'
import { useAgentTalk } from './useAgentTalk'
import { useAutoMarkSeen } from './useAutoMarkSeen'
import { ChannelDetails } from './ChannelDetails'
import type { ChannelDetailsTab } from './channelDetailsTabs'
import { ChannelMembers } from './ChannelMembers'
import { AgentsHereDialog } from './AgentsHereDialog'
import { MemoryDialog } from './MemoryDialog'
import { useChannelTabs } from './ChannelTabs'
import { ChannelTopicDialog } from './ChannelTopicDialog'
import { ConversationHeader } from './ConversationHeader'
import { useProjectConversationSidebar } from './hooks'
import { useConversationPanel } from './useConversationPanel'
import { useConversationTimeline } from './useConversationTimeline'
import { HeardBy } from './ReplyStatus'
import { PinnedBar } from '../memory/ConversationMemory'
import { useConversationTools } from '../later/useConversationTools'
import { useSidebarPlacement } from './useSidebarPlacement'
import { useMessageActions } from './MessageActions'
import { useReplyTarget } from './replyTarget'
import { StructuredComposer } from './StructuredComposer'
import { WakeChainNotice } from './wakes/WakeChainNotice'
import { AgentsAtWork } from './AgentsAtWork'
import { ThreadBoard } from './threadBoard'
import { ThreadChip } from './ThreadChip'
import { threadChipFacts } from './threadChipModel'
import { useThreads } from './threadModel'
import { ThreadDialog } from './ThreadDialog'
import { ThreadPanel } from '../threads/ThreadPanel'
import { usePageTitle } from '../shell/documentTitleModel'
import { uploadFile } from '../files/api'
import { ConversationTimeline, OlderMessagesButton, PendingMessages, TimelineEntries, TypingNow, type TimelinePlace } from './Timeline'
import type { ConversationTimelineEntry, SidebarThread } from './types'
import { useFirstUnread } from './useFirstUnread'
import { useLiveOlderEntries } from './useLiveOlderEntries'
import { useMessageSender } from './useMessageSender'
import { spaceHref } from '../app/href'

const PlanThis = lazy(() => import('../projects/PlanThis').then((module) => ({ default: module.PlanThis })))
const PageInChannel = lazy(() => import('../memory/MemoryPages').then((module) => ({ default: module.PageInChannel })))

const NO_ENTRIES: ConversationTimelineEntry[] = []

type ThreadOrigin = { messageId: string; text: string; author: string }

export function ChannelPage() {
  const session = useAuthenticatedSession()
  const viewer = { actorId: session.user.actorId, displayName: session.user.displayName }
  const { projectId = '', channelId = '' } = useParams()
  const { contextHistory, searchParams, setSearchParams, showPanel } = useConversationPanel()
  const includeArchived = searchParams.get('includeArchived') === 'true'
  const boardOpen = searchParams.get('threads') === 'all'
  // The details panel (C2.8) on one of its tabs; ?members=1 is the older address for its Members tab.
  const detailsParam = (searchParams.get('details') ?? (searchParams.get('members') === '1' ? 'members' : null)) as ChannelDetailsTab | null
  const openThreadId = searchParams.get('thread')
  // A page tab (C1.26) shown in place of the messages.
  const tabParam = searchParams.get('tab')
  const readingPlace = useRef<TimelinePlace | null>(null)
  const selectTab = (pageId: string | null) => {
    if (pageId === tabParam) return
    const next = new URLSearchParams(searchParams)
    next.delete('edit')
    if (pageId) next.set('tab', pageId)
    else next.delete('tab')
    setSearchParams(next)
  }
  const setBoardOpen = (open: boolean) => showPanel('threads', open ? 'all' : null)
  const setDetailsTab = (tab: ChannelDetailsTab | null) => showPanel('details', tab)
  const openThread = (threadId: string | null) => showPanel('thread', threadId)
  const threadStatuses = useThreads(projectId, channelId)
  const navigate = useNavigate()
  const queryClient = useQueryClient()
  const project = useProject(projectId)
  const timeline = useConversationTimeline(projectId, channelId, includeArchived)
  useTimeToShow('conversation_get', channelId, Boolean(timeline.data))
  const linkedThreadSidebar = useProjectConversationSidebar(projectId, channelId, { expandedChannelId: channelId })
  // Kept per channel: the page stays mounted from one channel to the next.
  const [threadDialog, setThreadDialog] = useState<{ channelId: string; origin: ThreadOrigin | null } | null>(null)
  const startThread = (origin: ThreadOrigin | null) => setThreadDialog({ channelId, origin })
  const page = timeline.data
  const validBoundary =
    page?.conversation.projectId === projectId && page.conversation.id === channelId && page.conversation.kind === 'channel'

  const older = useLiveOlderEntries({
    conversationId: channelId,
    newestEntries: validBoundary && page ? page.entries : NO_ENTRIES,
    newestCursor: validBoundary ? (page?.nextCursor ?? null) : null,
    loadPage: async (cursor) => {
      const result = await getConversationTimeline(channelId, cursor, 50, includeArchived)
      if (result.conversation.id !== channelId || result.conversation.projectId !== projectId || result.conversation.kind !== 'channel') {
        throw new Error('Older timeline page crossed its project boundary.')
      }
      return result
    },
  })
  const entries = older.entries
  const olderCursor = older.cursor
  const loadOlder = older.loadOlder

  const unread = useFirstUnread({
    conversationId: channelId,
    entries,
    fresh: timeline.isFetchedAfterMount,
    hasOlder: Boolean(olderCursor),
    page: validBoundary ? page : null,
    viewerId: viewer.actorId,
  })

  const statusByThread = useMemo(
    () => new Map((threadStatuses.data ?? []).map((thread) => [thread.id, thread])),
    [threadStatuses.data],
  )

  const linkedThreadsByMessage = useMemo(() => {
    const linked = new Map<string, SidebarThread[]>()
    const channel = linkedThreadSidebar.data?.channels.find((candidate) => candidate.id === channelId)
    for (const thread of channel?.threads ?? []) {
      if (!thread.originMessageId) continue
      linked.set(thread.originMessageId, [...(linked.get(thread.originMessageId) ?? []), thread])
    }
    return linked
  }, [channelId, linkedThreadSidebar.data])

  const refreshSidebar = useCallback(
    () => queryClient.invalidateQueries({ queryKey: queryKeys.conversationSidebarRoot(projectId) }),
    [projectId, queryClient],
  )
  useRememberProjectLocation(
    projectId,
    { kind: 'channel', conversationId: channelId },
    project.isSuccess &&
      project.data.capabilities.navigationWrite &&
      timeline.isSuccess &&
      validBoundary &&
      !page?.conversation.archivedAt,
    project.data?.navigation,
  )

  const name = validBoundary ? (page?.conversation.name ?? 'Channel') : 'Channel'
  usePageTitle(validBoundary ? `#${name}` : null)
  const archived = Boolean(page?.conversation.archivedAt)
  const isPrivate = Boolean(validBoundary && page?.conversation.private)
  const detailsShown = useProjectExperience(projectId).shows('channel.details')
  const channelExperience = useProjectExperience(projectId)
  const tabsShown = channelExperience.shows('channel.tabs') && channelExperience.shows('area.pages')
  const typingShown = channelExperience.shows('talk.typing')
  const pageTab = tabsShown && validBoundary ? tabParam : null
  useAutoMarkSeen(
    {
      conversationId: channelId,
      highestSequence: page?.highestSequence ?? 0,
      highestSeenSequence: page?.readState.highestSeenSequence ?? 0,
      // Only once the newest entry is on screen, and not while a page tab hides the messages.
      ready: Boolean(validBoundary && !pageTab && page?.capabilities.markSeen && entries.at(-1)?.sequence === page.highestSequence),
    },
    refreshSidebar,
  )
  // Without the details panel, a private channel still lists its members.
  const detailsTab = detailsParam && (detailsShown || (detailsParam === 'members' && isPrivate)) ? detailsParam : null
  const membersOpen = detailsTab === 'members' && isPrivate && !detailsShown
  const detailsOpen = detailsTab !== null && detailsShown
  const setMembersOpen = (open: boolean) => setDetailsTab(open ? 'members' : null)
  // Its topic, whether you're in it, and what you may change (C2.7).
  const details = useQuery({
    queryKey: queryKeys.channelDetails(projectId, channelId),
    queryFn: () => callOp('channel_get', { channelId }, { retries: 0 }),
    enabled: Boolean(validBoundary && channelId),
  })
  const browseShown = useProjectExperience(projectId).shows('channel.browse')
  // Starring it, or keeping it in a section you named (C2.9).
  const placement = useSidebarPlacement(validBoundary ? channelId : '', useProjectExperience(projectId).shows('talk.sidebar_sections'))
  const [topicOpen, setTopicOpen] = useState(false)
  const [agentsHereOpen, setAgentsHereOpen] = useState(false)
  const [memoryOpen, setMemoryOpen] = useState(false)
  const [joining, setJoining] = useState(false)
  const joinChannel = (join: boolean) => {
    setJoining(true)
    void callOp(join ? 'channel_join' : 'channel_leave', { channelId })
      .then(async () => {
        await Promise.all([
          queryClient.invalidateQueries({ queryKey: queryKeys.channelDetails(projectId, channelId) }),
          refreshSidebar(),
        ])
        showToast({ tone: 'success', title: join ? `Joined #${name}` : `Left #${name}` })
        if (!join && isPrivate) navigate(spaceHref(projectId))
      })
      .catch((reason: unknown) => toastError(join ? `You didn’t join #${name}` : `You didn’t leave #${name}`, reason))
      .finally(() => setJoining(false))
  }
  const topic = details.data?.topic ?? null
  const notJoined = Boolean(details.data && !details.data.joined && !details.data.archived && !isPrivate)
  const canPost = Boolean(validBoundary && page?.capabilities.sendMessage && !archived)
  // A layout without threads keeps the threads already here reachable but doesn't offer new ones.
  const threadsShown = useProjectExperience(projectId).shows('talk.threads')
  const agentsShown = useProjectExperience(projectId).shows('talk.agent_mentions')
  const memoryShown = useProjectExperience(projectId).shows('talk.channel_memory')
  const canStartThread = canPost && threadsShown
  // Nobody has said anything in this project's chat yet: an agent can help plan it.
  const unplanned =
    channelExperience.shows('talk.plan_with') &&
    canPost &&
    !isPrivate &&
    !page?.conversation.workingNotes &&
    project.data?.kind === 'project' &&
    validBoundary &&
    !olderCursor &&
    entries.every((entry) => !entry.message)
  const threadRoute = (threadId: string) => spaceHref(projectId, `/threads/${encodeURIComponent(threadId)}`)
  const searchActors = async (query: string) => (await searchMentionableActors(projectId, query)).actors
  const searchWorkItems = (query: string) => searchWorkItemReferences(projectId, query)

  const sender = useMessageSender({
    conversationId: channelId,
    kind: 'channel',
    onSent: () => void refreshSidebar(),
    queryKey: queryKeys.timeline(projectId, channelId, includeArchived),
  })

  const reply = useReplyTarget(channelId, projectId)
  const messageActions = useMessageActions({
    showsWakes: useProjectExperience(projectId).shows('talk.wake_chain'),
    projectId,
    onReply: reply.start,
    conversationId: channelId,
    viewerId: viewer.actorId,
    capabilities: validBoundary ? page?.capabilities : null,
    searchActors,
    searchWorkItems,
    taskProject: true,
    onReactionsChanged: older.patchReactions,
    onChanged: (entry) => {
      older.replaceEntry(entry)
      void timeline.refetch()
    },
    onMarkedUnread: (entry) => unread.markUnreadFrom(entry.sequence),
    primaryFor: (message) => {
      const threads = linkedThreadsByMessage.get(message.id) ?? []
      if (threads.length) {
        return <IconButton data-message-key="r" icon="messages" label="Open thread" shortcut="R" onClick={() => openThread(threads[0].id)} size="sm" />
      }
      if (!canStartThread) return null
      return (
        <IconButton
          data-message-key="r"
          icon="messages"
          label="Start a thread"
          shortcut="R"
          onClick={() => startThread({ messageId: message.id, text: message.plainText, author: message.author.displayName })}
          size="sm"
        />
      )
    },
  })

  const tools = useConversationTools({
    canPost,
    conversationId: channelId,
    kind: 'channel',
    latestMessageId: [...entries].reverse().find((entry) => entry.message)?.message?.id,
    projectId,
  })

  const agents = useAgentTalk({
    canPost,
    conversationId: channelId,
    entries,
    page: validBoundary ? page : null,
    refetch: timeline.refetch,
    send: sender.send,
    showsAnswers: channelExperience.shows('talk.live_answers'),
    showsModes: channelExperience.shows('talk.while_working'),
    showsSeen: channelExperience.shows('talk.seen_by'),
  })
  const archiveChannel = useArchiveConversation({
    conversationId: channelId,
    kind: 'channel',
    label: `#${name}`,
    leaveTo: spaceHref(projectId),
    projectId,
  })
  const restoreChannel = useRestoreConversation({ conversationId: channelId, kind: 'channel', label: `#${name}`, projectId })
  const channelTabs = useChannelTabs({
    enabled: Boolean(validBoundary && tabsShown), canAdd: canPost, channelId, channelName: name,
    onSelect: selectTab, projectId, selected: pageTab,
  })
  const canArchive = Boolean(validBoundary && page?.capabilities.archive)
  const canRestore = Boolean(validBoundary && page?.capabilities.restore)
  const restore = () => {
    if (page && !restoreChannel.isPending) restoreChannel.mutate(page.conversation.version)
  }

  // Until the page can draw, the shell keeps the space the address names.
  useShellPage(
    project.data
      ? {
          context: openThreadId && validBoundary ? (
              <ThreadPanel
                fullPageHref={threadRoute(openThreadId)}
                key={openThreadId}
                onClose={() => openThread(null)}
                parentId={channelId}
                parentName={`#${name}`}
                projectId={projectId}
                searchActors={searchActors}
                searchWorkItems={searchWorkItems}
                threadId={openThreadId}
                viewer={viewer}
              />
            ) : detailsOpen && detailsTab && validBoundary ? (
              <ChannelDetails
                canEditTopic={Boolean(details.data?.canEdit)}
                channelId={channelId}
                isPrivate={isPrivate}
                name={name}
                onClose={() => setDetailsTab(null)}
                onEditTopic={() => setTopicOpen(true)}
                onLeft={() => navigate(spaceHref(projectId))}
                onTab={setDetailsTab}
                projectId={projectId}
                tab={detailsTab}
                topic={topic}
                viewerId={viewer.actorId}
              />
            ) : membersOpen ? (
              <ChannelMembers
                channelId={channelId}
                onClose={() => setMembersOpen(false)}
                onLeft={() => navigate(spaceHref(projectId))}
                projectId={projectId}
                viewerId={viewer.actorId}
              />
            ) : boardOpen ? (
              <ThreadBoard
                conversationId={channelId}
                onClose={() => setBoardOpen(false)}
                onOpen={(thread) => openThread(thread.id)}
                onStart={canStartThread ? () => startThread(null) : undefined}
                projectId={projectId}
              />
            ) : undefined,
          contextKey: openThreadId ?? (detailsOpen ? 'details' : membersOpen ? 'members' : boardOpen ? 'threads' : undefined),
          contextHistory,
          mainClassName: 'aw-main--conversation',
          onContextDismiss: () =>
            openThreadId ? openThread(null) : detailsOpen || membersOpen ? setDetailsTab(null) : setBoardOpen(false),
          project: project.data,
          selectedChannelId: validBoundary ? channelId : undefined,
        }
      : {},
  )
  if (isApiError(timeline.error) && timeline.error.status === 404) {
    return <Navigate replace to={spaceHref(projectId)} />
  }
  if (timeline.isSuccess && !validBoundary) {
    return <Navigate replace to={spaceHref(projectId)} />
  }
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

  const dialog = threadDialog?.channelId === channelId ? threadDialog : null

  return (
    <>
      <ConversationHeader
        actions={
          <>
            {isPrivate ? (
              <IconButton
                icon="users"
                label={detailsTab === 'members' ? 'Hide members' : 'Members'}
                onClick={() => setMembersOpen(detailsTab !== 'members')}
                pressed={detailsTab === 'members'}
                side="bottom"
              />
            ) : null}
            {detailsShown ? (
              <IconButton
                icon="info"
                label={detailsOpen ? 'Hide details' : 'Details'}
                onClick={() => setDetailsTab(detailsOpen ? null : 'about')}
                pressed={detailsOpen && detailsTab !== 'members'}
                side="bottom"
              />
            ) : null}
            {threadsShown || boardOpen ? (
              <IconButton
                icon="list"
                label={boardOpen ? 'Hide threads' : 'Threads'}
                onClick={() => setBoardOpen(!boardOpen)}
                pressed={boardOpen}
                side="bottom"
              />
            ) : null}
            {canStartThread ? <IconButton icon="messages" label="Start a thread" onClick={() => startThread(null)} side="bottom" /> : null}
          </>
        }
        icon={isPrivate ? 'lock' : 'hash'}
        menu={[
          ...(canStartThread ? [{ label: 'Start a thread', icon: 'messages' as const, onSelect: () => startThread(null) }] : []),
          ...channelTabs.firstPage,
          ...(details.data?.canEdit ? [{ label: 'Topic and settings', icon: 'pencil' as const, onSelect: () => setTopicOpen(true) }] : []),
          ...(browseShown && details.data?.joined ? [{ label: 'Leave channel', icon: 'arrow-left' as const, onSelect: () => joinChannel(false) }] : []),
          ...(memoryShown && validBoundary ? [{ label: 'Memory…', icon: 'pencil' as const, onSelect: () => setMemoryOpen(true) }] : []),
          ...(agentsShown && validBoundary ? [{ label: 'What agents hear…', icon: 'users' as const, onSelect: () => setAgentsHereOpen(true) }] : []),
          ...placement.menu,
          ...tools.levelMenu,
          { separator: true as const },
          {
            label: 'Archived conversations',
            icon: 'archive' as const,
            onSelect: () => navigate(spaceHref(projectId, `/conversations/archived`)),
          },
          ...(canRestore ? [{ label: 'Restore channel', icon: 'undo' as const, onSelect: restore }] : []),
          ...(canArchive && !archived && page
            ? [
                { separator: true as const },
                // Archiving can be undone (from the toast, or Restore later), so it happens at once.
                { label: 'Archive channel', icon: 'archive' as const, danger: true, onSelect: () => archiveChannel.mutate(page.conversation.version) },
              ]
            : []),
        ]}
        subtitle={topic ?? undefined}
        tag={tools.levelMark}
        title={name}
      />
      {placement.dialog}
      {agentsHereOpen ? <AgentsHereDialog conversationId={channelId} onClose={() => setAgentsHereOpen(false)} open /> : null}
      {memoryOpen ? <MemoryDialog conversationId={channelId} onClose={() => setMemoryOpen(false)} open /> : null}
      {topicOpen && details.data ? (
        <ChannelTopicDialog
          autoJoin={details.data.autoJoin}
          canManage={details.data.canManage}
          channelId={channelId}
          isPrivate={isPrivate}
          onClose={() => setTopicOpen(false)}
          open
          projectId={projectId}
          topic={topic ?? ''}
          workingNotes={Boolean(details.data.workingNotes)}
          version={details.data.version}
        />
      ) : null}
      {notJoined && browseShown ? (
        <Banner
          action={
            <Button busy={joining} onClick={() => joinChannel(true)} size="sm" variant="primary">
              Join channel
            </Button>
          }
          title={`You’re not in #${name}.`}
        >
          Join it to keep it in your sidebar. You can read and post here either way.
        </Banner>
      ) : null}
      {tools.banner}
      {channelTabs.strip}
      {validBoundary && !pageTab ? <PinnedBar canEdit={canPost} conversationId={channelId} projectId={projectId} /> : null}
      {pageTab && project.data ? (
        <section aria-label="Channel page" className="aw-channelpage" key={pageTab} tabIndex={0}>
          <div className="aw-page aw-page--reading">
            <Suspense fallback={<DocumentSkeleton label="Loading page" />}>
              <PageInChannel pageId={pageTab} project={project.data} />
            </Suspense>
          </div>
        </section>
      ) : (
        <>

      <ConversationTimeline
        busy={timeline.isPending || older.loading}
        hasOlder={Boolean(olderCursor)}
        key={channelId}
        label={`Messages in ${name}`}
        olderKey={older.olderCount}
        onLoadOlder={() => void loadOlder()}
        place={readingPlace}
        referenceLayout={tools.experience}
        revision={`${page?.highestSequence ?? 0}:${sender.pending.length}:${agents.liveKey}`}
        stickKey={sender.sent}
        taskJumpLabel={tools.taskJumpLabel}
        unread={unread.unread}
      >
        {olderCursor ? <OlderMessagesButton busy={older.loading} onClick={() => void loadOlder()} /> : null}
        {older.error ? (
          <Banner onRetry={() => void loadOlder()} title="Earlier messages didn’t load." tone="danger">
            {older.error}
          </Banner>
        ) : null}
        {timeline.isPending ? <MessageSkeleton /> : null}
        {timeline.isError ? <ErrorState error={timeline.error} onRetry={() => void timeline.refetch()} title="This channel didn’t load" /> : null}
        {validBoundary && !olderCursor ? (
          <ConversationIntro
            actions={
              canStartThread || unplanned ? (
                <>
                  {unplanned ? (
                    <Suspense fallback={null}>
                      <PlanThis projectId={projectId} />
                    </Suspense>
                  ) : null}
                  {canStartThread ? (
                    <Button icon="messages" onClick={() => startThread(null)} size="sm">
                      Start a thread
                    </Button>
                  ) : null}
                </>
              ) : undefined
            }
          >
            {archived
              ? null
              : page?.conversation.workingNotes
                ? 'This channel keeps working notes. Only @mentions mark it unread or send notifications.'
                : isPrivate
                ? 'Only members can find and read this private channel.'
                : `Everyone in ${project.data.name} can read and post here.`}
          </ConversationIntro>
        ) : null}
        <TimelineEntries
          conversationId={channelId}
          entries={entries}
          foldNotes={!page?.conversation.workingNotes}
          foldWork={channelExperience.shows('talk.agent_work')}
          firstUnreadSequence={unread.firstUnreadSequence}
          notes={agents.notes}
          renderExtras={(entry) => {
            const threads = entry.message ? (linkedThreadsByMessage.get(entry.message.id) ?? []) : []
            const requests = entry.message && !entry.message.removed ? (agents.requestsByMessage.get(entry.message.id) ?? []) : []
            const heard = agents.seen && agents.seen.messageId === entry.message?.id ? agents.seen.agents : []
            return [
              requests.length || heard.length ? (
                <HeardBy
                  conversationId={channelId}
                  heard={heard}
                  key="replies"
                  onRetry={(requestId) => retryReplyRequest(requestId).then(() => timeline.refetch())}
                  onStop={page?.capabilities.sendMessage ? (requestId) => stopReplyRequest(requestId).then(() => timeline.refetch()) : undefined}
                  requests={requests}
                />
              ) : null,
              ...threads.map((thread) => {
                const facts = threadChipFacts(statusByThread.get(thread.id), thread)
                return facts ? (
                  <ThreadChip
                    current={thread.id === openThreadId}
                    href={threadRoute(thread.id)}
                    key={thread.id}
                    onOpen={() => openThread(thread.id)}
                    thread={facts}
                  />
                ) : null
              }),
            ]
          }}
          onOpenHistory={messageActions.openHistory}
          renderEditor={messageActions.editorFor}
          renderReactions={messageActions.reactionsFor}
          renderToolbar={messageActions.toolbarFor}
          viewerId={viewer.actorId}
        />
        <PendingMessages entries={entries} items={sender.pending} viewer={viewer} />
        {agents.live}
        {typingShown ? <TypingNow conversationId={channelId} entries={entries} viewerId={viewer.actorId} /> : null}
        <AgentsAtWork onStopAll={page?.capabilities.sendMessage ? () => stopAllReplies(channelId).then(() => timeline.refetch()) : undefined} requests={page?.replyRequests ?? []} />
      </ConversationTimeline>
      <WakeChainNotice conversationId={channelId} entries={entries} experience={tools.experience} />
      <AlertsOffer key={`alerts:${channelId}`} waitingFor={waitingOn(page?.replyRequests ?? [], entries, viewer.actorId)} />

      {canPost ? (
        <StructuredComposer
          autoFocus={searchParams.get('compose') === '1'}
          draftKey={channelId}
          focusOnOpen={!openThreadId}
          label={`Message #${name}`}
          outbox={{
            kind: 'message',
            conversationId: channelId,
            conversationKind: 'channel',
            href: spaceHref(projectId, `/channels/${encodeURIComponent(channelId)}`),
          }}
          onEditLast={() => messageActions.editLast(entries)}
          onReplyChange={reply.set}
          onSubmit={agents.submit}
          modes={agents.modes}
          whileWorking={agents.whileWorking}
          replyTo={reply.target}
          placeholder={`Message #${name}`}
          searchActors={searchActors}
          searchWorkItems={searchWorkItems}
          spaceId={projectId}
          attachLinks
          upload={uploadFile({ kind: 'conversation', conversationId: channelId })}
          {...tools.composer}
        />
      ) : validBoundary && archived ? (
        <StructuredComposer
          disabledReason={
            <>
              This channel is archived. You can read it, but no one can post.
              {canRestore ? (
                <Button busy={restoreChannel.isPending} icon="undo" onClick={restore} size="sm">
                  Restore channel
                </Button>
              ) : null}
            </>
          }
          onSubmit={async () => undefined}
          searchActors={async () => []}
        />
      ) : null}
        </>
      )}

      {dialog ? (
        <ThreadDialog
          channelId={channelId}
          onClose={() => setThreadDialog(null)}
          onCreated={(threadId) => {
            void refreshSidebar()
            openThread(threadId)
          }}
          open
          origin={dialog.origin}
        />
      ) : null}
      {messageActions.dialogs}
    </>
  )
}
