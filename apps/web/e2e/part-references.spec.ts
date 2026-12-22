import { expect, test } from '@playwright/test'

import { spaceHref } from '../src/app/href'
import { at } from './addresses'
import { storageStatePath } from './environment'
import { freshSpace, look } from './support/review'

// AWD-340: a sheet knows which of its charts and named ranges are shown
// elsewhere. A page shows the budget's chart and links its named range; the
// sheet names both beside them, lists the page under "Referenced in" with
// what it shows, and asks before either is removed.

test.use({ storageState: storageStatePath, deviceScaleFactor: 2 })

test.beforeEach(async ({ page }) => {
  await page.addInitScript(() => {
    window.localStorage.setItem(
      'agent-workspace:appearance:v2',
      JSON.stringify({ theme: 'system', overrides: {}, density: 'comfortable', textSize: 'default' }),
    )
  })
})

for (const width of [1440, 390] as const) {
  test(`A sheet says where its chart and range are shown before one is removed at ${width}px`, async ({ page }) => {
    test.setTimeout(120_000)
    await page.setViewportSize({ width, height: width === 390 ? 844 : 900 })
    const errors: string[] = []
    page.on('pageerror', (error) => errors.push(error.message))
    await page.goto('/')
    await expect(page.getByRole('heading', { level: 1 })).toBeVisible()
    const { op, projectId, tag, workspace } = await freshSpace(page, 'Budget review')

    const sheet = await op('sheet_create', {
      projectId,
      name: `Budget ${tag}`,
      cells: [
        { cell: 'A1', input: 'Item' }, { cell: 'B1', input: 'Cost' },
        { cell: 'A2', input: 'Rent' }, { cell: 'B2', input: '1200' },
        { cell: 'A3', input: 'Power' }, { cell: 'B3', input: '80' },
      ],
    })
    const chart = await op('sheet_chart_set', { sheetId: sheet.id, title: 'Costs by item', source: 'A1:B3' })
    await op('sheet_range_set', { sheetId: sheet.id, name: 'Totals', range: 'B2:B3' })
    const address = spaceHref(projectId, `/sheets/${sheet.id}`, workspace)
    await op('page_create', {
      projectId,
      title: `Review ${tag}`,
      body: `Costs this month:\n\n[Budget · Costs by item](${address}?chart=${chart.chartId} "embed")\n\nSee [the totals](${address}?name=Totals) too.\n`,
    })

    await page.goto(at(`/projects/${projectId}/sheets/${sheet.id}`))
    await expect(page.getByRole('heading', { level: 1, name: `Budget ${tag}` })).toBeVisible()

    // The charts: the page that shows one is named beside it, and removing asks first.
    await page.getByRole('button', { name: 'Sheet actions' }).click()
    await page.getByRole('menuitem', { name: 'Charts (1)' }).click()
    const charts = page.getByRole('dialog', { name: 'Charts' })
    await expect(charts.getByText('Shown in')).toBeVisible()
    await expect(charts.getByRole('link', { name: `Review ${tag}` })).toBeVisible()
    await charts.getByRole('button', { name: 'Remove Costs by item' }).click()
    await expect(charts.getByRole('alert')).toContainText(`Costs by item is shown in Review ${tag}. It will show nothing there once it’s removed.`)
    await look(page, 'chart-shown-elsewhere')
    await charts.getByRole('button', { name: 'Keep it' }).click()
    await expect(charts.getByRole('alert')).toHaveCount(0)
    await expect(charts.getByRole('heading', { name: 'Costs by item' })).toBeVisible()
    await charts.getByRole('contentinfo').getByRole('button', { name: 'Close' }).click()

    // The named ranges, and "Referenced in" saying what the page shows.
    await page.getByRole('button', { name: 'Sheet actions' }).click()
    await page.getByRole('menuitem', { name: 'Named ranges and links (1)' }).click()
    const ranges = page.getByRole('dialog', { name: 'Named ranges and links' })
    await expect(ranges.getByText('Shown in')).toBeVisible()
    await expect(ranges.getByText('Page · shows chart “Costs by item” and range “Totals”')).toBeVisible()
    await look(page, 'range-shown-elsewhere')
    await ranges.getByRole('button', { name: 'Remove', exact: true }).click()
    await expect(ranges.getByRole('alert')).toContainText(`Totals is shown in Review ${tag}.`)
    await ranges.getByRole('button', { name: 'Remove anyway' }).click()
    await expect(ranges.getByText('This sheet has no named ranges yet.')).toBeVisible()
    // The page still links the sheet, and is told the range is gone.
    await expect(ranges.getByText('Page · shows chart “Costs by item” and a named range that is gone')).toBeVisible()
    await look(page, 'range-removed')

    expect(errors).toEqual([])
  })
}
