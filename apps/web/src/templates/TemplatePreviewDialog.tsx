import { useQuery } from '@tanstack/react-query'

import type { TemplateEntry } from '../api/generated/operations'
import { callOp } from '../api/ops'
import { PageEmbed } from '../memory/embeds/PageEmbed'
import { useTheme } from '../theme/themeContext'
import { Button, ButtonLink, Dialog, ErrorState, ListSkeleton } from '../ui'
import { Markdown } from '../ui/markdown/Markdown'
import { isDarkPreset } from '../whiteboards/api'
import { KIND_WORDS, libraryHeading, templateHref, templateKeys, templateSummary, templateTitle } from './model'

/** The corner of a sheet a preview shows. */
const CORNER = { columns: 8, rows: 12, range: 'A1:H12' }
const COLUMN_NAMES = 'ABCDEFGH'.split('')

type Preview =
  | { kind: 'page'; body: string }
  | { kind: 'whiteboard'; picture: string; width: number; height: number }
  | { kind: 'sheet'; cells: Map<string, { shown: string; formula: string | null; number: boolean }>; tab: string }

async function read(entry: TemplateEntry, dark: boolean): Promise<Preview | null> {
  if (!entry.spaceId) return null
  switch (entry.kind) {
    case 'page': {
      const page = await callOp('page_get', { pageId: entry.id }, { retries: 0 })
      return { kind: 'page', body: page.body }
    }
    case 'whiteboard': {
      const drawn = await callOp('whiteboard_render', { whiteboardId: entry.id, dark, format: 'svg' }, { retries: 0 })
      return { kind: 'whiteboard', picture: drawn.svg ?? '', width: drawn.width, height: drawn.height }
    }
    case 'sheet': {
      const sheet = await callOp('sheet_get', { projectId: entry.spaceId, sheet: entry.id, range: CORNER.range }, { retries: 0 })
      const cells = new Map((sheet.cells ?? []).map((cell) => [cell.cell, { shown: cell.display ?? (cell.value == null ? '' : String(cell.value)), formula: cell.formula ?? null, number: typeof cell.value === 'number' }]))
      return { kind: 'sheet', cells, tab: sheet.tab }
    }
    case 'artifact':
      return null
  }
}

/**
 * A look at a template before starting from it: a page's text, a board's
 * drawing, the first corner of a sheet with its formulas marked, an
 * artifact as its viewers see it. It is read as the person looking, so it
 * shows nothing they couldn't open.
 */
export function TemplatePreviewDialog({ entry, onClose, onUse, pageNoun }: { entry: TemplateEntry; onClose: () => void; onUse?: () => void; pageNoun: string }) {
  const { shownPreset } = useTheme()
  const dark = isDarkPreset(shownPreset)
  const words = KIND_WORDS[entry.kind]
  const title = templateTitle(entry.title)
  const href = templateHref(entry)
  const saved = Boolean(entry.spaceId)
  const query = useQuery({
    queryKey: templateKeys.drawing(entry.kind, entry.id, entry.version, dark),
    queryFn: () => read(entry, dark),
    enabled: saved && entry.kind !== 'artifact',
    retry: false,
  })
  const preview = query.data
  const inputs = entry.inputs && typeof entry.inputs === 'object' ? Object.keys((entry.inputs as { properties?: Record<string, unknown> }).properties ?? {}) : []

  return (
    <Dialog
      description={[
        entry.kind === 'page' ? pageNoun : words.label,
        libraryHeading(entry.library, entry.spaceName),
        entry.library === 'built_in' ? null : `version ${entry.version}`,
      ]
        .filter(Boolean)
        .join(' · ')}
      footer={
        <>
          <Button onClick={onClose}>Close</Button>
          {href ? <ButtonLink to={href}>Open the template</ButtonLink> : null}
          {onUse ? (
            <Button onClick={onUse} variant="primary">
              Use this template
            </Button>
          ) : null}
        </>
      }
      onClose={onClose}
      open
      title={title}
      width={760}
    >
      {entry.summary && entry.kind !== 'page' ? <p className="aw-template-preview__summary">{entry.summary}</p> : null}
      {!saved && entry.kind === 'page' ? <p className="aw-template-preview__summary">{templateSummary(entry.summary) || 'A built-in layout with headings to fill in.'}</p> : null}
      {!saved && entry.kind === 'whiteboard' ? <p className="aw-template-preview__summary">A built-in board with its frames and notes laid out.</p> : null}
      {!saved && inputs.length > 0 ? <p className="aw-template-preview__summary">It is filled with: {inputs.join(', ')}.</p> : null}
      {saved && entry.kind === 'artifact' && href ? (
        <div className="aw-template-preview__frame">
          <PageEmbed href={href} label={title} />
        </div>
      ) : null}
      {query.isFetching && !preview ? <ListSkeleton label={`Loading ${title}`} rows={4} /> : null}
      {query.isError ? <ErrorState error={query.error} onRetry={() => void query.refetch()} title="The preview didn’t load" /> : null}
      {preview?.kind === 'page' ? (
        <div className="aw-template-preview__page">
          <Markdown empty="This template is empty." renderEmbed={(embed) => <PageEmbed href={embed.href} label={embed.label} />} source={preview.body} />
        </div>
      ) : null}
      {preview?.kind === 'whiteboard' ? (
        <div className="aw-template-preview__board">
          <img alt={`The whiteboard “${title}”`} height={preview.height} src={`data:image/svg+xml;charset=utf-8,${encodeURIComponent(preview.picture)}`} width={preview.width} />
        </div>
      ) : null}
      {preview?.kind === 'sheet' ? (
        <div className="aw-template-preview__sheet">
          <table aria-label={`The first cells of ${preview.tab}`}>
            <thead>
              <tr>
                <th scope="col" />
                {COLUMN_NAMES.map((name) => (
                  <th key={name} scope="col">
                    {name}
                  </th>
                ))}
              </tr>
            </thead>
            <tbody>
              {Array.from({ length: CORNER.rows }, (_, row) => (
                <tr key={row}>
                  <th scope="row">{row + 1}</th>
                  {COLUMN_NAMES.map((name) => {
                    const cell = preview.cells.get(`${name}${row + 1}`)
                    return (
                      <td className={[cell?.formula ? 'aw-template-preview__formula' : '', cell?.number ? 'aw-template-preview__number' : ''].join(' ').trim() || undefined} key={name} title={cell?.formula ?? undefined}>
                        {cell?.shown ?? ''}
                      </td>
                    )
                  })}
                </tr>
              ))}
            </tbody>
          </table>
          <p className="aw-template-preview__note">The first cells of “{preview.tab}”. Underlined cells are formulas, kept as formulas in what you start.</p>
        </div>
      ) : null}
    </Dialog>
  )
}
