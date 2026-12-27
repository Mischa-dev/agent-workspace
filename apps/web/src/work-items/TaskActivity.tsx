import { useQueryClient } from '@tanstack/react-query'
import { Eye, Reply } from 'lucide-react'
import { Suspense, lazy, useCallback, useState, type ReactNode } from 'react'

import { can } from '../auth/can'
import { useAuthenticatedSession } from '../auth/session'

import { searchMentionableActors } from '../conversations/api'
import { MessageContent } from '../conversations/MessageContent'
import { ReplyQuote } from '../conversations/ReplyQuote'
import { RevealInThread } from '../conversations/quotedMessage'
import type { ReplyTarget } from '../conversations/types'
import { StructuredComposer } from '../conversations/StructuredComposer'
import { useProjectExperience } from '../experience/layout'
import { Attachments } from '../files/Attachments'
import { uploadFile, type FileAttachment, type LinkAttachment } from '../files/api'
import { fileKeys } from '../files/keys'
import { LinkAttachments } from '../files/LinkAttachments'
import { useAttachedLinks } from '../files/useLinks'
import { useProject } from '../projects/hooks'
import { useRevealInThread } from '../threads/useRevealInThread'
import {
  ActorTag,
  Avatar,
  AvatarStack,
  Banner,
  Button,
  Icon,
  IconButton,
  Menu,
  MessageSkeleton,
  actorKind,
  countLabel,
  describeLoadError,
  formatFullDate,
  formatRelative,
  type MenuEntry,
} from '../ui'
import { commentContent, searchWorkItemReferences } from './api'
import type { PostedComment } from './CommentEditing'
import { formatChanges, type FormattedChange } from './historyFormat'
import { taskFilesKey, useCreateWorkItemComment, useTaskFiles, useWorkItemTimeline } from './hooks'
import { useSetWatching } from './planningHooks'
import { workItemHref } from './links'
import type { WorkItem, WorkItemTimelineEntry } from './types'

// Editing, deleting and the edit history load the first time someone uses them.
const loadCommentEditing = () => import('./CommentEditing')
const CommentEditor = lazy(() => loadCommentEditing().then((module) => ({ default: module.CommentEditor })))
const CommentHistoryDialog = lazy(() => loadCommentEditing().then((module) => ({ default: module.CommentHistoryDialog })))
const DeleteCommentDialog = lazy(() => loadCommentEditing().then((module) => ({ default: module.DeleteCommentDialog })))

/** "Priority High → Urgent", with the old value struck through for sighted readers. */
function ChangeLine({ change }: { change: Extract<FormattedChange, { kind: 'field' }> }) {
  return (
    <span className="aw-change">
      <span className="aw-change__field">{change.label}</span>{' '}
      <del className="aw-change__from">{change.from}</del>
      <span aria-label="changed to" className="aw-change__arrow" role="img">
        {' → '}
      </span>
      <ins className="aw-change__to">{change.to}</ins>
    </span>
  )
}

function DescriptionDiff({ change }: { change: Extract<FormattedChange, { kind: 'description' }> }) {
  const [open, setOpen] = useState(false)
  const added = change.lines.filter((line) => line.kind === 'added').length
  const removed = change.lines.filter((line) => line.kind === 'removed').length
  return (
    <div className="aw-diff">
      <button aria-expanded={open} className="aw-diff__toggle" onClick={() => setOpen(!open)} type="button">
        <Icon className={open ? 'aw-tasks__chevron is-open' : 'aw-tasks__chevron'} name="chevron-right" size={12} />
        Description changed
        <span className="aw-diff__stats">
          +{added} −{removed}
        </span>
      </button>
      {open ? (
        <pre className="aw-diff__body">
          {change.lines.map((line, index) => (
            <span className={`aw-diff__line is-${line.kind}`} key={index}>
              <span aria-hidden="true" className="aw-diff__sign">
                {line.kind === 'added' ? '+' : line.kind === 'removed' ? '−' : ' '}
              </span>
              {line.kind === 'added' ? <span className="visually-hidden">Added: </span> : line.kind === 'removed' ? <span className="visually-hidden">Removed: </span> : null}
              {line.text || ' '}
              {'\n'}
            </span>
          ))}
          {change.truncated ? <span className="aw-diff__more">Longer changes are cut short here.</span> : null}
        </pre>
      ) : null}
    </div>
  )
}

/** After a name, "Task moved to FLT-3" reads "moved the task to FLT-3". */
function eventSummary(summary: string) {
  const match = /^(Task|Subtask) (\w+ed)\b(.*)$/.exec(summary)
  return match ? `${match[2]} the ${match[1].toLowerCase()}${match[3]}` : summary
}

// Runs of changes longer than this fold into "Show N more changes" between their first and last entries.
const FOLD_AFTER = 4

type Group =
  | { kind: 'comment'; entry: WorkItemTimelineEntry }
  | { kind: 'events'; entries: WorkItemTimelineEntry[] }
  | { kind: 'notes'; entries: WorkItemTimelineEntry[] }

/**
 * Comments stand alone, runs of changes fold when long, and a run of working
 * notes folds to one line (AWD-220), other than your own and ones that name you.
 */
function groupTimeline(entries: WorkItemTimelineEntry[], viewerId: string | null): Group[] {
  const groups: Group[] = []
  for (const entry of entries) {
    const last = groups[groups.length - 1]
    const posted = entry.comment
    const quiet = Boolean(
      posted?.note && !posted.removed && posted.author.id !== viewerId && !posted.mentionedActors.some((actor) => actor.id === viewerId),
    )
    if (quiet && last?.kind === 'notes') last.entries.push(entry)
    else if (quiet) groups.push({ kind: 'notes', entries: [entry] })
    else if (posted) groups.push({ kind: 'comment', entry })
    else if (last?.kind === 'events') last.entries.push(entry)
    else groups.push({ kind: 'events', entries: [entry] })
  }
  return groups
}

/** Comments and changes, oldest first, with the comment box at the end; long runs of changes fold away. */
export function TaskActivity({
  item,
  onCommentBox,
  projectArchived,
}: {
  item: WorkItem
  onCommentBox?: (input: HTMLTextAreaElement | null) => void
  projectArchived: boolean
}) {
  const timeline = useWorkItemTimeline(item.projectId, item.id)
  const experience = useProjectExperience(item.projectId)
  // Pages come newest first; the list reads oldest to newest, so older pages go on top.
  const entries = (timeline.data?.pages ?? []).flatMap((page) => page.entries).reverse()
  const createComment = useCreateWorkItemComment()
  const queryClient = useQueryClient()
  const files = useTaskFiles(item.projectId, item.id)
  const [unfolded, setUnfolded] = useState<ReadonlySet<number>>(() => new Set())
  const viewerId = useAuthenticatedSession().user.actorId ?? null
  // Whoever may moderate here deletes anyone's comment; everyone else only their own.
  const project = useProject(item.projectId).data
  const moderator = can(project, 'channels.moderate')
  // Commenting is its own permission: someone who may comment but not edit
  // the task still writes, edits and deletes their own comments.
  const commenting = !projectArchived && !item.archivedAt && can(project, 'tasks.comment')
  const [editing, setEditing] = useState<string | null>(null)
  const [deleting, setDeleting] = useState<PostedComment | null>(null)
  const [history, setHistory] = useState<PostedComment | null>(null)
  // The comment the next one answers, shown above the comment box.
  const [replying, setReplying] = useState<ReplyTarget | null>(null)
  // Replies follow the layout's reply setting, as they do in conversations.
  const replies = experience.shows('talk.replies')
  // A quote of a comment further back loads older activity until it's there.
  const { fetchNextPage } = timeline
  const loadOlder = useCallback(async () => {
    await fetchNextPage()
  }, [fetchNextPage])
  const revealComment = useRevealInThread({
    threadId: item.id,
    cursor: timeline.data?.pages.at(-1)?.nextCursor ?? null,
    error: timeline.isFetchNextPageError ? 'failed' : null,
    loading: timeline.isFetchingNextPage,
    loadOlder,
    olderCount: timeline.data?.pages.length ?? 0,
  })
  const commentFiles = new Map<string, FileAttachment[]>()
  for (const file of files.data ?? []) {
    if (file.commentId) commentFiles.set(file.commentId, [...(commentFiles.get(file.commentId) ?? []), file])
  }
  const links = useAttachedLinks({ kind: 'task', taskId: item.id }, experience.shows('area.files'))
  const commentLinks = new Map<string, LinkAttachment[]>()
  for (const link of links.data ?? []) {
    if (link.messageId) commentLinks.set(link.messageId, [...(commentLinks.get(link.messageId) ?? []), link])
  }

  const event = (entry: WorkItemTimelineEntry) => {
    const actor = entry.activity?.actor
    const changes = formatChanges(entry.activity?.changes, item.estimateUnit)
    return (
      <li className="aw-activity__event" key={entry.sequence}>
        <span aria-hidden="true" className="aw-activity__dot" />
        <div className="aw-activity__eventbody">
          <p className="aw-activity__line">
            <strong>{actor?.displayName ?? 'Someone'}</strong>
            {changes.length === 1 && changes[0].kind === 'field' ? <ChangeLine change={changes[0]} /> : <span>{eventSummary(entry.activity?.summary ?? '')}</span>}
            {entry.activity?.via ? <span className="aw-activity__via">via {entry.activity.via}</span> : null}
            <time className="aw-activity__time" dateTime={entry.createdAt} title={formatFullDate(entry.createdAt)}>
              {formatRelative(entry.createdAt)}
            </time>
          </p>
          {changes.length > 1 || changes[0]?.kind === 'description' ? (
            <ul className="aw-changes">
              {changes.map((change) => (
                <li key={change.field}>{change.kind === 'field' ? <ChangeLine change={change} /> : <DescriptionDiff change={change} />}</li>
              ))}
            </ul>
          ) : null}
        </div>
      </li>
    )
  }

  const comment = (entry: WorkItemTimelineEntry) => {
    const posted = entry.comment
    if (!posted) return null
    const kind = actorKind(posted.author.kind ?? 'human')
    const own = viewerId !== null && posted.author.id === viewerId
    const removedBy = posted.removed?.removedBy
    const actions: MenuEntry[] = []
    const reply = () => setReplying({ messageId: posted.id, authorName: posted.author.displayName, text: posted.plainText.slice(0, 300) })
    const canReply = replies && !posted.removed && commenting
    if (canReply) actions.push({ label: 'Reply', icon: Reply, onSelect: reply })
    if (!posted.removed) {
      if (own && commenting) actions.push({ label: 'Edit', icon: 'pencil', onSelect: () => setEditing(posted.id) })
      if (posted.editedAt) actions.push({ label: 'Edit history', icon: 'clock', onSelect: () => setHistory(posted) })
      // Deleting, even as a moderator, takes commenting here, as the server asks.
      if (!projectArchived && can(project, 'tasks.comment') && (own || moderator)) {
        actions.push({ label: 'Delete', icon: 'trash', danger: true, onSelect: () => setDeleting(posted) })
      }
    }
    const quoted = posted.replyTo
    const content = (
      <div className="aw-activity__content">
        {quoted ? (
          <ReplyQuote
            value={{
              messageId: quoted.commentId,
              available: true,
              authorName: quoted.authorName ?? 'a former member',
              text: quoted.text,
              removed: quoted.removed,
              href: `${workItemHref(item.projectId, item.id)}#comment-${quoted.commentId}`,
            }}
          />
        ) : null}
        <MessageContent
          actors={posted.mentionedActors.map((mentioned) => ({
            ...mentioned,
            kind: mentioned.kind as 'human' | 'external_agent' | 'execution_worker' | 'integration' | 'system',
            avatarUrl: null,
          }))}
          content={posted.content}
          fallbackPlainText={posted.plainText}
          workItems={posted.referencedWorkItems}
        />
        <Attachments files={commentFiles.get(posted.id) ?? []} />
        <LinkAttachments label="Links in this comment" links={commentLinks.get(posted.id) ?? []} />
      </div>
    )
    return (
      <li className="aw-activity__comment" id={`comment-${posted.id}`} key={entry.sequence}>
        <Avatar kind={kind} name={posted.author.displayName} seed={posted.author.id} size={28} />
        <div className="aw-activity__body">
          <p className="aw-activity__line">
            <strong>{posted.author.displayName}</strong>
            <ActorTag kind={kind} />
            {posted.via ? <span className="aw-activity__via">via {posted.via}</span> : null}
            <time className="aw-activity__time" dateTime={entry.createdAt} title={formatFullDate(entry.createdAt)}>
              {formatRelative(entry.createdAt)}
            </time>
            {posted.editedAt && !posted.removed ? (
              <button className="aw-activity__edited" onClick={() => setHistory(posted)} title={`Edited ${formatFullDate(posted.editedAt)}`} type="button">
                edited
              </button>
            ) : null}
            {actions.length ? (
              <span className="aw-activity__actions">
                {canReply ? <IconButton className="aw-activity__reply" icon={Reply} label="Reply" onClick={reply} size="sm" /> : null}
                <Menu items={actions} label="Comment actions" placement="bottom-end" trigger={<IconButton icon="more" label="Comment actions" size="sm" />} />
              </span>
            ) : null}
          </p>
          {posted.removed ? (
            <p className="aw-activity__removed">
              Comment deleted{removedBy && removedBy.id !== posted.author.id ? ` by ${removedBy.displayName}` : ''}
            </p>
          ) : editing === posted.id ? (
            <Suspense fallback={content}>
              <CommentEditor comment={posted} onDone={() => setEditing(null)} projectId={item.projectId} workItemId={item.id} />
            </Suspense>
          ) : (
            content
          )}
        </div>
      </li>
    )
  }

  const rows: ReactNode[] = []
  // A link to a folded note opens its fold.
  const linked = typeof window === 'undefined' ? '' : window.location.hash
  groupTimeline(entries, viewerId).forEach((group) => {
    if (group.kind === 'comment') {
      rows.push(comment(group.entry))
      return
    }
    if (group.kind === 'notes') {
      const first = group.entries[0].sequence
      if (unfolded.has(first) || group.entries.some((entry) => linked === `#comment-${entry.comment?.id}`)) {
        rows.push(...group.entries.map(comment))
        return
      }
      const names = [...new Set(group.entries.map((entry) => entry.comment?.author.displayName ?? ''))].filter(Boolean)
      const who = names.length > 2 ? `${names[0]} and ${names.length - 1} others` : names.join(' and ')
      rows.push(
        <li className="aw-activity__fold" data-part="working-notes" key={`notes-${first}`}>
          <Button icon="chevron-right" onClick={() => setUnfolded(new Set([...unfolded, first]))} size="sm" variant="ghost">
            {countLabel(group.entries.length, 'working note')} from {who}
          </Button>
        </li>,
      )
      return
    }
    const { entries } = group
    const first = entries[0].sequence
    if (entries.length <= FOLD_AFTER || unfolded.has(first)) {
      rows.push(...entries.map(event))
      return
    }
    const hidden = entries.length - 3
    rows.push(event(entries[0]))
    rows.push(
      <li className="aw-activity__fold" key={`fold-${first}`}>
        <Button icon="chevron-down" onClick={() => setUnfolded(new Set([...unfolded, first]))} size="sm" variant="ghost">
          Show {hidden} more changes
        </Button>
      </li>,
    )
    rows.push(...entries.slice(-2).map(event))
  })

  return (
    <section aria-labelledby={`activity-${item.id}`} className="aw-tsection aw-activitysection">
      <header className="aw-tsection__head">
        <h2 className="aw-tsection__title" id={`activity-${item.id}`}>
          Activity
        </h2>
        <WatchControl item={item} readOnly={projectArchived} />
      </header>
      {timeline.isPending ? <MessageSkeleton label="Loading activity" rows={2} /> : null}
      {timeline.isError && !timeline.isFetchNextPageError ? (
        <Banner onRetry={() => void timeline.refetch()} title="Activity didn’t load" tone="danger">
          {describeLoadError(timeline.error)}
        </Banner>
      ) : null}
      {timeline.hasNextPage ? (
        <div className="aw-activity__older">
          <Button busy={timeline.isFetchingNextPage} icon="arrow-up" onClick={() => void timeline.fetchNextPage()} size="sm" variant="ghost">
            Show older activity
          </Button>
          {timeline.isFetchNextPageError ? <span className="aw-prop__error">Older activity didn’t load. Try again.</span> : null}
        </div>
      ) : null}
      {rows.length ? (
        <RevealInThread.Provider value={revealComment}>
          <ol className="aw-activity">{rows}</ol>
        </RevealInThread.Provider>
      ) : null}
      <Suspense fallback={null}>
        {deleting ? (
          <DeleteCommentDialog comment={deleting} onClose={() => setDeleting(null)} projectId={item.projectId} viewerId={viewerId} workItemId={item.id} />
        ) : null}
        {history ? <CommentHistoryDialog comment={history} onClose={() => setHistory(null)} projectId={item.projectId} workItemId={item.id} /> : null}
      </Suspense>
      {commenting ? (
        <StructuredComposer
          disabled={createComment.isPending}
          draftKey={`comment:${item.id}`}
          label="Add a comment"
          onInputRef={onCommentBox}
          spaceId={item.projectId}
          outbox={{ kind: 'comment', projectId: item.projectId, workItemId: item.id, href: workItemHref(item.projectId, item.id) }}
          onReplyChange={replies ? setReplying : undefined}
          onSubmit={async ({ attachments, content, idempotencyKey, links, replyTo, text }) => {
            const words = commentContent({ attachments, content, text })
            await createComment.mutateAsync({ projectId: item.projectId, workItemId: item.id, content: words, idempotencyKey, attachments, links, replyTo })
            if (attachments?.length) void queryClient.invalidateQueries({ queryKey: taskFilesKey(item.projectId, item.id) })
            if (links?.length) void queryClient.invalidateQueries({ queryKey: fileKeys.links('task', item.id) })
          }}
          peopleOnly={!experience.shows('talk.agent_mentions')}
          replyTo={replies ? replying : null}
          placeholder={`Leave a comment. @mention someone or reference a ${experience.word('task')}.`}
          searchActors={async (query) => (await searchMentionableActors(item.projectId, query)).actors}
          searchWorkItems={(query) => searchWorkItemReferences(item.projectId, query)}
          submitLabel="Comment"
          attachLinks={experience.shows('area.files')}
          upload={experience.shows('area.files') ? uploadFile({ kind: 'task', projectId: item.projectId, workItemId: item.id, forComment: true }) : undefined}
        />
      ) : null}
    </section>
  )
}

/** Who gets told about changes, and a toggle for you. Anyone who can see a task can watch it, unless its project is archived. */
function WatchControl({ item, readOnly }: { item: WorkItem; readOnly: boolean }) {
  const watch = useSetWatching()
  const names = item.watchers.map((watcher) => watcher.displayName).join(', ')
  return (
    <div className="aw-taskwatch">
      {item.watchers.length ? (
        <span className="aw-taskwatch__people" title={`Watching: ${names}`}>
          <AvatarStack people={item.watchers.map((watcher) => ({ id: watcher.id, name: watcher.displayName, kind: actorKind(watcher.kind) }))} size={20} />
          <span className="visually-hidden">Watched by {names}</span>
          {item.watchers.length > 3 ? <span className="aw-taskwatch__more">+{item.watchers.length - 3}</span> : null}
        </span>
      ) : null}
      {readOnly ? null : (
        <Button
          aria-pressed={item.watching}
          busy={watch.isPending}
          icon={Eye}
          onClick={() => watch.mutate({ projectId: item.projectId, workItemId: item.id, watching: !item.watching, idempotencyKey: crypto.randomUUID() })}
          size="sm"
          variant="ghost"
        >
          {item.watching ? 'Watching' : 'Watch'}
        </Button>
      )}
      {watch.isError ? (
        <span className="aw-prop__error" role="alert">
          {item.watching ? 'Unwatching' : 'Watching'} didn’t save. Try again.
        </span>
      ) : null}
    </div>
  )
}
