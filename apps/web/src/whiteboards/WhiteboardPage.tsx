// Before the canvas chunk loads: Excalidraw reads its font path as it starts.
import { here } from '../app/href'
import './assetPath'

import { Suspense, lazy, useEffect, useMemo, useRef, useState } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { Link, useNavigate, useParams, useSearchParams } from 'react-router-dom'

import { callOp, newRequestId, opPrefix, opQuery } from '../api/ops'
import { toastError } from '../app/mutations'
import { useAuthenticatedSession } from '../auth/session'
import { RecentEditsBar, RecentEditsToggle } from '../changes/RecentEdits'
import { useRecentEdits } from '../changes/useRecentEdits'
import { AnchoredThreadPanel } from '../discussion/AnchoredThreadPanel'
import { usePhoneWidth } from '../ui/useCoarsePointer'
import { useShellPage } from '../shell/shellStore'
import { ThingCommentsPanel } from '../discussion/ThingCommentsPanel'
import { useProjectExperience, useWorkspaceExperience } from '../experience/layout'
import { usePageTitle } from '../shell/documentTitleModel'
import { resourceItem, resourceMenu } from '../pieces/resourceActions'
import { projectLocationHref } from '../projects/locations'
import { useTheme } from '../theme/themeContext'
import {
  AvatarStack,
  Banner,
  Button,
  ConfirmDialog,
  ErrorState,
  Icon,
  IconButton,
  Menu,
  PageSkeleton,
  SidePanel,
  StatusChip,
  actorKind,
  describeError,
  showToast,
} from '../ui'
import type { BoardView, DraftHandle, SaveFailure } from './BoardCanvas'
import { AddCardDialog, BoardCards } from './BoardCards'
import { FramesPanel, PresentBar } from './BoardFrames'
import { ResultsPanel, SessionStrip, StartVotingDialog, VoteMarks } from './BoardSession'
import type { BoardCard, Box } from './cards'
import { sessionMenu, useFacilitation, useFacilitationWrites, votedIds } from './facilitation'
import { BoardProposalsDialog } from './BoardProposals'
import { useBoardProposals } from './proposalModel'
import {
  deleteWhiteboardForever,
  duplicateWhiteboard,
  getScene,
  getWhiteboard,
  isDarkPreset,
  updateWhiteboard,
  whiteboardKeys,
  whiteboardPath,
  type Editor,
} from './api'
import { HistoryDialog, LinksDialog } from './BoardPanels'
import type { BoardFrame } from './frames'
import { AskDialog, BoardPins, SelectionActions } from './ElementComments'
import { anchorFor, pinnedThreads, sameIds, type BoardSelection, type BoardViewport, type ElementsAnchor } from './pins'
import { RenameDialog } from './dialogs'
import { saveLabel, type SaveState } from './sync'
import './whiteboards.css'

const BoardCanvas = lazy(() => import('./BoardCanvas'))
const MoveToSpaceDialog = lazy(() => import('../docs/MoveToSpaceDialog').then((module) => ({ default: module.MoveToSpaceDialog })))
const CopyDocDialog = lazy(() => import('../docs/CopyDocDialog').then((module) => ({ default: module.CopyDocDialog })))
const CodeLinksDialog = lazy(() => import('../repositories/CodeLinks').then((module) => ({ default: module.CodeLinksDialog })))
const SaveAsTemplateDialog = lazy(() => import('../templates/SaveAsTemplateDialog').then((module) => ({ default: module.SaveAsTemplateDialog })))
const ShareDialog = lazy(() => import('../sharing/ShareDialog').then((module) => ({ default: module.ShareDialog })))

/** Someone counts as drawing now while their last change is this recent. */
const DRAWING_MS = 2 * 60_000

/** The time, read again every half minute, so "is drawing" fades once they stop. */
function useNow() {
  const [now, setNow] = useState(() => Date.now())
  useEffect(() => {
    const timer = window.setInterval(() => setNow(Date.now()), 30_000)
    return () => window.clearInterval(timer)
  }, [])
  return now
}

export function WhiteboardPage() {
  const { whiteboardId = '' } = useParams()
  const session = useAuthenticatedSession()
  useShellPage({ mainClassName: 'aw-main--whiteboard' })
  return (
    <Board key={whiteboardId} viewerId={session.user.actorId} whiteboardId={whiteboardId} />
  )
}

function Board({ viewerId, whiteboardId }: { viewerId: string; whiteboardId: string }) {
  const queryClient = useQueryClient()
  const navigate = useNavigate()
  const { shownPreset: preset } = useTheme()
  const detail = useQuery({ queryKey: whiteboardKeys.detail(whiteboardId), queryFn: () => getWhiteboard(whiteboardId) })
  // The scene loads once; after that the canvas keeps itself current.
  const scene = useQuery({
    queryKey: whiteboardKeys.scene(whiteboardId),
    queryFn: () => getScene(whiteboardId),
    staleTime: Infinity,
    gcTime: 0,
    refetchOnWindowFocus: false,
  })
  const [saveState, setSaveState] = useState<SaveState>('saved')
  const [editors, setEditors] = useState<Editor[]>([])
  const [panel, setPanel] = useState<'links' | 'history' | 'rename' | 'move' | 'copy' | 'template' | 'code' | 'share' | 'purge' | 'comments' | 'proposals' | 'frames' | 'results' | 'voting' | 'card' | null>(null)
  // Suggest mode (C1.11): what's drawn here waits until it's sent as a proposal.
  const phone = usePhoneWidth()
  const fitRef = useRef<(() => void) | null>(null)
  const draftRef = useRef<DraftHandle | null>(null)
  const [draftCount, setDraftCount] = useState(0)
  const [sending, setSending] = useState(false)
  const reviewable = Boolean(detail.data && (detail.data.canEdit || detail.data.canSuggest))
  const proposals = useBoardProposals(whiteboardId, reviewable)
  // A board in a project follows the project's layout; one outside any follows the workspace's.
  const projectExperience = useProjectExperience(detail.data?.whiteboard.projectId)
  const workspaceExperience = useWorkspaceExperience(detail.data?.whiteboard.projectId ? null : detail.data?.whiteboard.organizationId)
  const [saveFailure, setSaveFailure] = useState<SaveFailure | null>(null)
  const now = useNow()
  // Recent edits (C1.10): what others just drew is outlined in their name;
  // the toggle shows the last day's. A new drawing from anyone looks again.
  const [allEdits, setAllEdits] = useState(false)
  const lastDrawn = editors.reduce((latest, editor) => (editor.at > latest ? editor.at : latest), '')
  const showsRecent = Boolean(detail.data) && (detail.data?.whiteboard.projectId ? projectExperience : workspaceExperience).shows('page.recent_edits')
  const recent = useRecentEdits('whiteboard', whiteboardId, lastDrawn, { viewerId, all: allEdits, enabled: showsRecent })
  // The others on the board (C1.30), where this layout shows them.
  const showsPeers = (detail.data?.whiteboard.projectId ? projectExperience : workspaceExperience).shows('whiteboard.presence')
  // Comments on elements (C1.31): pins where threads were started, and
  // comment or ask about what's selected.
  const commentsShown = Boolean(detail.data) && (detail.data?.whiteboard.projectId ? projectExperience : workspaceExperience).shows('thing.comments')
  const comments = useQuery({ ...opQuery('comment_list', { thing: { kind: 'whiteboard', id: whiteboardId } }), enabled: commentsShown })
  const [selection, setSelection] = useState<BoardSelection | null>(null)
  const [viewport, setViewport] = useState<BoardViewport | null>(null)
  const [commenting, setCommenting] = useState<{ anchor: ElementsAnchor; threadId?: string } | null>(null)
  const [asking, setAsking] = useState<BoardSelection | null>(null)
  // Frames (AWD-340): a list to jump by, an address per frame, and a
  // presentation that shows them one after another.
  const [search] = useSearchParams()
  const wantedFrame = search.get('frame')
  const viewRef = useRef<BoardView | null>(null)
  const [frames, setFrames] = useState<BoardFrame[] | null>(null)
  const [presenting, setPresenting] = useState<string | null>(null)
  const canvasReady = frames !== null
  useEffect(() => {
    if (!canvasReady || !wantedFrame) return
    if (!viewRef.current?.showFrame(wantedFrame, false)) {
      showToast({ tone: 'info', title: 'That frame isn’t on this board any more', description: 'The link opened the whole board instead.' })
    }
  }, [canvasReady, wantedFrame])
  // Presenting fills the window (the whole screen where the browser allows),
  // so the frame is fitted again whenever the canvas changes size.
  const presentingNow = presenting !== null
  useEffect(() => {
    if (!presentingNow) return
    const leftFullScreen = () => {
      if (!document.fullscreenElement) setPresenting(null)
    }
    document.addEventListener('fullscreenchange', leftFullScreen)
    return () => {
      document.removeEventListener('fullscreenchange', leftFullScreen)
      if (document.fullscreenElement) void document.exitFullscreen().catch(() => undefined)
    }
  }, [presentingNow])
  useEffect(() => {
    if (!presenting) return
    let frame = 0
    // After the layout settles: the canvas reads its new size a frame later.
    const refit = (animate: boolean) => {
      window.cancelAnimationFrame(frame)
      frame = window.requestAnimationFrame(() => {
        frame = window.requestAnimationFrame(() => viewRef.current?.showFrame(presenting, animate))
      })
    }
    refit(true)
    const onResize = () => refit(false)
    window.addEventListener('resize', onResize)
    return () => {
      window.cancelAnimationFrame(frame)
      window.removeEventListener('resize', onResize)
    }
  }, [presenting])
  // Cards, voting and the timer (AWD-340). The session is read as whoever
  // looks; a board in the trash runs none.
  const [cards, setCards] = useState<BoardCard[]>([])
  const [boxes, setBoxes] = useState<Record<string, Box>>({})
  // Where this layout hides voting and the timer, nothing of a session is read or drawn.
  const boardExperience = detail.data?.whiteboard.projectId ? projectExperience : workspaceExperience
  const showsSession = boardExperience.shows('whiteboard.facilitation')
  // A layout can leave the frames list and presenting out; an address that names a frame still shows it.
  const showsFrames = boardExperience.shows('whiteboard.frames')
  const facilitation = useFacilitation(whiteboardId, showsSession && Boolean(detail.data) && !detail.data?.whiteboard.deleted)
  const session = useFacilitationWrites(whiteboardId)
  const voting = facilitation.data?.voting ?? null
  const marked = useMemo(() => votedIds(voting), [voting])
  usePageTitle(detail.data?.whiteboard.title ?? null)
  if (detail.isPending || scene.isPending) return <PageSkeleton cards={1} label="Loading whiteboard" />
  if (detail.isError || scene.isError || !detail.data || !scene.data) {
    return (
      <div className="aw-page">
        <ErrorState
          error={detail.error ?? scene.error}
          onRetry={() => void Promise.all([detail.refetch(), scene.refetch()])}
          title="This whiteboard didn’t open"
        />
      </div>
    )
  }
  const { whiteboard, canEdit, links } = detail.data
  const editable = canEdit && !whiteboard.deleted
  const suggesting = !canEdit && Boolean(detail.data.canSuggest) && !whiteboard.deleted
  const showComments = commentsShown
  const pinned = showComments && comments.data ? pinnedThreads(comments.data.threads) : []
  const commentingThread = !commenting || !comments.data
    ? null
    : (comments.data.threads.find((thread) =>
        commenting.threadId ? thread.id === commenting.threadId : pinned.some((entry) => entry.thread.id === thread.id && sameIds(entry.anchor.elementIds, commenting.anchor.elementIds)),
      ) ?? null)
  const commentOnSelection = () => {
    if (!selection) return
    const anchor = anchorFor(selection)
    const found = pinned.find((entry) => sameIds(entry.anchor.elementIds, anchor.elementIds))
    setCommenting({ anchor, threadId: found?.thread.id })
  }
  // Who else has drawn here lately; you're not in your own list.
  const others = (editors.length ? editors : scene.data.recentEditors).filter((editor) => editor.actorId && editor.actorId !== viewerId)
  const agents = others.filter((editor) => actorKind(editor.kind) === 'agent' && now - new Date(editor.at).getTime() < DRAWING_MS)
  const refresh = () => queryClient.invalidateQueries({ queryKey: whiteboardKeys.all })
  const trash = (deleted: boolean) =>
    updateWhiteboard(whiteboard.id, { deleted })
      .then(() => {
        void refresh()
        if (deleted) {
          showToast({ tone: 'success', title: `Moved “${whiteboard.title}” to the trash`, onUndo: () => trash(false) })
          navigate(here('/whiteboards'))
        }
      })
      .catch((reason: unknown) =>
        toastError(deleted ? 'The whiteboard wasn’t moved to the trash' : 'The whiteboard wasn’t restored', reason),
      )
  const setTemplate = (isTemplate: boolean) =>
    updateWhiteboard(whiteboard.id, { isTemplate })
      .then(() => {
        void refresh()
        showToast({ tone: 'success', title: isTemplate ? 'New whiteboards can start from this one' : 'No longer a template' })
      })
      .catch((reason: unknown) => toastError('The whiteboard wasn’t changed', reason))
  const propose = async () => {
    const elements = draftRef.current?.draft() ?? []
    if (!elements.length) return
    setSending(true)
    try {
      const readVersions = draftRef.current?.readVersions() ?? {}
      const sent = await callOp('whiteboard_propose', { whiteboardId: whiteboard.id, elements, readVersions }, { requestId: newRequestId() })
      await draftRef.current?.discard()
      void queryClient.invalidateQueries({ queryKey: opPrefix('proposal_list') })
      showToast(
        sent.proposalId
          ? { tone: 'success', title: 'Sent for review', description: 'Someone who edits this board can accept or reject it.' }
          : { tone: 'info', title: 'Nothing to send: the board already looks like that' },
      )
    } catch (reason) {
      toastError('The proposal wasn’t sent', reason)
    } finally {
      setSending(false)
    }
  }
  const discard = () =>
    draftRef.current?.discard().catch((reason: unknown) => toastError('The board wasn’t reset', reason))
  // A board's notes become tasks, or the board a page, in its project (C1.32).
  const notesToTasks = (projectId: string) =>
    callOp('whiteboard_to_tasks', { whiteboardId: whiteboard.id }, { requestId: newRequestId() })
      .then((made) => {
        showToast({
          tone: 'success',
          title: made.tasks.length === 1 ? 'Made one task' : `Made ${made.tasks.length} tasks`,
          description: 'Each is labelled with its frame and links back here.',
          action: { label: 'Open tasks', onSelect: () => navigate(projectLocationHref(projectId, { kind: 'work_items' })) },
        })
      })
      .catch((reason: unknown) => toastError('No tasks were made', reason))
  const toPage = (projectId: string) =>
    callOp('page_make', { whiteboardId: whiteboard.id, spaceId: projectId }, { requestId: newRequestId() })
      .then((made) => navigate(projectLocationHref(made.spaceId, { kind: 'page', pageId: made.id })))
      .catch((reason: unknown) => toastError('The page wasn’t made', reason))
  const present = (frameId: string) => {
    setPanel(null)
    setCommenting(null)
    setPresenting(frameId)
    void document.documentElement.requestFullscreen?.().catch(() => undefined)
  }
  const duplicate = () =>
    duplicateWhiteboard(whiteboard.id)
      .then((copy) => {
        void refresh()
        navigate(whiteboardPath(copy.whiteboard.id))
      })
      .catch((reason: unknown) => toastError('The whiteboard wasn’t copied', reason))
  return (
    <div className={presenting ? 'aw-wb is-presenting' : 'aw-wb'}>
      {presenting ? (
        <PresentBar current={presenting} frames={frames ?? []} onEnd={() => setPresenting(null)} onShow={setPresenting} />
      ) : null}
      <header className="aw-wb__bar">
        <Link aria-label="Whiteboards" className="aw-wb__back" to={here('/whiteboards')}>
          <Icon name="arrow-left" size={16} />
          <span>Whiteboards</span>
        </Link>
        <h1 className="aw-wb__title" id="workspace-heading">
          {whiteboard.title}
        </h1>
        <span className="aw-wb__place">
          <StatusChip icon={whiteboard.projectId ? 'lock' : 'users'} tone="muted">
            <span className="aw-chip__text">{whiteboard.projectName ?? whiteboard.organizationName}</span>
          </StatusChip>
        </span>
        <span aria-live="polite" className="aw-wb__save" data-state={saveState}>
          {editable ? saveLabel(saveState) : suggesting ? (draftCount ? `${draftCount === 1 ? 'One change' : `${draftCount} changes`} not sent` : 'Suggesting') : 'View only'}
        </span>
        {suggesting && draftCount ? (
          <>
            <Button busy={sending} icon="send" onClick={() => void propose()} size="sm" variant="primary">
              Propose changes
            </Button>
            <Button disabled={sending} onClick={() => void discard()} size="sm" variant="ghost">
              Discard
            </Button>
          </>
        ) : null}
        <span className="aw-wb__spacer" />
        {agents.length ? (
          <StatusChip dots tone="agent">
            {agents.length === 1 ? `${agents[0].name} is drawing` : `${agents.length} agents are drawing`}
          </StatusChip>
        ) : null}
        {others.length ? (
          <span className="aw-wb__editors" title={`Recently edited by ${others.map((editor) => editor.name).join(', ')}`}>
            <AvatarStack
              people={others.map((editor) => ({ id: editor.actorId, name: editor.name, kind: actorKind(editor.kind) }))}
            />
            <span className="aw-sr-only">Recently edited by {others.map((editor) => editor.name).join(', ')}</span>
          </span>
        ) : null}
        {!phone && whiteboard.projectId && showsRecent ? <RecentEditsToggle on={allEdits} onChange={setAllEdits} /> : null}
        {proposals.length ? (
          <Button onClick={() => setPanel('proposals')} size="sm">
            {`Proposals (${proposals.length})`}
          </Button>
        ) : null}
        {showComments && phone ? (
          <IconButton icon="messages" label="Comments" onClick={() => setPanel(panel === 'comments' ? null : 'comments')} />
        ) : showComments ? (
          <Button icon="messages" onClick={() => setPanel(panel === 'comments' ? null : 'comments')} size="sm" variant="ghost">
            Comments
          </Button>
        ) : null}
        {facilitation.data?.canRun && !phone ? (
          <Menu
            items={sessionMenu({
              facilitation: facilitation.data,
              onEndVoting: () => void session.endVoting().then((ended) => ended && setPanel('results')),
              onSetTimer: (seconds) => void session.setTimer(seconds),
              onStartVoting: () => setPanel('voting'),
            })}
            label="Voting and timer"
            placement="bottom-end"
            trigger={<IconButton icon="clock" label="Voting and timer" size="sm" />}
          />
        ) : null}
        {!phone && showsFrames ? (
          <Button icon="layers" onClick={() => setPanel(panel === 'frames' ? null : 'frames')} size="sm" variant="ghost">
            {frames?.length ? `Frames (${frames.length})` : 'Frames'}
          </Button>
        ) : null}
        {phone ? (
          <IconButton icon="link" label={links.length ? `Linked (${links.length})` : 'Link'} onClick={() => setPanel('links')} />
        ) : (
          <Button icon="link" onClick={() => setPanel('links')} size="sm" variant="ghost">
            {links.length ? `Linked (${links.length})` : 'Link'}
          </Button>
        )}
        <Menu
          items={resourceMenu({
            link: [resourceItem.copyLink('whiteboard', whiteboard.id)],
            about: [
              { label: 'Fit drawing', icon: 'search', onSelect: () => fitRef.current?.() },
              phone && showsFrames && { label: 'Frames', icon: 'layers', onSelect: () => setPanel('frames') },
              showsFrames && Boolean(frames?.length) && { label: 'Present', icon: 'play', onSelect: () => present(frames?.[0]?.id ?? '') },
              (editable || suggesting) && { label: 'Add a card…', icon: 'plus', onSelect: () => setPanel('card') },
              ...(facilitation.data?.canRun && phone
                ? sessionMenu({
                    facilitation: facilitation.data,
                    onEndVoting: () => void session.endVoting().then((ended) => ended && setPanel('results')),
                    onSetTimer: (seconds) => void session.setTimer(seconds),
                    onStartVoting: () => setPanel('voting'),
                  }).filter((entry) => !('separator' in entry))
                : []),
              phone && Boolean(whiteboard.projectId) && showsRecent && { label: allEdits ? 'Hide recent edits' : 'Show recent edits', onSelect: () => setAllEdits(!allEdits) },
              { ...resourceItem.rename(() => setPanel('rename')), disabled: !editable },
              resourceItem.history(() => setPanel('history')),
              Boolean(whiteboard.projectId) && !whiteboard.isTemplate && projectExperience.shows('area.code') && resourceItem.code(() => setPanel('code')),
              ...(whiteboard.projectId && !whiteboard.deleted && projectExperience.shows('whiteboard.convert')
                ? [
                    { label: 'Make tasks from notes', icon: 'checklist' as const, onSelect: () => void notesToTasks(whiteboard.projectId as string) },
                    { label: 'Make a page from board', icon: 'page' as const, onSelect: () => void toPage(whiteboard.projectId as string) },
                  ]
                : []),
              // A board in a space is saved as a template by copying it into a library (place, below);
              // a template is turned back into a board here, and a workspace's board is one in place.
              (whiteboard.isTemplate || !whiteboard.projectId) && {
                label: whiteboard.isTemplate ? 'Stop using as a template' : 'Use as a template',
                icon: 'copy' as const,
                disabled: !editable,
                onSelect: () => void setTemplate(!whiteboard.isTemplate),
              },
            ],
            place: [
              Boolean(whiteboard.projectId) && editable && !whiteboard.deleted && !whiteboard.isTemplate && resourceItem.share(() => setPanel('share')),
              // A board in a space is copied there or into another; one that isn't in the tree
              // (a template, one in the trash) copies in place, and stays where it is.
              resourceItem.copy(whiteboard.projectId && !whiteboard.deleted && !whiteboard.isTemplate ? () => setPanel('copy') : () => void duplicate()),
              Boolean(whiteboard.projectId) && !whiteboard.deleted && !whiteboard.isTemplate && projectExperience.shows('workspace.templates') && resourceItem.template(() => setPanel('template')),
              Boolean(whiteboard.projectId) && editable && !whiteboard.deleted && !whiteboard.isTemplate && resourceItem.moveSpace(() => setPanel('move')),
            ],
            end: whiteboard.deleted
              ? [
                  { label: 'Restore from trash', icon: 'undo' as const, disabled: !canEdit, onSelect: () => void trash(false) },
                  { label: 'Delete forever', icon: 'trash' as const, danger: true, disabled: !canEdit, onSelect: () => setPanel('purge') },
                ]
              : [{ label: 'Move to trash', icon: 'trash' as const, danger: true, disabled: !canEdit, onSelect: () => void trash(true) }],
          })}
          label="Whiteboard actions"
          placement="bottom-end"
          trigger={<IconButton icon="more" label="Whiteboard actions" size="sm" />}
        />
      </header>
      {whiteboard.deleted && !presenting ? (
        <Banner
          action={
            canEdit ? (
              <>
                <Button icon="undo" onClick={() => void trash(false)} size="sm">
                  Restore it
                </Button>
                <Button icon="trash" onClick={() => setPanel('purge')} size="sm" variant="danger">
                  Delete forever
                </Button>
              </>
            ) : undefined
          }
          tone="offline"
          title="This whiteboard is in the trash."
        >
          {canEdit ? null : 'Ask someone who can edit it to restore it.'}
        </Banner>
      ) : null}
      {saveFailure && editable && !presenting ? (
        <Banner onRetry={saveFailure.retry} tone="danger" title="Your latest changes aren’t saved.">
          {saveFailure.message} Keep this page open so they aren’t lost.
        </Banner>
      ) : null}
      {presenting || !showsSession ? null : (
        <SessionStrip
          onEndVoting={() => void session.endVoting().then((ended) => ended && setPanel('results'))}
          onResults={() => setPanel('results')}
          onStopTimer={() => void session.setTimer(0)}
          read={facilitation}
        />
      )}
      {showsRecent && recent.newest && !presenting ? (
        <div className="aw-wb__recent">
          <RecentEditsBar canUndo={editable} change={recent.newest} kind="whiteboard" />
        </div>
      ) : null}
      <div className="aw-wb__stage">
        <div className="aw-wb__canvas" ref={labelCanvasMenu}>
          <Suspense fallback={<PageSkeleton cards={1} decorative label="Loading the canvas" />}>
            <BoardCanvas
              dark={isDarkPreset(preset)}
              draftRef={draftRef}
              fitRef={fitRef}
              editable={editable}
              edited={recent.shown}
              initial={scene.data}
              onDraft={setDraftCount}
              marked={marked}
              onCards={setCards}
              onEditors={setEditors}
              onFrames={setFrames}
              onMarked={setBoxes}
              onSaveFailure={setSaveFailure}
              onSaveState={setSaveState}
              onSelection={setSelection}
              onViewport={setViewport}
              paused={sending}
              presenting={presentingNow}
              showPeers={showsPeers}
              suggesting={suggesting}
              viewRef={viewRef}
              whiteboardId={whiteboard.id}
            />
          </Suspense>
          <BoardCards cards={cards} viewport={viewport} />
          {presenting || !showsSession ? null : (
            <VoteMarks boxes={boxes} busy={session.busy} canVote={Boolean(facilitation.data?.canVote)} onVote={(elementId, on) => void session.vote(elementId, on)} selection={selection} viewport={viewport} voting={voting} />
          )}
          {showComments && !presenting ? (
            <>
              <BoardPins onOpen={(entry) => setCommenting({ anchor: entry.anchor, threadId: entry.thread.id })} pinned={pinned} viewport={viewport} />
              <SelectionActions
                canAsk={!whiteboard.deleted && Boolean(comments.data?.acceptsComments)}
                onAsk={() => setAsking(selection)}
                onComment={commentOnSelection}
                selection={selection}
                viewport={viewport}
              />
            </>
          ) : null}
        </div>
        {panel === 'frames' && showsFrames && !presenting ? (
          <FramesPanel
            frames={frames ?? []}
            onClose={() => setPanel(null)}
            onPresent={present}
            onShow={(frameId) => viewRef.current?.showFrame(frameId)}
            whiteboardId={whiteboard.id}
          />
        ) : null}
        {panel === 'results' && voting && !voting.open && !presenting ? (
          <ResultsPanel onClose={() => setPanel(null)} onShow={(elementId) => viewRef.current?.showElement(elementId)} voting={voting} />
        ) : null}
        {showComments && panel === 'comments' ? (
          <SidePanel onClose={() => setPanel(null)} title="Comments">
            <ThingCommentsPanel kind="whiteboard" thingId={whiteboard.id} viewerId={viewerId} />
          </SidePanel>
        ) : null}
        {showComments && commenting && comments.data ? (
          <SidePanel
            onClose={() => setCommenting(null)}
            title={commenting.anchor.elementIds.length === 1 ? 'Comments on an element' : `Comments on ${commenting.anchor.elementIds.length} elements`}
          >
            <AnchoredThreadPanel
              acceptsComments={comments.data.acceptsComments}
              anchor={commenting.anchor}
              kind="whiteboard"
              onStarted={(threadId) => setCommenting((open) => (open ? { ...open, threadId } : open))}
              spaceId={comments.data.spaceId ?? whiteboard.projectId ?? ''}
              thingId={whiteboard.id}
              thread={commentingThread}
              viewerId={viewerId}
            />
          </SidePanel>
        ) : null}
      </div>
      {panel === 'voting' ? <StartVotingDialog onClose={() => setPanel(null)} whiteboardId={whiteboard.id} /> : null}
      {panel === 'card' ? <AddCardDialog onAdd={(thing) => viewRef.current?.addCard(thing)} onClose={() => setPanel(null)} whiteboardId={whiteboard.id} /> : null}
      {asking ? (
        <AskDialog
          onAsked={(threadId) => {
            setAsking(null)
            setCommenting({ anchor: anchorFor(asking), threadId })
          }}
          onClose={() => setAsking(null)}
          selection={asking}
          spaceId={comments.data?.spaceId ?? whiteboard.projectId ?? ''}
          viewerId={viewerId}
          whiteboardId={whiteboard.id}
        />
      ) : null}
      {panel === 'proposals' ? (
        <BoardProposalsDialog canDecide={editable} onClose={() => setPanel(null)} proposals={proposals} userId={viewerId} />
      ) : null}
      <LinksDialog canEdit={canEdit} detail={detail.data} onClose={() => setPanel(null)} open={panel === 'links'} />
      <HistoryDialog canEdit={editable} detail={detail.data} onClose={() => setPanel(null)} open={panel === 'history'} />
      <RenameDialog board={whiteboard} onClose={() => setPanel(null)} open={panel === 'rename'} />
      {panel === 'code' ? (
        <Suspense fallback={null}>
          <CodeLinksDialog canEdit={editable && !whiteboard.deleted} onClose={() => setPanel(null)} thing={{ kind: 'whiteboard', id: whiteboard.id, title: whiteboard.title }} />
        </Suspense>
      ) : null}
      {panel === 'template' && whiteboard.projectId ? (
        <Suspense fallback={null}>
          <SaveAsTemplateDialog onClose={() => setPanel(null)} spaceId={whiteboard.projectId} thing={{ kind: 'whiteboard', id: whiteboard.id, title: whiteboard.title }} />
        </Suspense>
      ) : null}
      {panel === 'copy' && whiteboard.projectId ? (
        <Suspense fallback={null}>
          <CopyDocDialog canCopyHere={canEdit} doc={{ id: whiteboard.id, kind: 'whiteboard', title: whiteboard.title }} onClose={() => setPanel(null)} onCopied={() => void refresh()} spaceId={whiteboard.projectId} />
        </Suspense>
      ) : null}
      {panel === 'share' ? (
        <Suspense fallback={null}>
          <ShareDialog onClose={() => setPanel(null)} thing={{ kind: 'whiteboard', id: whiteboard.id, title: whiteboard.title }} />
        </Suspense>
      ) : null}
      {panel === 'move' && whiteboard.projectId ? (
        <Suspense fallback={null}>
          <MoveToSpaceDialog doc={{ id: whiteboard.id, kind: 'whiteboard', title: whiteboard.title }} onClose={() => setPanel(null)} onMoved={() => void refresh()} spaceId={whiteboard.projectId} />
        </Suspense>
      ) : null}
      {panel === 'purge' ? (
        <PurgeDialog
          id={whiteboard.id}
          onClose={() => setPanel(null)}
          onDeleted={() => {
            void refresh()
            navigate(here('/whiteboards'))
          }}
          title={whiteboard.title}
        />
      ) : null}
    </div>
  )
}

/** Asks before a whiteboard in the trash goes for good. */
function PurgeDialog({ id, onClose, onDeleted, title }: { id: string; onClose: () => void; onDeleted: () => void; title: string }) {
  const purge = useMutation({
    mutationFn: () => deleteWhiteboardForever(id),
    onSuccess: () => {
      showToast({ tone: 'success', title: `Deleted “${title}” for good` })
      onDeleted()
    },
  })
  return (
    <ConfirmDialog
      busy={purge.isPending}
      confirmLabel="Delete forever"
      error={purge.error ? describeError(purge.error).message : null}
      onClose={onClose}
      onConfirm={() => purge.mutate()}
      open
      title={`Delete “${title}” forever?`}
    >
      Its drawing, images and history go for good, and it comes off every task, project and page it’s on. Copies stay.
    </ConfirmDialog>
  )
}

// Excalidraw renders its own unlabelled trigger and replaces it on layout
// changes. Scope the compatibility fix to the mounted canvas.
function labelCanvasMenu(root: HTMLDivElement | null) {
  if (!root) return
  const label = () => {
    root.querySelector('.main-menu-trigger:not([aria-label])')?.setAttribute('aria-label', 'Drawing menu')
  }
  label()
  const observer = new MutationObserver(label)
  observer.observe(root, { childList: true, subtree: true })
  return () => observer.disconnect()
}
