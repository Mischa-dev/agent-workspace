import { useQuery } from '@tanstack/react-query'
import { Link } from 'react-router-dom'

import { callOp } from '../api/ops'
import type { EmbedViewProps } from '../modules/define'
import { retryServerErrors } from '../pieces/embeds/embedParts'
import { EmbedLink, EmbedProblem } from '../pieces/embeds/parts'
import { useTheme } from '../theme/themeContext'
import { Icon, ListSkeleton } from '../ui'
import { isDarkPreset } from './api'
import { whiteboardKeys } from './keys'
import './boardEmbed.css'

type FramePicture = { title: string; name: string; picture: string; width: number; height: number } | { title: string; gone: true }

/** The frame as the board has it now: its name, and a picture of it and what sits in it. */
async function readFrame(whiteboardId: string, frameId: string, dark: boolean): Promise<FramePicture> {
  const board = await callOp('whiteboard_get', { whiteboardId, elementIds: [frameId] }, { retries: 0 })
  const frame = board.elements.find((element) => element.id === frameId && (element.type === 'frame' || element.type === 'magicframe'))
  if (!frame) return { title: board.whiteboard.title, gone: true }
  const drawn = await callOp('whiteboard_render', { whiteboardId, elementIds: [frameId], dark, format: 'svg' }, { retries: 0 })
  return { title: board.whiteboard.title, name: frame.name?.trim() || 'Frame', picture: drawn.svg ?? '', width: drawn.width, height: drawn.height }
}

/**
 * One frame of a whiteboard shown in a page (AWD-340), as the board has it
 * now: the address `/whiteboards/<id>?frame=<frame id>`. It loads as whoever
 * reads the page, so someone who can't open the board sees that it is there
 * and nothing of it. The frame is a picture: nothing in the drawing runs or
 * loads anything.
 */
export default function BoardFrameEmbedView({ href, label, params }: EmbedViewProps) {
  const whiteboardId = params.id ?? ''
  const frameId = params.frame ?? ''
  const { shownPreset } = useTheme()
  const dark = isDarkPreset(shownPreset)
  const query = useQuery({
    queryKey: whiteboardKeys.frame(whiteboardId, frameId, dark),
    queryFn: () => readFrame(whiteboardId, frameId, dark),
    enabled: Boolean(whiteboardId && frameId),
    retry: retryServerErrors,
  })
  if (!whiteboardId || !frameId) return <EmbedLink href={href} label={label} />
  if (query.isPending) return <ListSkeleton label={`Loading ${label || 'the frame'}`} rows={2} />
  if (!query.data) return <EmbedProblem error={query.error} href={href} label={label || 'The frame'} onRetry={() => void query.refetch()} />
  const frame = query.data
  if ('gone' in frame) {
    return (
      <p className="aw-membed__problem">
        <Icon name="link" size={16} />
        <span>
          This frame was removed from <Link to={href.split('?')[0]}>{frame.title}</Link>.
        </span>
      </p>
    )
  }
  return (
    <figure className="aw-membed aw-board-frame">
      <Link aria-label={`Open ${frame.name} on ${frame.title}`} className="aw-board-frame__picture" to={href}>
        <img alt={`The frame “${frame.name}”`} height={frame.height} src={`data:image/svg+xml;charset=utf-8,${encodeURIComponent(frame.picture)}`} width={frame.width} />
      </Link>
      <figcaption className="aw-board-frame__from">
        <Icon name="whiteboard" size={14} />
        <span>
          {frame.name}, from <Link to={href}>{frame.title}</Link>
        </span>
      </figcaption>
    </figure>
  )
}
