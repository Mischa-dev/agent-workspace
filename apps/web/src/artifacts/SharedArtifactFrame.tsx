import { useEffect, useMemo, useRef, useState } from 'react'

import { answer, frameLook, HOST_INTERFACE, isHello, MARK, MIN_FRAME_HEIGHT, parseRequest, requestBudget, type BridgeHost } from './bridge'
import './artifacts.css'

const START_HEIGHT = 480

function notShared(): never {
  throw Object.assign(new Error('A shared view shows the design on its own, without the workspace behind it.'), { code: 'not_shared' })
}

/**
 * An artifact's design as a share link opens it: the same frame that can do
 * nothing but run its own scripts, with nothing behind it. Whoever holds a
 * link is nobody in the workspace, so the design is told it has no data, no
 * polls and no place to send anything, and every request for them is
 * refused here, without asking the server.
 */
export function SharedArtifactFrame({ design, title, url }: { design: number; title: string; url: string }) {
  const frame = useRef<HTMLIFrameElement | null>(null)
  const port = useRef<MessagePort | null>(null)
  const [height, setHeight] = useState(START_HEIGHT)
  // The design says hello once, so the connection outlives a new title.
  const named = useRef(title)
  useEffect(() => {
    named.current = title
  }, [title])
  const host = useMemo<BridgeHost>(
    () => ({
      // The answer a design gets for data its viewer can’t read: whoever holds a link reads none of it.
      read: async (name) => ({ name, state: 'unavailable', truncated: false }),
      stateGet: async () => null,
      stateSet: async () => notShared(),
      respond: async () => notShared(),
      vote: async () => notShared(),
      polls: async () => [],
      open: async () => notShared(),
      resize: async (asked) => {
        setHeight(asked)
        return { height: asked }
      },
    }),
    [],
  )

  useEffect(() => {
    const hello = (event: MessageEvent) => {
      const target = frame.current?.contentWindow
      // Only the frame this page made is heard, whatever a message claims.
      if (!target || event.source !== target || !isHello(event.data)) return
      port.current?.close()
      const channel = new MessageChannel()
      const budget = requestBudget()
      channel.port1.onmessage = (message: MessageEvent) => {
        const request = parseRequest(message.data)
        if (!request) return
        void answer(host, request, budget).then((reply) => channel.port1.postMessage(reply))
      }
      port.current = channel.port1
      target.postMessage(
        {
          mark: MARK,
          type: 'port',
          info: { interface: HOST_INTERFACE, title: named.current, revision: design, ...frameLook(), bindings: [], channels: [], polls: [], state: null, collecting: false },
        },
        '*',
        [channel.port2],
      )
    }
    window.addEventListener('message', hello)
    return () => {
      window.removeEventListener('message', hello)
      port.current?.close()
      port.current = null
    }
  }, [design, host])

  // It follows the theme the reader's device picks while it is open.
  useEffect(() => {
    const observer = new MutationObserver(() => {
      const { theme, tokens } = frameLook()
      port.current?.postMessage({ event: 'theme', value: theme, tokens })
    })
    observer.observe(document.documentElement, { attributes: true, attributeFilter: ['data-theme', 'style'] })
    return () => observer.disconnect()
  }, [])

  return (
    <div className="aw-artifact-frame" data-device="fit">
      <iframe
        allow=""
        className="aw-artifact-frame__window"
        ref={frame}
        referrerPolicy="no-referrer"
        sandbox="allow-scripts"
        src={url}
        style={{ height: Math.max(height, MIN_FRAME_HEIGHT) }}
        title={title}
      />
    </div>
  )
}
