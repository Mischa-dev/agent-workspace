import { useEffect } from 'react'

import { Button, EmptyState, IconButton, Row, RowList, SidePanel, showToast } from '../ui'
import { frameHref, stepFrame, type BoardFrame } from './frames'

function copyFrameLink(whiteboardId: string, frame: BoardFrame) {
  const address = new URL(frameHref(whiteboardId, frame.id), window.location.origin)
  navigator.clipboard.writeText(address.toString()).then(
    () => showToast({ tone: 'success', title: 'Link copied', description: 'It opens the board on this frame. Embed it in a page to show the frame there.' }),
    () => showToast({ tone: 'danger', title: 'The link wasn’t copied.' }),
  )
}

/**
 * The board's frames as a list (AWD-340): choose one to bring it into view,
 * copy its link, or present them one after another.
 */
export function FramesPanel({
  frames,
  onClose,
  onPresent,
  onShow,
  whiteboardId,
}: {
  frames: readonly BoardFrame[]
  onClose: () => void
  onPresent: (frameId: string) => void
  onShow: (frameId: string) => void
  whiteboardId: string
}) {
  return (
    <SidePanel
      actions={
        frames.length ? (
          <Button icon="play" onClick={() => onPresent(frames[0].id)} size="sm" variant="primary">
            Present
          </Button>
        ) : null
      }
      className="aw-wb__frames"
      onClose={onClose}
      title="Frames"
    >
      {frames.length ? (
        <RowList flat label="Frames">
          {frames.map((frame, index) => (
            <Row
              actions={
                <>
                  <IconButton icon="play" label={`Present from ${frame.name}`} onClick={() => onPresent(frame.id)} size="sm" />
                  <IconButton icon="link" label={`Copy link to ${frame.name}`} onClick={() => copyFrameLink(whiteboardId, frame)} size="sm" />
                </>
              }
              key={frame.id}
              leading={<span className="aw-wb__frame-number">{index + 1}</span>}
              title={
                <button className="aw-wb__frame-name" onClick={() => onShow(frame.id)} type="button">
                  {frame.name}
                </button>
              }
            />
          ))}
        </RowList>
      ) : (
        <EmptyState icon="whiteboard" title="No frames yet">
          Draw a frame around part of the board with the frame tool (F). Frames show here to jump to, link to and present.
        </EmptyState>
      )}
    </SidePanel>
  )
}

/**
 * The controls while presenting: the frame shown, a step back and forward,
 * and the way out. The arrow keys, Page Up and Down and the space bar step
 * too, and Escape ends it.
 */
export function PresentBar({
  current,
  frames,
  onEnd,
  onShow,
}: {
  current: string
  frames: readonly BoardFrame[]
  onEnd: () => void
  onShow: (frameId: string) => void
}) {
  const index = frames.findIndex((frame) => frame.id === current)
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.altKey || event.ctrlKey || event.metaKey) return
      const by = ['ArrowRight', 'ArrowDown', 'PageDown', ' '].includes(event.key) ? 1 : ['ArrowLeft', 'ArrowUp', 'PageUp'].includes(event.key) ? -1 : 0
      if (event.key === 'Escape') {
        event.preventDefault()
        onEnd()
      } else if (by) {
        event.preventDefault()
        event.stopPropagation()
        const next = stepFrame(frames, current, by)
        if (next && next.id !== current) onShow(next.id)
      }
    }
    // Before the canvas reads the key: an arrow there would scroll the board.
    window.addEventListener('keydown', onKey, true)
    return () => window.removeEventListener('keydown', onKey, true)
  }, [current, frames, onEnd, onShow])
  const step = (by: 1 | -1) => {
    const next = stepFrame(frames, current, by)
    if (next && next.id !== current) onShow(next.id)
  }
  return (
    <div aria-label="Presentation" className="aw-wb__present" role="toolbar">
      <IconButton disabled={index <= 0} icon="arrow-left" label="Previous frame" onClick={() => step(-1)} size="sm" />
      <span aria-live="polite" className="aw-wb__present-where">
        <strong>{frames[index]?.name ?? 'This frame is gone'}</strong>
        <span>
          {index >= 0 ? index + 1 : '–'} of {frames.length}
        </span>
      </span>
      <IconButton disabled={index < 0 || index >= frames.length - 1} icon="arrow-right" label="Next frame" onClick={() => step(1)} size="sm" />
      <Button onClick={onEnd} size="sm">
        End
      </Button>
    </div>
  )
}
