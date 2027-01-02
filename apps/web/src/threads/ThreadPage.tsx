import {
  useCallback,
  useMemo,
  useState,
} from 'react'
import { useQueryClient } from '@tanstack/react-query'
import {
  Link,
  Navigate,
  useNavigate,
  useParams,
  useSearchParams,
} from 'react-router-dom'

import { AlertsOffer } from '../alerts/AlertsOffer'
import { waitingOn } from '../alerts/whenToOffer'
import { requestJson } from '../api/client'
import { isApiError } from '../api/errors'
import { queryKeys } from '../api/queryKeys'
import { CatchUpButton } from '../ai/CatchUpButton'
import { useAuthenticatedSession } from '../auth/session'
import { useProjectExperience } from '../experience/layout'
import { useProject } from '../projects/hooks'
import {
  ProjectPageError,
  ProjectPageLoading,
} from '../projects/ProjectPageStates'
import { useRememberProjectLocation } from '../projects/useRememberProjectLocation'
import { useShellPage } from '../shell/shellStore'
import { StructuredComposer } from '../conversations/StructuredComposer'
import { ConversationHeader } from '../conversations/ConversationHeader'
import { ThreadStatusButton, ThreadStatusDialog } from '../conversations/threadBoard'
import { useProjectConversationSidebar } from '../conversations/hooks'
import { useMessageActions } from '../conversations/MessageActions'
import { useReplyTarget } from '../conversations/replyTarget'
import { OriginMessage } from '../conversations/OriginMessage'
import { useConversationTools } from '../later/useConversationTools'
import { PinnedBar } from '../memory/ConversationMemory'
import { LazyMakePageDialog } from '../memory/LazyMakePageDialog'
import { WakeChainNotice } from '../conversations/wakes/WakeChainNotice'
import { HeardBy, ReplyStatusList } from '../conversations/ReplyStatus'
import { answeringHere, currentReplyRequests } from '../conversations/replyStatusModel'
import {
  ConversationTimeline,
  OlderMessagesButton,
  PendingMessages,
  TypingNow,
  StreamingMessageRow,
  TimelineEntries,
} from '../conversations/Timeline'
import { useAgentTalk } from '../conversations/useAgentTalk'
import { useAutoMarkSeen } from '../conversations/useAutoMarkSeen'
import { useArchiveConversation, useRestoreConversation } from '../conversations/useArchiveConversation'
import { useFirstUnread } from '../conversations/useFirstUnread'
import { useMessageSender } from '../conversations/useMessageSender'
import { SessionLinks } from '../launch/SessionLinks'
import { useLiveOlderEntries } from '../conversations/useLiveOlderEntries'
import { usePageTitle } from '../shell/documentTitleModel'
import { retryReplyRequest, searchMentionableActors, stopReplyRequest } from '../conversations/api'
import type { ConversationMessage, ConversationTimelineEntry } from '../conversations/types'
import { useConversationRealtime } from '../realtime/realtimeContext'
import { useSetWorkItemThreadLink } from '../work-items/hooks'
import { searchWorkItemReferences } from '../work-items/api'
import { uploadFile } from '../files/api'
import { Banner, Button, ConversationIntro, ErrorState, IconButton, MessageSkeleton, SegmentedControl } from '../ui'
import { ApprovalCard, RunBadge, RunCard, ThreadDetails } from './ThreadPresentation'
import { ThreadTasks } from './ThreadTasks'
import { RunCardActions, RunCardNotes, RunComposer } from './ThreadRunControls'
import { runAgent, runAgentName } from './runAgent'
import { normalizeTimeline, pendingRunRequest, useThread } from './threadTimeline'
import { useThreadRunActions } from './useThreadRunActions'
import '../styles/conversation.css'
import { spaceHref } from '../app/href'

const NO_ENTRIES: ConversationTimelineEntry[] = []

export function ThreadPage() {
  const session = useAuthenticatedSession()
  const { projectId = '', threadId = '' } = useParams()
  const [searchParams] = useSearchParams()
  const includeArchived = searchParams.get('includeArchived') === 'true'
  const navigate = useNavigate()
  const queryClient = useQueryClient()
  const project = useProject(projectId)
  const thread = useThread(projectId, threadId, includeArchived)
  const developerDetail = useProjectExperience(projectId).shows('tech.ids')
  const typingShown = useProjectExperience(projectId).shows('talk.typing')
  const workFolded = useProjectExperience(projectId).shows('talk.agent_work')
  const answersShown = useProjectExperience(projectId).shows('talk.live_answers')
  const workItemLink = useSetWorkItemThreadLink()
  const realtime = useConversationRealtime(threadId)
  const timeline = thread.timeline.data
  const verifiedTimeline = thread.routeMatches ? timeline : undefined
  usePageTitle(verifiedTimeline?.conversation.name ?? null)
  const activeRun = verifiedTimeline?.activeRun ?? null
  const latestTerminalRun = verifiedTimeline?.latestTerminalRun ?? null
  const viewer = { actorId: session.user.actorId, displayName: session.user.displayName }
  // Kept per thread: the page stays mounted from one thread to the next.
  const [detailsFor, setDetailsFor] = useState<string | null>(null)
  const detailsOpen = detailsFor === threadId
  const setDetailsOpen = (open: boolean) => setDetailsFor(open ? threadId : null)
  const [statusFor, setStatusFor] = useState<string | null>(null)
  const [makingFor, setMakingFor] = useState<string | null>(null)
  const [modeFor, setModeFor] = useState<{ threadId: string; mode: 'message' | 'run' }>({ threadId, mode: 'message' })
  const composerMode = modeFor.threadId === threadId ? modeFor.mode : 'message'
  const setComposerMode = (mode: 'message' | 'run') => setModeFor({ threadId, mode })
  const parentSidebar = useProjectConversationSidebar(projectId, verifiedTimeline?.conversation.parentChannelId ?? '')
  useRememberProjectLocation(
    projectId,
    { kind: 'thread', conversationId: threadId },
    project.isSuccess &&
      project.data.capabilities.navigationWrite &&
      thread.timeline.isSuccess &&
      thread.routeMatches &&
      !includeArchived &&
      !verifiedTimeline?.conversation.archivedAt,
    project.data?.navigation,
  )

  const pendingApproval = pendingRunRequest(verifiedTimeline?.requests)
  const older = useLiveOlderEntries({
    conversationId: threadId,
    newestEntries: verifiedTimeline?.entries ?? NO_ENTRIES,
    newestCursor: verifiedTimeline?.nextCursor ?? null,
    loadPage: async (cursor) => {
      const parameters = new URLSearchParams({ limit: '50', cursor })
      if (includeArchived) parameters.set('includeArchived', 'true')
      const result = normalizeTimeline(
        await requestJson<unknown>(
          `/api/v1/conversations/${encodeURIComponent(threadId)}/timeline?${parameters}`,
        ),
      )
      if (
        result.conversation.id !== threadId ||
        result.conversation.projectId !== projectId ||
        result.conversation.kind !== 'thread'
      ) {
        throw new Error('Older timeline page crossed its project boundary.')
      }
      return result
    },
  })
  const entries = older.entries
  // Agents at work here. A channel tag answered in this thread is about the
  // channel message it started from, so it shows under the thread's messages.
  const replyRequests = verifiedTimeline?.replyRequests
  const trailingRequests = useMemo(() => {
    const shown = new Set(entries.flatMap((entry) => (entry.message ? [entry.message.id] : [])))
    // One being answered here has a row of its own.
    return currentReplyRequests(replyRequests ?? []).filter(
      (request) => !shown.has(request.messageId) && !(answersShown && answeringHere(request, threadId)),
    )
  }, [answersShown, entries, replyRequests, threadId])
  const retryAgent = (requestId: string) => retryReplyRequest(requestId).then(() => thread.timeline.refetch())
  const stopAgent = verifiedTimeline?.capabilities.sendMessage
    ? (requestId: string) => stopReplyRequest(requestId).then(() => thread.timeline.refetch())
    : undefined
  const olderCursor = older.cursor
  const unread = useFirstUnread({
    conversationId: threadId,
    entries,
    fresh: thread.timeline.isFetchedAfterMount,
    hasOlder: Boolean(olderCursor),
    page: verifiedTimeline,
    viewerId: viewer.actorId,
  })

  const onSeen = useCallback(
    () =>
      queryClient.invalidateQueries({
        queryKey: queryKeys.conversationSidebarRoot(projectId),
      }),
    [projectId, queryClient],
  )
  useAutoMarkSeen(
    {
      conversationId: threadId,
      highestSequence: verifiedTimeline?.highestSequence ?? 0,
      highestSeenSequence: verifiedTimeline?.readState.highestSeenSequence ?? 0,
      // Only once the newest entry is on screen.
      ready: Boolean(
        verifiedTimeline?.capabilities.markSeen &&
          entries.at(-1)?.sequence === verifiedTimeline.highestSequence,
      ),
    },
    onSeen,
  )

  const runActions = useThreadRunActions({ entries, includeArchived, projectId, threadId, timeline: verifiedTimeline })
  const archiveThread = useArchiveConversation({
    conversationId: threadId,
    kind: 'thread',
    label: `“${verifiedTimeline?.conversation.name ?? 'thread'}”`,
    leaveTo: verifiedTimeline?.conversation.parentChannelId
      ? spaceHref(projectId, `/channels/${encodeURIComponent(verifiedTimeline.conversation.parentChannelId)}`)
      : spaceHref(projectId),
    projectId,
  })
  const restoreThread = useRestoreConversation({
    conversationId: threadId,
    kind: 'thread',
    label: `“${verifiedTimeline?.conversation.name ?? 'thread'}”`,
    projectId,
  })

  const searchActors = async (query: string) => (await searchMentionableActors(projectId, query)).actors
  const searchWorkItems = (query: string) => searchWorkItemReferences(projectId, query)
  const reply = useReplyTarget(threadId, verifiedTimeline?.conversation.parentKind === 'channel' ? projectId : null)
  const startReply = reply.start
  const messageActions = useMessageActions({
    showsWakes: useProjectExperience(projectId).shows('talk.wake_chain'),
    projectId,
    // A reply is written in the message composer, so Reply switches to it
    // from the Run composer.
    onReply: startReply
      ? (message: ConversationMessage) => {
          setComposerMode('message')
          startReply(message)
        }
      : undefined,
    conversationId: threadId,
    viewerId: session.user.actorId,
    capabilities: verifiedTimeline?.capabilities,
    searchActors,
    searchWorkItems,
    taskProject: verifiedTimeline?.conversation.parentKind === 'channel',
    onReactionsChanged: older.patchReactions,
    onChanged: (entry) => {
      older.replaceEntry(entry)
      void thread.timeline.refetch()
    },
    onMarkedUnread: (entry) => unread.markUnreadFrom(entry.sequence),
  })

  const sender = useMessageSender({
    conversationId: threadId,
    kind: 'thread',
    onSent: () => void onSeen(),
    queryKey: queryKeys.timeline(projectId, threadId, includeArchived),
  })

  const tools = useConversationTools({
    canPost: Boolean(verifiedTimeline?.capabilities.sendMessage && !verifiedTimeline.conversation.archivedAt),
    conversationId: threadId,
    kind: 'thread',
    latestMessageId: [...entries].reverse().find((entry) => entry.message)?.message?.id,
    projectId,
  })

  const agents = useAgentTalk({
    canPost: Boolean(verifiedTimeline?.capabilities.sendMessage && !verifiedTimeline.conversation.archivedAt),
    conversationId: threadId,
    entries,
    page: verifiedTimeline,
    refetch: thread.timeline.refetch,
    send: sender.send,
    showsAnswers: answersShown,
    showsModes: tools.experience.shows('talk.while_working'),
    showsSeen: tools.experience.shows('talk.seen_by'),
  })

  const threadName = verifiedTimeline?.conversation.name ?? 'Thread'
  const parentId = verifiedTimeline?.conversation.parentChannelId ?? null

  const details =
    verifiedTimeline && detailsOpen && project.data ? (
      <ThreadDetails
        onClose={() => setDetailsOpen(false)}
        onUnlink={
          verifiedTimeline.capabilities.sendMessage
            ? (workItemId) => {
                workItemLink.mutate(
                  { projectId, workItemId, threadId, linked: false, idempotencyKey: crypto.randomUUID() },
                  { onSuccess: () => void thread.timeline.refetch() },
                )
              }
            : undefined
        }
        projectName={project.data.name}
        run={activeRun ?? latestTerminalRun}
        unlinking={workItemLink.isPending}
        workItems={verifiedTimeline.linkedWorkItems}
      />
    ) : undefined

  // Until the page can draw, the shell keeps the space the address names.
  useShellPage(
    project.data
      ? {
          context: details,
          contextKey: details ? 'details' : undefined,
          mainClassName: 'aw-main--conversation',
          nested: true,
          onContextDismiss: () => setDetailsOpen(false),
          project: project.data,
          selectedChannelId: parentId ?? undefined,
          thread: verifiedTimeline ? { id: threadId, name: threadName } : null,
        }
      : {},
  )

  if (isApiError(thread.timeline.error) && thread.timeline.error.status === 404) {
    const parent = verifiedTimeline?.conversation.parentChannelId ?? null
    return (
      <Navigate
        replace
        to={
          parent
            ? spaceHref(projectId, `/channels/${encodeURIComponent(parent)}`)
            : spaceHref(projectId)
        }
      />
    )
  }

  if (thread.timeline.isSuccess && !thread.routeMatches) {
    return (
      <Navigate
        replace
        to={spaceHref(projectId)}
      />
    )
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

  const parentChannel = parentSidebar.data?.channels.find((channel) => channel.id === parentId)
  const archived = Boolean(verifiedTimeline?.conversation.archivedAt)
  const canMessage = Boolean(verifiedTimeline?.capabilities.sendMessage && !archived)
  const showRunComposer = Boolean(
    verifiedTimeline && !archived && (activeRun ? activeRun.capabilities.interrupt : verifiedTimeline.capabilities.workerInvoke),
  )
  const mode: 'message' | 'run' = !canMessage ? 'run' : !showRunComposer ? 'message' : composerMode
  const runForCard = activeRun ?? latestTerminalRun
  // Streamed text comes from the run that's working now.
  const writer = runAgent(activeRun)
  const channelRoute = parentId
    ? spaceHref(projectId, `/channels/${encodeURIComponent(parentId)}`)
    : spaceHref(projectId)

  // An active run without a stop button has no actions, so its card has no footer.
  const cardActions =
    runForCard && (!activeRun || activeRun.capabilities.interrupt) ? (
      <RunCardActions actions={runActions} activeRun={activeRun} latestTerminalRun={latestTerminalRun} />
    ) : null
  const cardNotes = latestTerminalRun && !activeRun ? <RunCardNotes run={latestTerminalRun} /> : null

  const modeSwitch =
    canMessage && showRunComposer ? (
      <SegmentedControl
        label="What to send"
        onChange={setComposerMode}
        options={[
          { value: 'message', label: 'Message', icon: 'message' },
          { value: 'run', label: 'Run an agent', icon: 'terminal' },
        ]}
        value={mode}
      />
    ) : null

  const threadStatus = verifiedTimeline?.conversation.threadStatus ?? 'Open'
  const statusThread = { id: threadId, name: threadName, status: threadStatus, outcome: verifiedTimeline?.conversation.threadOutcome ?? null }
  const canArchive = Boolean(verifiedTimeline?.capabilities.archive)
  const canRestore = Boolean(verifiedTimeline?.capabilities.restore)
  const restore = () => {
    if (verifiedTimeline && !restoreThread.isPending) restoreThread.mutate(verifiedTimeline.conversation.version ?? 1)
  }
  const streaming = Object.entries(realtime.streaming)
  const originId = verifiedTimeline?.conversation.originMessageId ?? null

  return (
    <>
      <ConversationHeader
        actions={
          verifiedTimeline ? (
            <>
              <SessionLinks conversationId={threadId} projectId={projectId} />
              {/* Open is the usual state: the chip shows only once it says something. */}
              {threadStatus.toLowerCase() !== 'open' ? (
                <ThreadStatusButton onSaved={() => void thread.timeline.refetch()} thread={statusThread} />
              ) : null}
              <CatchUpButton conversationId={threadId} name={threadName} />
              <IconButton
                icon="panel-right"
                label={detailsOpen ? 'Hide details' : 'Show details'}
                onClick={() => setDetailsOpen(!detailsOpen)}
                pressed={detailsOpen}
                side="bottom"
              />
            </>
          ) : null
        }
        back={{ label: parentChannel ? `Back to #${parentChannel.name}` : 'Back to the channel', to: channelRoute }}
        icon="messages"
        menu={
          verifiedTimeline
            ? [
                { label: parentChannel ? `Back to #${parentChannel.name}` : 'Back to the channel', icon: 'arrow-left', onSelect: () => navigate(channelRoute) },
                ...(verifiedTimeline.capabilities.sendMessage && !archived
                  ? [
                      { label: 'Rename or set status…', icon: 'pencil' as const, onSelect: () => setStatusFor(threadId) },
                      { label: 'Make a page from this thread…', icon: 'compose' as const, onSelect: () => setMakingFor(threadId) },
                    ]
                  : []),
                { separator: true },
                ...tools.levelMenu,
                ...(canRestore ? [{ separator: true as const }, { label: 'Restore thread', icon: 'undo' as const, onSelect: restore }] : []),
                ...(canArchive && !archived
                  ? [
                      { separator: true as const },
                      // Archiving can be undone (from the toast, or Restore later), so it happens at once.
                      {
                        label: 'Archive thread',
                        icon: 'archive' as const,
                        danger: true,
                        onSelect: () => archiveThread.mutate(verifiedTimeline.conversation.version ?? 1),
                      },
                    ]
                  : []),
              ]
            : undefined
        }
        status={<RunBadge run={activeRun} />}
        subtitle={
          parentChannel ? (
            <Link className="aw-convhead__crumb" to={channelRoute}>
              in #{parentChannel.name}
            </Link>
          ) : undefined
        }
        title={threadName}
      />
      {verifiedTimeline ? <PinnedBar canEdit={canMessage} conversationId={threadId} projectId={projectId} /> : null}
      {verifiedTimeline?.conversation.parentKind === 'channel' && tools.experience.shows('talk.thread_tasks') ? (
        <ThreadTasks
          canAttach={canMessage && !archived}
          onChanged={() => void thread.timeline.refetch()}
          projectId={projectId}
          tasks={verifiedTimeline.linkedWorkItems}
          threadId={threadId}
        />
      ) : null}

      <ConversationTimeline
        busy={thread.timeline.isPending || older.loading}
        hasOlder={Boolean(olderCursor)}
        key={threadId}
        label={`Messages in ${threadName}`}
        olderKey={older.olderCount}
        onLoadOlder={() => void older.loadOlder()}
        referenceLayout={tools.experience}
        revision={`${verifiedTimeline?.highestSequence ?? 0}:${sender.pending.length}:${streaming.map(([, text]) => text).join('').length}:${pendingApproval?.id ?? ''}:${runForCard?.state ?? ''}:${agents.liveKey}`}
        stickKey={sender.sent}
        taskJumpLabel={tools.taskJumpLabel}
        unread={unread.unread}
      >
        {olderCursor ? <OlderMessagesButton busy={older.loading} onClick={() => void older.loadOlder()} /> : null}
        {older.error ? (
          <Banner onRetry={() => void older.loadOlder()} title="Earlier messages didn’t load." tone="danger">
            {older.error}
          </Banner>
        ) : null}
        {thread.timeline.isPending ? <MessageSkeleton label="Loading thread" /> : null}
        {thread.timeline.isError ? (
          <ErrorState error={thread.timeline.error} onRetry={() => void thread.timeline.refetch()} title="This thread didn’t load" />
        ) : null}
        {verifiedTimeline && !olderCursor ? (
          originId ? (
            <OriginMessage
              channelHref={channelRoute}
              channelName={parentChannel ? `#${parentChannel.name}` : null}
              direct={verifiedTimeline.conversation.parentKind !== 'channel'}
              originId={originId}
              parentId={parentId}
              projectId={projectId}
              viewerId={viewer.actorId}
            />
          ) : (
            <ConversationIntro>
              {verifiedTimeline.capabilities.workerInvoke
                ? 'Agent activity, approvals and results stay in this thread.'
                : 'Everything said here stays with this thread.'}
            </ConversationIntro>
          )
        ) : null}
        <TimelineEntries
          activeRunId={activeRun?.id ?? null}
          conversationId={threadId}
          foldNotes={!verifiedTimeline?.conversation.workingNotes}
          foldWork={workFolded}
          agentName={(runId) => runAgentName([activeRun, latestTerminalRun].find((run) => run?.id === runId))}
          entries={entries}
          firstUnreadSequence={unread.firstUnreadSequence}
          notes={agents.notes}
          onOpenHistory={messageActions.openHistory}
          renderEditor={messageActions.editorFor}
          renderExtras={(entry) =>
            entry.message && !entry.message.removed ? (
              <HeardBy conversationId={threadId} heard={agents.seen?.messageId === entry.message.id ? agents.seen.agents : []} onRetry={retryAgent} onStop={stopAgent} requests={agents.requestsByMessage.get(entry.message.id) ?? []} />
            ) : null
          }
          renderReactions={messageActions.reactionsFor}
          renderToolbar={messageActions.toolbarFor}
          viewerId={viewer.actorId}
        />
        {trailingRequests.length ? (
          <div className="aw-replies--trailing">
            <ReplyStatusList onRetry={retryAgent} onStop={stopAgent} requests={trailingRequests} />
          </div>
        ) : null}
        <PendingMessages entries={entries} items={sender.pending} viewer={viewer} />
        {agents.live}
        {typingShown ? <TypingNow conversationId={threadId} entries={entries} viewerId={viewer.actorId} /> : null}
        {streaming.map(([messageId, text]) => (
          <StreamingMessageRow key={messageId} name={writer.name} seed={writer.seed} text={text} />
        ))}
        {runForCard ? (
          <div className="aw-timeline__card">
            <RunCard actions={cardActions} developerDetail={developerDetail} notes={cardNotes} run={runForCard} />
          </div>
        ) : null}
        {pendingApproval ? (
          <div className="aw-timeline__card">
            <ApprovalCard
              approval={pendingApproval}
              onRefresh={runActions.refreshRequests}
              run={[activeRun, latestTerminalRun].find((run) => run?.id === pendingApproval.runId) ?? activeRun}
            />
          </div>
        ) : null}
      </ConversationTimeline>
      <WakeChainNotice conversationId={threadId} entries={entries} experience={tools.experience} />
      <AlertsOffer key={`alerts:${threadId}`} waitingFor={waitingOn(replyRequests ?? [], entries, viewer.actorId)} />

      {mode === 'message' && canMessage ? (
        <StructuredComposer
          autoFocus={searchParams.get('compose') === '1'}
          draftKey={threadId}
          focusOnOpen
          label={`Message ${threadName}`}
          outbox={{
            kind: 'message',
            conversationId: threadId,
            conversationKind: 'thread',
            href: spaceHref(projectId, `/threads/${encodeURIComponent(threadId)}`),
          }}
          onEditLast={() => messageActions.editLast(entries)}
          onReplyChange={reply.set}
          onSubmit={agents.submit}
          replyTo={reply.target}
          placeholder="Reply in thread"
          searchActors={searchActors}
          searchWorkItems={searchWorkItems}
          spaceId={projectId}
          modes={agents.modes}
          toolbar={modeSwitch}
          whileWorking={agents.whileWorking}
          attachLinks
          upload={uploadFile({ kind: 'conversation', conversationId: threadId })}
          {...tools.composer}
        />
      ) : null}
      {mode === 'run' && showRunComposer ? <RunComposer actions={runActions} activeRun={activeRun} modeSwitch={modeSwitch} /> : null}
      {verifiedTimeline && archived ? (
        <StructuredComposer
          disabledReason={
            <>
              This thread is archived. You can read it, but no one can post or start runs.
              {canRestore ? (
                <Button busy={restoreThread.isPending} icon="undo" onClick={restore} size="sm">
                  Restore thread
                </Button>
              ) : null}
            </>
          }
          onSubmit={async () => undefined}
          searchActors={async () => []}
        />
      ) : null}

      {messageActions.dialogs}
      {statusFor === threadId && verifiedTimeline ? (
        <ThreadStatusDialog onClose={() => setStatusFor(null)} onSaved={() => void thread.timeline.refetch()} thread={statusThread} />
      ) : null}
      {makingFor === threadId ? (
        <LazyMakePageDialog
          onClose={() => setMakingFor(null)}
          projectId={projectId}
          source={{ kind: 'thread', threadId }}
          suggestedTitle={threadName}
        />
      ) : null}
    </>
  )
}
