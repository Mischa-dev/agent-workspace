import { useQuery } from '@tanstack/react-query'
import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from 'react'
import { createPortal } from 'react-dom'
import { useNavigate } from 'react-router-dom'

import type { ArtifactDependency } from '../api/generated/operations'
import { callOp } from '../api/ops'
import { thingHref } from '../app/thingHref'
import { DocumentSkeleton, EmptyState, ErrorState } from '../ui'
import { answer, frameLook as look, HOST_INTERFACE, isHello, MARK, MIN_FRAME_HEIGHT, parseRequest, requestBudget, type BridgeHost } from './bridge'
import { artifactKeys } from './keys'
import { onArtifactSignal } from './signals'

export type Device = 'fit' | 'tablet' | 'phone'

const DEVICE_WIDTH: Record<Device, number | null> = { fit: null, tablet: 820, phone: 390 }
const START_HEIGHT = 480

/**
 * A frame out of its neighbour's reach. Frames on one page can find each
 * other through the page's list of them and send messages; one in a shadow
 * tree isn't on that list, so two designs side by side don't know of each
 * other. Everything else about the frame is as it is anywhere.
 */
function Apart({ children }: { children: ReactNode }) {
  const [root, setRoot] = useState<ShadowRoot | null>(null)
  const host = useCallback((node: HTMLDivElement | null) => {
    if (node) setRoot(node.shadowRoot ?? node.attachShadow({ mode: 'open' }))
  }, [])
  return (
    <div className="aw-artifact-frame__apart" ref={host}>
      {root ? createPortal(children, root) : null}
    </div>
  )
}

/**
 * One design of an artifact, shown in a frame that can do nothing but run its
 * own scripts: the files come from the content site with a pass made for this
 * viewer, and the bundle reaches the workspace only by the requests answered
 * here, for this artifact and this design.
 */
export function ArtifactFrame({
  artifactId,
  beside = false,
  dependencies,
  device = 'fit',
  label,
  revision,
  state,
  title,
}: {
  artifactId: string
  /** Shown next to another design: it fills the height it is given, neither can reach the other, and neither can take the page away. */
  beside?: boolean
  dependencies: ArtifactDependency[]
  device?: Device
  /** The frame's name, where the title alone could mean two frames. */
  label?: string
  revision: number
  /** `frameState(artifact)`: a frame is opened afresh, with a new pass, when this changes. */
  state: string
  title: string
}) {
  const frame = useRef<HTMLIFrameElement | null>(null)
  const port = useRef<MessagePort | null>(null)
  const [height, setHeight] = useState<number | null>(null)
  const navigate = useNavigate()
  // A pass is one viewer's, for one design, and is never kept: opening the artifact again makes another.
  const started = useQuery({
    queryKey: artifactKeys.view(artifactId, revision, state),
    queryFn: ({ signal }) => callOp('artifact_view_start', { artifactId, revision }, { signal, retries: 0 }),
    staleTime: Infinity,
    gcTime: 0,
    refetchOnWindowFocus: false,
    refetchOnReconnect: false,
  })
  const depend = useRef(dependencies)
  useEffect(() => {
    depend.current = dependencies
  }, [dependencies])
  // The bundle says hello once, so the connection must outlive a rename:
  // the title is read when the port is handed over, never a reason to redo it.
  const named = useRef(title)
  useEffect(() => {
    named.current = title
  }, [title])

  const host = useMemo<BridgeHost>(() => {
    const data = (bindings: string[]) => callOp('artifact_data_get', { artifactId, revision, bindings }, { retries: 0 })
    return {
      read: async (name) => {
        const found = (await data([name])).bindings.find((binding) => binding.name === name)
        if (!found) throw Object.assign(new Error('This artifact’s design declares no such data.'), { code: 'not_declared' })
        return found
      },
      stateGet: async (key) => (await data([])).state?.[key] ?? null,
      stateSet: (key, value) => callOp('artifact_state_set', { artifactId, key, value }),
      respond: async (channel, payload) => {
        const sent = await callOp('artifact_response_send', { artifactId, revision, channel, payload })
        return { channel: sent.channel }
      },
      vote: async (poll, choice) => (await callOp('artifact_vote_set', { artifactId, revision, poll, choice })).poll,
      polls: async () => (await data([])).polls,
      open: async (name) => {
        const source = depend.current.find((dependency) => dependency.name === name)
        if (!source) throw Object.assign(new Error('This artifact’s design declares no such data.'), { code: 'not_declared' })
        const href = thingHref(source.kind, source.thingId)
        if (!beside) {
          await navigate(href)
          return { opened: true }
        }
        // Going there would end the comparison and what was typed in both: a tab of its own, and only for a
        // click. The browser counts one anywhere on the page, so this design has to be where it was made.
        const root = frame.current?.getRootNode() as Document | ShadowRoot | undefined
        if (!navigator.userActivation?.isActive || root?.activeElement !== frame.current) {
          throw Object.assign(new Error('Next to another artifact this opens in a new tab, and only after a click.'), { code: 'needs_click' })
        }
        const tab = window.open(href, '_blank')
        if (!tab) throw Object.assign(new Error('The browser didn’t allow a new tab.'), { code: 'blocked' })
        tab.opener = null
        return { opened: true }
      },
      resize: async (asked) => {
        setHeight(asked)
        return { height: asked }
      },
    }
  }, [artifactId, beside, navigate, revision])

  const connect = useCallback(
    async (target: Window) => {
      const info = await callOp('artifact_data_get', { artifactId, revision, bindings: [] }, { retries: 0 })
      // The frame may have gone, or loaded something else, while that was read.
      if (frame.current?.contentWindow !== target) return
      port.current?.close()
      const channel = new MessageChannel()
      const budget = requestBudget()
      channel.port1.onmessage = (event: MessageEvent) => {
        const request = parseRequest(event.data)
        if (!request) return
        void answer(host, request, budget).then((reply) => channel.port1.postMessage(reply))
      }
      port.current = channel.port1
      // The frame's document has an origin of its own that can't be named, so
      // the port goes to the window this viewer made and to nothing else.
      target.postMessage(
        {
          mark: MARK,
          type: 'port',
          info: {
            interface: HOST_INTERFACE,
            title: named.current,
            revision,
            ...look(),
            bindings: depend.current.map((dependency) => ({ name: dependency.name, state: dependency.state })),
            channels: info.channels.map((channel) => channel.channel),
            polls: info.polls,
            state: info.state ?? null,
            collecting: info.collecting,
          },
        },
        '*',
        [channel.port2],
      )
    },
    [artifactId, host, revision],
  )

  useEffect(() => {
    const hello = (event: MessageEvent) => {
      const target = frame.current?.contentWindow
      // Only the frame this viewer made is heard, whatever a message claims.
      if (!target || event.source !== target || !isHello(event.data)) return
      void connect(target).catch(() => undefined)
    }
    window.addEventListener('message', hello)
    return () => {
      window.removeEventListener('message', hello)
      port.current?.close()
      port.current = null
    }
  }, [connect])

  // What the bundle reads may have changed: it is told to ask again.
  useEffect(
    () =>
      onArtifactSignal((change) => {
        const mine = 'artifactId' in change ? change.artifactId === artifactId : depend.current.some((dependency) => dependency.thingId === change.sheetId)
        if (mine) port.current?.postMessage({ event: 'data', value: null })
      }),
    [artifactId],
  )

  // It follows the theme the viewer picks while it is open.
  useEffect(() => {
    const observer = new MutationObserver(() => {
      const { theme, tokens } = look()
      port.current?.postMessage({ event: 'theme', value: theme, tokens })
    })
    observer.observe(document.documentElement, { attributes: true, attributeFilter: ['data-theme', 'style'] })
    return () => observer.disconnect()
  }, [])

  if (started.isPending) return <DocumentSkeleton label={`Loading ${title}`} />
  if (started.isError) return <ErrorState error={started.error} onRetry={() => void started.refetch()} title="The artifact didn’t open" />
  const url = started.data.contentUrl
  if (!url) {
    return started.data.unavailable === 'archived' ? (
      <EmptyState icon="archive" title="This artifact is archived">
        Restore it to open it again. Its designs and source can still be read.
      </EmptyState>
    ) : (
      <EmptyState icon="artifact" title="This server can’t show artifacts yet">
        Artifacts are shown from a separate content address, and this server has none set. Whoever runs it can add one; until then the designs and source
        can still be read.
      </EmptyState>
    )
  }
  const shown = {
    allow: '',
    ref: frame,
    referrerPolicy: 'no-referrer',
    sandbox: 'allow-scripts',
    src: url,
    title: label ?? title,
  } as const
  if (beside) {
    return (
      <div className="aw-artifact-frame aw-artifact-frame--beside">
        <Apart>
          {/* The page's stylesheets don't reach in here; its tokens do. */}
          <iframe
            {...shown}
            style={{ display: 'block', width: '100%', height: height ?? '100%', minHeight: '100%', border: 0, background: 'var(--content-bg)', colorScheme: 'inherit' }}
          />
        </Apart>
      </div>
    )
  }
  const width = DEVICE_WIDTH[device]
  return (
    <div className="aw-artifact-frame" data-device={device}>
      <iframe {...shown} className="aw-artifact-frame__window" style={{ height: Math.max(height ?? START_HEIGHT, MIN_FRAME_HEIGHT), width: width ?? undefined }} />
    </div>
  )
}
