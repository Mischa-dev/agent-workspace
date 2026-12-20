import { useQuery } from '@tanstack/react-query'
import { Link } from 'react-router-dom'

import { isApiError } from '../../api/errors'
import { callOp } from '../../api/ops'
import { memoryKeys } from '../keys'
import type { EmbedViewProps } from '../../modules/define'
import { thingLink } from '../../modules/references/thingLinks'
import { EmbedLink, EmbedProblem } from '../../pieces/embeds/parts'
import { retryServerErrors } from '../../pieces/embeds/embedParts'
import { Icon, ListSkeleton } from '../../ui'
import { Markdown } from '../../ui/markdown'
import './embeds.css'

type Excerpt = { title: string; markdown: string; section: boolean; truncated: boolean }

/** One block of a page as it is now; a heading brings everything under it. */
async function readExcerpt(pageId: string, blockId: string): Promise<Excerpt> {
  const one = await callOp('page_blocks_get', { pageId, from: blockId }, { retries: 0 })
  const heading = one.blocks[0]?.type === 'heading'
  const read = heading ? await callOp('page_blocks_get', { pageId, section: blockId }, { retries: 0 }) : one
  return { title: read.title, markdown: read.markdown ?? '', section: heading, truncated: read.truncated === true }
}

/** The block was taken out of the page since the excerpt was made. */
const gone = (error: unknown) => isApiError(error) && (error.code === 'conflict' || error.status === 409)

/**
 * A part of another page shown where it is quoted, as that page has it now
 * (a synced excerpt): the address `…/pages/<id>?block=<block id>`. It loads
 * as whoever reads this page, so someone who can't open the source sees
 * that it is there and nothing of it. What the part itself embeds is shown
 * as links, so an excerpt never opens another inside it.
 */
export default function PageExcerptEmbedView({ href, label, params }: EmbedViewProps) {
  const pageId = params.id ?? ''
  const blockId = params.blockId ?? ''
  const query = useQuery({
    queryKey: memoryKeys.excerpt(pageId, blockId),
    queryFn: () => readExcerpt(pageId, blockId),
    enabled: Boolean(pageId && blockId),
    retry: (count, error) => !gone(error) && retryServerErrors(count, error),
  })
  if (!pageId || !blockId) return <EmbedLink href={href} label={label} />
  if (query.isPending) return <ListSkeleton label={`Loading ${label || 'the excerpt'}`} rows={2} />
  if (!query.data) {
    if (gone(query.error)) {
      return (
        <p className="aw-membed__problem">
          <Icon name="link" size={16} />
          <span>
            This part of <Link to={href}>{label || 'the page'}</Link> was removed there.
          </span>
        </p>
      )
    }
    return <EmbedProblem error={query.error} href={href} label={label || 'The excerpt'} onRetry={() => void query.refetch()} />
  }
  const excerpt = query.data
  return (
    <div className="aw-membed aw-excerpt">
      <Markdown
        className="aw-excerpt__body"
        empty="This part of the page is empty."
        renderEmbed={(embed) => <EmbedLink href={embed.href} label={embed.label} />}
        renderLink={thingLink}
        source={excerpt.markdown}
      />
      <p className="aw-excerpt__from">
        <Icon name="link" size={14} />
        <span>
          From <Link to={href}>{excerpt.title}</Link>
          {excerpt.truncated ? ' (the start of a long part)' : ''}
        </span>
      </p>
    </div>
  )
}
