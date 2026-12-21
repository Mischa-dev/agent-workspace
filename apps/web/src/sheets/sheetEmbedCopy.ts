// "Keep a copy here" for a sheet shown in a page (AWD-340): the values of
// the range as they read now, or the chart as a picture. Read with the
// access of whoever makes the copy; the page then holds it by itself.
import { isApiError } from '../api/errors'
import { callOp } from '../api/ops'
import type { EmbedCopy, EmbedParams } from '../modules/define'
import { countLabel } from '../ui'
import { getSheet } from './api'
import { cellKey, cellMap, columnName, display, parseRange, type Range } from './sheetModel'

/** The most a copy takes: a page is for reading, not for holding a sheet. */
const ROWS = 200
const COLUMNS = 20

/** The sheet where its address says, or where it is now when it moved to another space since (as the embed shows it). */
async function sheetNow(projectId: string, sheetId: string, tabId: string) {
  try {
    return { body: await getSheet(projectId, sheetId, tabId), projectId }
  } catch (error) {
    if (!isApiError(error) || error.status !== 404) throw error
    const home = await callOp('thing_get', { kind: 'sheet', id: sheetId }, { retries: 0 }).catch(() => null)
    const movedTo = home?.thing.spaceId
    if (!movedTo || movedTo === projectId) throw error
    return { body: await getSheet(movedTo, sheetId, tabId), projectId: movedTo }
  }
}

export default async function sheetEmbedCopy(params: EmbedParams): Promise<EmbedCopy> {
  const sheetId = params.sheetId ?? ''
  if (params.chart) {
    const chart = await callOp('sheet_chart_get', { sheetId, chartId: params.chart }, { retries: 0 })
    if (!chart.found || !chart.svg) throw new Error(chart.problem ?? 'The sheet no longer has that chart.')
    return { kind: 'picture', from: chart.title || 'a chart', svg: chart.svg, name: `${chart.title || 'Chart'}.png` }
  }
  const found = await sheetNow(params.projectId ?? '', sheetId, params.tabId ?? '')
  const projectId = found.projectId
  let body = found.body
  const named = params.name ? body.ranges.find((entry) => entry.name.toLowerCase() === params.name?.toLowerCase()) : null
  if (params.name && !named) throw new Error(`${body.sheet.name} has no range called “${params.name}” any more.`)
  if (named && named.tabId !== body.tab) body = await getSheet(projectId, sheetId, named.tabId)
  const tab = body.tabs.find((entry) => entry.id === body.tab) ?? null
  const asked = named ? parseRange(named.range) : params.range ? parseRange(params.range) : null
  const whole: Range = { top: 1, left: 1, bottom: Math.max(tab?.rows ?? 0, 1), right: Math.max(tab?.columns ?? 0, 1) }
  const area = asked ?? whole
  const shown: Range = { ...area, bottom: Math.min(area.bottom, area.top + ROWS - 1), right: Math.min(area.right, area.left + COLUMNS - 1) }
  const cells = cellMap(body.cells)
  const text = (row: number, column: number) => display(cells.get(cellKey(row, column)))
  // The tab's frozen header names the columns when the range starts with it, as the embed shows it.
  const headed = Boolean(tab && tab.frozenRows > 0 && shown.top === 1 && shown.bottom > 1)
  const columns = Array.from({ length: shown.right - shown.left + 1 }, (_, index) => shown.left + index)
  const first = shown.top + (headed ? 1 : 0)
  const rows = Array.from({ length: shown.bottom - first + 1 }, (_, index) => columns.map((column) => text(first + index, column)))
  const left = [area.bottom > shown.bottom ? countLabel(area.bottom - shown.bottom, 'more row') : '', area.right > shown.right ? countLabel(area.right - shown.right, 'more column') : ''].filter(Boolean)
  return {
    kind: 'table',
    from: named ? `${body.sheet.name} · ${named.name}` : body.sheet.name,
    header: columns.map((column) => (headed && text(1, column)) || columnName(column)),
    rows,
    cut: left.length ? `${left.join(' and ')} stayed in the sheet` : undefined,
  }
}
