import { useEffect, useMemo, useRef, useState } from 'react'
import { useQueryClient } from '@tanstack/react-query'

import { origins } from '../api/client'
import { callOp } from '../api/ops'
import { currentQueryScopeGeneration } from '../api/queryScope'
import { coalesceDeltaBatch } from '../app/streaming'
import { takeLiveStart } from '../auth/session'
import { hear, NO_REPLIES, parseSteps, setRight, type LiveFrame } from '../conversations/liveReplies'
import { liveEventRegistered } from '../modules/live'
import {
  dropRemovedConversation,
  dropRemovedMessage,
  refreshMemoryCaches,
  rememberMessageUpdate,
  rememberReactionUpdate,
  type MessageUpdates,
  type ReactionUpdates,
} from '../conversations/liveMessages'
import { cacheContext, RECONNECT, SELF_HANDLED, type Touch } from './handlers'
import { loadTouchTable } from './handlers/load'
import { accessBetween, accessChanged } from './live/access'
import { askResume, askTicket, sayLeft, sayTyping, type LiveTicket } from './live/api'
import {
  after,
  awarenessFrame,
  documentKey,
  hello,
  parseServerFrame,
  ticketFrame,
  type AccessSets,
  type DocumentRef,
  type ServerFrame,
} from './live/protocol'
import { createLiveStore, NO_PRESENCE, NO_STREAMS, NO_TYPING, type Streams, type Typing } from './liveStore'
import { modulesChanged } from './moduleSwitches'
import { NO_LIVE_CONTROLS, type ConnectionStatus, type DocumentFrame, type LiveControls, type RealtimeContextValue } from './realtimeContext'
import {
  durableMessageId,
  messageUpdate,
  reactionChange,
  parseRealtimeEnvelope,
  removedConversationId,
  terminalAgentRunId,
  type RealtimeEnvelope,
} from './realtimeModel'
import { workItemChange } from './workItemEvent'

const MAX_RECENT_EVENT_IDS = 512
/** A burst of events refetches each touched query once. */
const INVALIDATION_DELAY_MS = 40
const MAX_RECONNECT_DELAY_MS = 10_000
// Phones suspend a page in the background, and its socket can die without a
// close event. After this long away, reconnect on return rather than trust it.
const RESUME_RECONNECT_AFTER_MS = 30_000
/** After `hello`, how long to wait for `ready` before trying again. */
const READY_WAIT_MS = 10_000
/** Typing is said at most this often a conversation; it shows for 6 s. */
const TYPING_EVERY_MS = 3_000
/** A ticket is replaced once this much of its life has passed. */
const TICKET_RENEW_AT = 0.8
/** A new ticket that couldn't be fetched is asked for again after this long. */
const TICKET_RETRY_MS = 3_000
/** How long a closed document stays in the ticket, in case another opens in its place. */
const WATCH_SETTLE_MS = 100
/** The most documents one ticket names (the server's limit). */
const MAX_WATCHED = 20
/** An answer with words missing is read again at most this often. */
const REREAD_REPLY_MS = 1_000
/** How many of their frames wait for the next painted frame. */
const MAX_WAITING_REPLIES = 200
/** The live side's close code for "ask `api` for a ticket first". */
const CLOSED_FOR_TICKET = 4401

function websocketUrl() {
  // The live side (docs/contracts/live.md) at the live origin from
  // client-config (H1.41), as ws or wss; else where the app was loaded from.
  return `${(origins.live ?? window.location.origin).replace(/^http/, 'ws')}/live/v1/socket`
}

type Watch = { document: DocumentRef; count: number; listeners: Set<(frame: DocumentFrame) => void> }

/**
 * Owns the authenticated socket lifecycle and bounded ephemeral stream state.
 * Durable application state remains in TanStack Query and converges by HTTP.
 */
export function useRealtimeConnection(): RealtimeContextValue {
  const queryClient = useQueryClient()
  const [connection, setConnection] =
    useState<ConnectionStatus>('connecting')
  // Streams, edits and reactions change many times a second: they go to
  // an external store so only the components reading them render.
  const [live] = useState(() => createLiveStore())
  const [resyncGeneration, setResyncGeneration] = useState(0)
  const reconnectAttempt = useRef(0)
  // What pages send goes to whichever socket is open; the controls stay the
  // same object for the provider's life.
  const send = useRef<{ controls: LiveControls }>({ controls: NO_LIVE_CONTROLS })
  // Documents being watched live with the provider, not the socket: a page
  // that mounts with it registers before the socket's effect runs, and every
  // ticket (each reconnect's too) names them all.
  const [watches] = useState(() => new Map<string, Watch>())
  const watchesChanged = useRef<(opened: boolean) => void>(() => undefined)
  // What this page's connection is called when it asks `api` for tickets
  // (it counts as online while it holds one). Named here where it can be, so
  // every ask is for the one connection; else `api` names it in its first answer.
  const [connectionName] = useState<string | null>(() => globalThis.crypto?.randomUUID?.() ?? null)
  const [controls] = useState<LiveControls>(() => ({
    typing: (conversationId) => send.current.controls.typing(conversationId),
    watch: (document, listener) => {
      const key = documentKey(document)
      let watch = watches.get(key)
      if (!watch) {
        watch = { document, count: 0, listeners: new Set() }
        watches.set(key, watch)
        watchesChanged.current(true)
      }
      watch.count += 1
      const own = listener ? (frame: DocumentFrame) => listener(frame) : undefined
      if (own) watch.listeners.add(own)
      let stopped = false
      return () => {
        if (stopped) return
        stopped = true
        const current = watches.get(key)
        if (!current) return
        if (own) current.listeners.delete(own)
        current.count -= 1
        if (current.count > 0) return
        watches.delete(key)
        watchesChanged.current(false)
      }
    },
    awareness: (document, state) => send.current.controls.awareness(document, state),
  }))

  useEffect(() => {
    const setStreams = (change: Streams | ((current: Streams) => Streams)) =>
      live.update((current) => {
        const streams = typeof change === 'function' ? change(current.streams) : change
        return streams === current.streams ? current : { ...current, streams }
      })
    const setMessageUpdates = (change: (current: MessageUpdates) => MessageUpdates) =>
      live.update((current) => {
        const messageUpdates = change(current.messageUpdates)
        return messageUpdates === current.messageUpdates ? current : { ...current, messageUpdates }
      })
    const setReactionUpdates = (change: (current: ReactionUpdates) => ReactionUpdates) =>
      live.update((current) => {
        const reactionUpdates = change(current.reactionUpdates)
        return reactionUpdates === current.reactionUpdates
          ? current
          : { ...current, reactionUpdates }
      })
    const setTyping = (change: (current: Typing) => Typing) =>
      live.update((current) => {
        const typing = change(current.typing)
        return typing === current.typing ? current : { ...current, typing }
      })
    let disposed = false
    let socket: WebSocket | undefined
    let reconnectTimer: number | undefined
    let streamFrame: number | undefined
    let replyFrame: number | undefined
    const pendingReplies: LiveFrame[] = []
    const readingReplies = new Set<string>()
    // The last log position heard, starting where the session was read and
    // kept across reconnects, so the next ticket resumes from it; the wait
    // for `ready` after `hello`; and when
    // the server asked to be called back.
    let position = takeLiveStart()
    let readyTimer: number | undefined
    let plannedDelay: number | undefined
    // Each attempt to connect has a number: an answer that comes back after
    // the connection moved on (a reconnect, the page leaving) is dropped.
    let attempt = 0
    // What `api` calls this page's connection, and what the live side calls
    // it in cursors.
    let connectionId = connectionName
    let cursorName: string | null = null
    // What the last ticket let this connection hear, and the documents it
    // was asked to name.
    let hears: AccessSets | null = null
    let ticketDocuments = ''
    let ticketTimer: number | undefined
    let watchTimer: number | undefined
    let watchSoon = false
    let renewing = false
    let renewAgain = false
    let typingTimer: number | undefined
    const typingSentAt = new Map<string, number>()
    const recentIds = new Set<string>()
    const recentOrder: string[] = []
    const pendingDeltas: Record<string, Record<string, string>> = {}
    const streamRunIds: Record<string, Record<string, string>> = {}
    const invalidationTimers = new Map<string, number>()
    let workItemQueue: Promise<void> = Promise.resolve()

    const remember = (eventId: string) => {
      if (recentIds.has(eventId)) return false
      recentIds.add(eventId)
      recentOrder.push(eventId)
      if (recentOrder.length > MAX_RECENT_EVENT_IDS) {
        const oldest = recentOrder.shift()
        if (oldest) recentIds.delete(oldest)
      }
      return true
    }

    const context = cacheContext(queryClient)
    // What each event makes stale loads with the connection, not the first
    // paint; an event that beats it waits for it.
    const touchTable = loadTouchTable()
    // A load that fails (or is cut off as the page or a test goes away) is
    // handled where each event awaits it; this keeps it from going unhandled.
    touchTable.catch(() => undefined)

    // Each touch refetches once per burst (handlers/index.ts).
    const invalidate = (touches: readonly Touch[]) => {
      for (const touch of touches) {
        if (invalidationTimers.has(touch.id)) continue
        const timer = window.setTimeout(() => {
          invalidationTimers.delete(touch.id)
          void queryClient.invalidateQueries(touch.filters)
        }, INVALIDATION_DELAY_MS)
        invalidationTimers.set(touch.id, timer)
      }
    }

    const refetchAuthenticatedState = () => {
      for (const touch of RECONNECT) void queryClient.invalidateQueries(touch.filters)
    }

    /** After a gap nothing replayed: everything shown refetches, the one broad refresh. */
    const catchUp = () => {
      refetchAuthenticatedState()
      // Removals sent while the socket was down never arrive: refresh the
      // caches that live outside a project, and older timeline pages.
      refreshMemoryCaches(queryClient)
      setResyncGeneration((generation) => generation + 1)
    }

    const sendNow = (frame: string) => {
      if (socket?.readyState === WebSocket.OPEN) socket.send(frame)
    }

    // Typing shows until the server's `until`; the earliest end prunes.
    const pruneTyping = () => {
      typingTimer = undefined
      const now = Date.now()
      let next = Number.POSITIVE_INFINITY
      setTyping((current) => {
        let changed = false
        const kept: Typing = {}
        for (const [conversationId, typers] of Object.entries(current)) {
          const still = Object.fromEntries(Object.entries(typers).filter(([, until]) => until > now))
          for (const until of Object.values(still)) next = Math.min(next, until)
          if (Object.keys(still).length !== Object.keys(typers).length) changed = true
          if (Object.keys(still).length) kept[conversationId] = Object.keys(still).length === Object.keys(typers).length ? typers : still
        }
        return changed ? kept : current
      })
      if (Number.isFinite(next)) typingTimer = window.setTimeout(pruneTyping, Math.max(next - now, 50))
    }
    const typingStopped = (conversationId: string, accountId: string) =>
      setTyping((current) => {
        if (!current[conversationId]?.[accountId]) return current
        const typers = { ...current[conversationId] }
        delete typers[accountId]
        const next = { ...current }
        if (Object.keys(typers).length) next[conversationId] = typers
        else delete next[conversationId]
        return next
      })

    const sender = send.current
    sender.controls = {
      typing: (conversationId) => {
        const now = Date.now()
        if (now - (typingSentAt.get(conversationId) ?? 0) < TYPING_EVERY_MS) return
        typingSentAt.set(conversationId, now)
        // A courtesy: one that doesn't arrive is said again as they type on.
        void sayTyping(conversationId).catch(() => undefined)
      },
      watch: controls.watch,
      awareness: (document, state) => {
        if (watches.has(documentKey(document))) sendNow(awarenessFrame(document, state))
      },
    }

    const toDocument = (document: DocumentRef, frame: DocumentFrame) => {
      for (const listener of [...(watches.get(documentKey(document))?.listeners ?? [])]) listener(frame)
    }

    const queueDelta = (
      conversationId: string,
      messageId: string,
      runId: string | null,
      delta: string,
    ) => {
      if (runId) {
        const runIds = (streamRunIds[conversationId] ??= {})
        const existingRunId = runIds[messageId]
        if (existingRunId && existingRunId !== runId) return
        runIds[messageId] = runId
      }
      const conversation = (pendingDeltas[conversationId] ??= {})
      conversation[messageId] = `${conversation[messageId] ?? ''}${delta}`
      if (streamFrame !== undefined) return
      streamFrame = window.requestAnimationFrame(() => {
        const batch = { ...pendingDeltas }
        for (const key of Object.keys(pendingDeltas)) delete pendingDeltas[key]
        streamFrame = undefined
        setStreams((current) => {
          const next = { ...current }
          for (const [id, messages] of Object.entries(batch)) {
            next[id] = coalesceDeltaBatch(next[id] ?? {}, messages)
          }
          return next
        })
      })
    }

    /**
     * An agent's answer as it is written. Frames are taken in together, once
     * a painted frame. When words before one are missing (this browser came
     * late, or lost a frame) the whole answer is read again.
     */
    const heardReplies = () => {
      if (replyFrame !== undefined) window.cancelAnimationFrame(replyFrame)
      replyFrame = undefined
      const frames = pendingReplies.splice(0)
      const gaps = new Set<string>()
      live.update((state) => {
        let replies = state.replies
        for (const frame of frames) {
          const heardOne = hear(replies, frame, Date.now())
          replies = heardOne.replies
          if (heardOne.gap) gaps.add(frame.requestId)
          else gaps.delete(frame.requestId)
        }
        return replies === state.replies ? state : { ...state, replies }
      })
      for (const requestId of gaps) readReply(requestId)
    }
    const queueReply = (frame: LiveFrame) => {
      pendingReplies.push(frame)
      // A page in the background paints nothing: take them in anyway.
      if (pendingReplies.length >= MAX_WAITING_REPLIES) heardReplies()
      else if (replyFrame === undefined) replyFrame = window.requestAnimationFrame(heardReplies)
    }
    const readReply = (requestId: string) => {
      if (readingReplies.has(requestId)) return
      readingReplies.add(requestId)
      const mine = attempt
      callOp('reply_work_get', { requestId }, { retries: 0 })
        .then((work) => {
          if (disposed || mine !== attempt || work.status !== 'claimed') return
          live.update((state) => ({ ...state, replies: setRight(state.replies, { ...work, steps: parseSteps(work.steps) }, Date.now()) }))
        })
        // The next frame asks again; the finished answer comes as a message.
        .catch(() => undefined)
        .finally(() => window.setTimeout(() => readingReplies.delete(requestId), REREAD_REPLY_MS))
    }

    const clearMessageStream = (
      conversationId: string,
      messageId: string,
    ) => {
      const pending = pendingDeltas[conversationId]
      if (pending) {
        delete pending[messageId]
        if (Object.keys(pending).length === 0) delete pendingDeltas[conversationId]
      }
      const runIds = streamRunIds[conversationId]
      if (runIds) {
        delete runIds[messageId]
        if (Object.keys(runIds).length === 0) delete streamRunIds[conversationId]
      }
      setStreams((current) => {
        const conversation = current[conversationId]
        if (!conversation?.[messageId]) return current
        const next = { ...current }
        const remaining = { ...conversation }
        delete remaining[messageId]
        if (Object.keys(remaining).length === 0) delete next[conversationId]
        else next[conversationId] = remaining
        return next
      })
    }

    const clearRunStreams = (conversationId: string, runId: string) => {
      const runIds = streamRunIds[conversationId]
      if (!runIds) return
      const messageIds = Object.entries(runIds)
        .filter(([, candidateRunId]) => candidateRunId === runId)
        .map(([messageId]) => messageId)
      if (messageIds.length === 0) return
      const pending = pendingDeltas[conversationId]
      for (const messageId of messageIds) {
        if (pending) delete pending[messageId]
        delete runIds[messageId]
      }
      if (pending && Object.keys(pending).length === 0) {
        delete pendingDeltas[conversationId]
      }
      if (Object.keys(runIds).length === 0) delete streamRunIds[conversationId]
      setStreams((current) => {
        const conversation = current[conversationId]
        if (!conversation) return current
        const remaining = { ...conversation }
        for (const messageId of messageIds) delete remaining[messageId]
        const next = { ...current }
        if (Object.keys(remaining).length === 0) delete next[conversationId]
        else next[conversationId] = remaining
        return next
      })
    }

    const resetStreams = () => {
      if (streamFrame !== undefined) {
        window.cancelAnimationFrame(streamFrame)
        streamFrame = undefined
      }
      for (const key of Object.keys(pendingDeltas)) delete pendingDeltas[key]
      for (const key of Object.keys(streamRunIds)) delete streamRunIds[key]
      setStreams(NO_STREAMS)
      // What was missed isn't sent again: the timeline has the answers so far.
      pendingReplies.length = 0
      live.update((state) => (state.replies === NO_REPLIES ? state : { ...state, replies: NO_REPLIES }))
    }

    const watched = () => [...watches.keys()].slice(0, MAX_WATCHED)

    /**
     * Asks `api` for a ticket. With a position heard before, the answer
     * brings what was missed after it (through the same handlers as live
     * events), or says it was too far back and everything shown refetches.
     * `wanted` says whether the caller still wants the answer.
     */
    const ask = async (wanted: () => boolean): Promise<LiveTicket> => {
      const documents = watched()
      const query = { documents, connection: connectionId }
      ticketDocuments = documents.join(',')
      if (position === null) return askTicket(query)
      for (;;) {
        const answer = await askResume(position, query)
        // An answer nobody is waiting for any more (signed out, another
        // account, a newer attempt) changes nothing: the cache its events
        // would touch may be someone else's by now.
        if (!wanted()) throw new Error('obsolete')
        for (const wire of answer.events) {
          const frame = parseServerFrame(wire)
          if (frame?.type === 'event') heard(frame)
        }
        if (answer.resync) {
          // Too far back (or a log that starts over): follow from where the
          // server says, and read everything again.
          position = answer.position
          catchUp()
        } else if (after(answer.position, position)) position = answer.position
        if (!answer.more) return answer
      }
    }

    /** A ticket is in hand: who is online, what it hears, and when to replace it. */
    const took = (ticket: LiveTicket) => {
      connectionId = ticket.connection ?? connectionId
      const presence = Object.fromEntries(ticket.online.map((accountId) => [accountId.toLowerCase(), true]))
      live.update((state) => ({ ...state, presence }))
      // What the last ticket named and this one doesn't is no longer this
      // account's to see: it leaves the cache now.
      if (hears) accessChanged(queryClient, accessBetween(hears, ticket.hears))
      hears = ticket.hears
      if (ticketTimer !== undefined) window.clearTimeout(ticketTimer)
      ticketTimer = window.setTimeout(renew, Math.max(ticket.expiresIn * 1_000 * TICKET_RENEW_AT, TICKET_RETRY_MS))
    }

    /**
     * A new ticket for the open connection: before the last runs out, when
     * the server says it went stale (what this account may see changed), and
     * when the documents on screen changed.
     */
    const renew = () => {
      if (disposed) return
      if (renewing) {
        renewAgain = true
        return
      }
      const current = socket
      const mine = attempt
      if (current?.readyState !== WebSocket.OPEN) return
      renewing = true
      const again = () => {
        if (ticketTimer !== undefined) window.clearTimeout(ticketTimer)
        ticketTimer = window.setTimeout(renew, TICKET_RETRY_MS)
      }
      ask(() => !disposed && mine === attempt && socket === current)
        .then((ticket) => {
          if (disposed || mine !== attempt || socket !== current) return
          took(ticket)
          if (current.readyState === WebSocket.OPEN) current.send(ticketFrame(ticket.ticket))
        })
        .catch(() => {
          // The server closes a connection whose ticket ran out or stayed
          // stale, and reconnecting asks again; until then, so does this.
          if (!disposed && mine === attempt && socket === current) again()
        })
        .finally(() => {
          renewing = false
          if (!renewAgain) return
          renewAgain = false
          renew()
        })
    }

    // A document that opened is named in a new ticket at once (those that
    // opened together, in one), so its changes start arriving; one that
    // closed can wait a moment, since leaving a page for another closes one
    // and opens the next.
    const renewForWatches = () => {
      if (watched().join(',') !== ticketDocuments) renew()
    }
    watchesChanged.current = (opened) => {
      if (opened) {
        if (watchSoon) return
        watchSoon = true
        queueMicrotask(() => {
          watchSoon = false
          renewForWatches()
        })
      } else if (watchTimer === undefined) {
        watchTimer = window.setTimeout(() => {
          watchTimer = undefined
          renewForWatches()
        }, WATCH_SETTLE_MS)
      }
    }

    const retryLater = () => {
      // A server that asked to be called back (draining, or a resync) isn't a failure.
      const planned = plannedDelay
      plannedDelay = undefined
      if (planned === undefined) reconnectAttempt.current += 1
      setConnection('retrying')
      const delay = planned ?? Math.min(
        1_000 * 2 ** reconnectAttempt.current,
        MAX_RECONNECT_DELAY_MS,
      )
      reconnectTimer = window.setTimeout(connect, delay)
    }

    const connect = () => {
      if (disposed) return
      reconnectTimer = undefined
      setConnection(reconnectAttempt.current === 0 ? 'connecting' : 'retrying')
      const mine = ++attempt
      // One with nowhere to resume from starts at the log's head, so
      // everything shown is read again once it is in; one that resumes heard
      // what it missed.
      const fresh = position === null
      ask(() => !disposed && mine === attempt)
        .then((ticket) => {
          if (disposed || mine !== attempt) return
          took(ticket)
          open(mine, ticket, fresh)
        })
        .catch(() => {
          if (disposed || mine !== attempt) return
          retryLater()
        })
    }

    const open = (mine: number, ticket: LiveTicket, fresh: boolean) => {
      const current = new WebSocket(websocketUrl())
      socket = current
      let ready = false
      current.addEventListener('open', () => {
        if (socket !== current) return
        resetStreams()
        // `hello` with the ticket; the server answers `ready` (after what
        // came between the ticket and now), or refuses and closes.
        current.send(hello(ticket.ticket))
        stopWaitingForReady()
        readyTimer = window.setTimeout(() => {
          readyTimer = undefined
          if (socket === current) current.close()
        }, READY_WAIT_MS)
      })
      current.addEventListener('message', (event) => {
        if (socket !== current) return
        if (typeof event.data !== 'string' || event.data.length > 70_000) return
        let wire: unknown
        try {
          wire = JSON.parse(event.data) as unknown
        } catch {
          return
        }

        // Every frame is protocol 2's; anything else is dropped.
        const frame = parseServerFrame(wire)
        if (!frame) return
        if (frame.type === 'ready') ready = true
        received(current, frame, fresh)
      })
      current.addEventListener('close', (event) => {
        // A socket replaced by reconnectNow closes quietly.
        if (disposed || socket !== current || mine !== attempt) return
        // A connection that was in and is closed over its ticket (it ran
        // out, went stale, or the session signed out) asks `api` at once:
        // the answer is a new ticket, or that the session has ended.
        if (ready && (event as CloseEvent).code === CLOSED_FOR_TICKET) plannedDelay ??= 0
        resetStreams()
        setTyping(() => NO_TYPING)
        live.update((state) => (state.presence === NO_PRESENCE ? state : { ...state, presence: NO_PRESENCE }))
        stopWaitingForReady()
        if (ticketTimer !== undefined) window.clearTimeout(ticketTimer)
        ticketTimer = undefined
        cursorName = null
        retryLater()
      })
    }

    const stopWaitingForReady = () => {
      if (readyTimer !== undefined) window.clearTimeout(readyTimer)
      readyTimer = undefined
    }

    /** A durable event, live or from a resume: where it is in the log, then its handlers. */
    const heard = (frame: Extract<ServerFrame, { type: 'event' }>) => {
      if (after(frame.position, position)) position = frame.position
      const envelope = parseRealtimeEnvelope(frame.event)
      if (envelope) durable(envelope)
    }

    /** A frame from the server. */
    const received = (current: WebSocket, frame: ServerFrame, fresh: boolean) => {
      switch (frame.type) {
        case 'ready':
          if (after(frame.position, position)) position = frame.position
          cursorName = frame.connection
          stopWaitingForReady()
          reconnectAttempt.current = 0
          setConnection('live')
          // A fresh start: the broad refresh, read after the position the
          // ticket starts from. A resume heard what it missed already.
          if (fresh) catchUp()
          // A document opened while this was connecting isn't in the ticket.
          if (watched().join(',') !== ticketDocuments) renew()
          return
        case 'event':
          heard(frame)
          return
        case 'ticket.stale':
          renew()
          return
        case 'ticket.accepted':
          if (frame.position && after(frame.position, position)) position = frame.position
          return
        case 'ticket.expired':
          // The server closes the connection (see the close handler).
          return
        case 'resync':
          // The live side can't vouch for what came after `position` and
          // closes the connection: come straight back, resuming from there
          // through `api` (a resume too far back refetches).
          if (frame.position && after(frame.position, position)) position = frame.position
          plannedDelay = 0
          return
        case 'reconnect':
          // The server is stopping: come back when it says, spread out.
          plannedDelay = frame.afterMs + Math.round(Math.random() * frame.afterMs * 0.5)
          if (current.readyState === WebSocket.OPEN) current.close()
          return
        case 'stream.delta':
          queueDelta(frame.conversationId, frame.messageId, frame.runId, frame.delta)
          return
        case 'reply.live':
          queueReply(frame.reply)
          return
        case 'typing':
          if (frame.until <= Date.now()) return
          setTyping((typing) => ({ ...typing, [frame.conversationId]: { ...typing[frame.conversationId], [frame.accountId]: frame.until } }))
          if (typingTimer === undefined) typingTimer = window.setTimeout(pruneTyping, Math.max(frame.until - Date.now(), 50))
          return
        case 'presence':
          live.update((state) =>
            state.presence[frame.accountId] === frame.online
              ? state
              : { ...state, presence: { ...state.presence, [frame.accountId]: frame.online } },
          )
          return
        case 'awareness':
          // A room hears its own cursors too; a page doesn't draw its own.
          if (frame.connection === cursorName) return
          toDocument(frame.document, { type: 'awareness', connection: frame.connection, accountId: frame.accountId, state: frame.state })
          return
        case 'document.update':
          toDocument(frame.document, { type: 'document.update', generation: frame.generation, version: frame.version, update: frame.update })
          return
        default:
          return
      }
    }

    /**
     * One dispatch order for durable events, live or from a resume: (1) drop
     * repeats, (2) change caches synchronously, so removed text is gone
     * before any fetch, (3) invalidate so everything converges over HTTP.
     */
    const durable = (envelope: RealtimeEnvelope) => {
      if (!remember(envelope.eventId)) return
      const reactions = reactionChange(envelope)
      if (reactions) {
        setReactionUpdates((current) => rememberReactionUpdate(current, reactions))
      }
      const workItem = workItemChange(envelope)
      if (workItem) {
        // One at a time, in event order: a card's neighbours may be moving too.
        // The patch code loads with the first such event; a sign-out while
        // it loads drops the patch rather than touching the next session.
        const generation = currentQueryScopeGeneration()
        workItemQueue = workItemQueue
          .then(() => import('./workItemPatches'))
          .then(({ applyWorkItemChange }) =>
            generation === currentQueryScopeGeneration()
              ? applyWorkItemChange(queryClient, envelope.projectId, workItem)
              : undefined,
          )
          .catch(() => undefined)
      }
      if (modulesChanged(queryClient, envelope)) return
      if (SELF_HANDLED.has(envelope.type) || liveEventRegistered(envelope.type)) {
        // An open board or page fetches what changed itself, and lists
        // (and a collection's records) refetch; that code loads with the
        // first such event.
        void import('./liveDocuments')
          .then(({ documentChanged }) => documentChanged(queryClient, envelope))
          .catch(() => undefined)
        return
      }
      const removedFrom = removedConversationId(envelope)
      if (removedFrom) dropRemovedConversation(queryClient, envelope.projectId, removedFrom)
      const update = messageUpdate(envelope)
      if (update) {
        setMessageUpdates((current) => rememberMessageUpdate(current, update))
        if (update.removed) dropRemovedMessage(queryClient, update)
      }
      const messageId = durableMessageId(envelope)
      const terminalRunId = terminalAgentRunId(envelope)
      if (envelope.conversationId && messageId) {
        clearMessageStream(envelope.conversationId, messageId)
      } else if (envelope.conversationId && terminalRunId) {
        clearRunStreams(envelope.conversationId, terminalRunId)
      }
      void touchTable
        .then(({ touchesFor, announceRunFinished }) => {
          invalidate(touchesFor(envelope, context))
          announceRunFinished(envelope)
        })
        .catch(() => undefined)
      if (update?.removed) refreshMemoryCaches(queryClient)
      // Their message is in: they've stopped typing.
      const author = envelope.type === 'message.created' ? envelope.payload.authorActorId : undefined
      if (envelope.conversationId && typeof author === 'string') typingStopped(envelope.conversationId, author)
    }

    const reconnectNow = () => {
      if (disposed) return
      if (reconnectTimer !== undefined) {
        window.clearTimeout(reconnectTimer)
        reconnectTimer = undefined
      }
      const previous = socket
      socket = undefined
      previous?.close()
      stopWaitingForReady()
      if (ticketTimer !== undefined) window.clearTimeout(ticketTimer)
      ticketTimer = undefined
      reconnectAttempt.current = 0
      connect()
    }

    // The page is going away: its connection stops counting as online now,
    // not when its ticket runs out.
    const left = () => {
      if (connectionId) void sayLeft(connectionId).catch(() => undefined)
    }

    let hiddenAt: number | undefined
    const onVisibilityChange = () => {
      if (document.visibilityState === 'hidden') {
        hiddenAt = Date.now()
        return
      }
      const away = hiddenAt === undefined ? 0 : Date.now() - hiddenAt
      hiddenAt = undefined
      if (socket?.readyState !== WebSocket.OPEN || away > RESUME_RECONNECT_AFTER_MS) reconnectNow()
    }
    const onOnline = () => {
      if (socket?.readyState !== WebSocket.OPEN) reconnectNow()
    }

    connect()
    document.addEventListener('visibilitychange', onVisibilityChange)
    window.addEventListener('online', onOnline)
    window.addEventListener('pagehide', left)
    return () => {
      disposed = true
      left()
      document.removeEventListener('visibilitychange', onVisibilityChange)
      window.removeEventListener('online', onOnline)
      window.removeEventListener('pagehide', left)
      if (reconnectTimer !== undefined) window.clearTimeout(reconnectTimer)
      if (streamFrame !== undefined) window.cancelAnimationFrame(streamFrame)
      if (replyFrame !== undefined) window.cancelAnimationFrame(replyFrame)
      if (typingTimer !== undefined) window.clearTimeout(typingTimer)
      if (ticketTimer !== undefined) window.clearTimeout(ticketTimer)
      if (watchTimer !== undefined) window.clearTimeout(watchTimer)
      stopWaitingForReady()
      sender.controls = NO_LIVE_CONTROLS
      watchesChanged.current = () => undefined
      for (const timer of invalidationTimers.values()) window.clearTimeout(timer)
      socket?.close()
    }
  }, [queryClient, live, watches, controls, connectionName])

  return useMemo(
    () => ({ connection, resyncGeneration, live, controls }),
    [connection, resyncGeneration, live, controls],
  )
}
