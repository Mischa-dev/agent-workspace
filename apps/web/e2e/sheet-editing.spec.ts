import { expect, test, type Page } from '@playwright/test'

import { at } from './addresses'
import { storageStatePath } from './environment'
import { freshSpace, look } from './support/review'

// AWD-340: editing a sheet the way a spreadsheet is edited. The formula bar
// and the cell are one edit; a click or a drag on the grid writes a
// reference into a formula that waits for one; the corner of the selection
// drags a fill that carries series on; and a fill or a paste is one change
// to the sheet, with formulas following their cells.

test.use({ storageState: storageStatePath, deviceScaleFactor: 2 })

test.beforeEach(async ({ page }) => {
  await page.addInitScript(() => {
    window.localStorage.setItem(
      'agent-workspace:appearance:v2',
      JSON.stringify({ theme: 'system', overrides: {}, density: 'comfortable', textSize: 'default' }),
    )
  })
})

/** A cell of the grid by row and column, found by the row's own number. */
const cell = (page: Page, row: number, column: number) =>
  page
    .locator('.aw-grid__table tr')
    .filter({ has: page.locator(`th.aw-grid__rowhead:text-is("${row}")`) })
    .locator('td')
    .nth(column - 1)

test('A formula is typed in the bar or the cell, pointed at with the mouse, and filled down as one change', async ({ page }) => {
  test.setTimeout(120_000)
  await page.setViewportSize({ width: 1440, height: 900 })
  const errors: string[] = []
  page.on('pageerror', (error) => errors.push(error.message))
  await page.goto('/')
  await expect(page.getByRole('heading', { level: 1 })).toBeVisible()
  const { op, projectId, tag } = await freshSpace(page, 'Sheet editing')
  const sheet = await op('sheet_create', {
    projectId,
    name: `Plan ${tag}`,
    cells: [
      { cell: 'A1', input: 'Week' }, { cell: 'B1', input: 'Cost' }, { cell: 'C1', input: 'Tax' },
      { cell: 'A2', input: 'Week 1' }, { cell: 'B2', input: '100' },
      { cell: 'A3', input: 'Week 2' }, { cell: 'B3', input: '120' },
    ],
  })
  await page.goto(at(`/projects/${projectId}/sheets/${sheet.id}`))
  await expect(page.getByRole('heading', { level: 1, name: `Plan ${tag}` })).toBeVisible()
  const bar = page.locator('[data-sheet-formula]')
  await expect(cell(page, 3, 2)).toHaveText('120')

  // In the cell: "=" waits for a reference, and a click on B2 writes it.
  await cell(page, 2, 3).click()
  await page.keyboard.type('=')
  const editor = page.locator('.aw-grid__editor')
  await expect(editor).toBeFocused()
  await cell(page, 2, 2).click()
  await expect(editor).toHaveValue('=B2')
  await expect(editor).toBeFocused()
  // The bar shows the same edit as it is typed.
  await expect(bar).toHaveValue('=B2')
  await expect(cell(page, 2, 2)).toHaveClass(/is-pointed/)
  await page.keyboard.type('*0.2')
  await page.keyboard.press('Enter')
  await expect(cell(page, 2, 3)).toHaveText('20')

  // In the bar: the cell shows what is typed there, and a drag writes a range.
  await cell(page, 3, 4).click()
  await bar.click()
  await page.keyboard.type('=SUM(')
  await expect(editor).toHaveValue('=SUM(')
  await cell(page, 2, 2).hover()
  await page.mouse.down()
  await cell(page, 3, 2).hover()
  await expect(bar).toHaveValue('=SUM(B2:B3')
  await expect(bar).toBeFocused()
  await look(page, 'sheet-pointing-a-range')
  await page.mouse.up()
  await page.keyboard.type(')')
  await page.keyboard.press('Enter')
  await expect(cell(page, 3, 4)).toHaveText('220')
  // Escape leaves a cell as it was.
  await cell(page, 3, 4).click()
  await bar.click()
  await page.keyboard.type('+1')
  await page.keyboard.press('Escape')
  await expect(bar).toHaveValue('=SUM(B2:B3)')
  await page.keyboard.press('Delete')
  await expect(cell(page, 3, 4)).toHaveText('')

  // Fill: A2:C3 dragged down to row 6 carries the weeks and costs on and moves the formula, in one change.
  await cell(page, 3, 3).click()
  await page.keyboard.type('=B3*0.2')
  await page.keyboard.press('Enter')
  await expect(cell(page, 3, 3)).toHaveText('24')
  await cell(page, 2, 1).click()
  await cell(page, 3, 3).click({ modifiers: ['Shift'] })
  const handle = page.locator('.aw-grid__fill')
  await expect(handle).toHaveCount(1)
  const sent = page.waitForRequest((request) => request.method() === 'POST' && request.url().endsWith('/changes'))
  await handle.hover()
  await page.mouse.down()
  await cell(page, 5, 2).hover()
  await cell(page, 6, 2).hover()
  await expect(cell(page, 6, 1)).toHaveClass(/is-filling/)
  await look(page, 'sheet-fill-drag')
  await page.mouse.up()
  const body = (await sent).postDataJSON() as { changes: { type: string; rows: string[][] }[] }
  expect(body.changes).toHaveLength(1)
  expect(body.changes[0].type).toBe('block')
  expect(body.changes[0].rows).toEqual([
    ['Week 3', '140', '=B4*0.2'],
    ['Week 4', '160', '=B5*0.2'],
    ['Week 5', '180', '=B6*0.2'],
  ])
  await expect(cell(page, 6, 1)).toHaveText('Week 5')
  await expect(cell(page, 6, 2)).toHaveText('180')
  await expect(cell(page, 6, 3)).toHaveText('36')

  // Fill down from the keyboard: the row above, copied with its formula moved.
  await cell(page, 7, 2).click()
  await page.keyboard.type('200')
  await page.keyboard.press('Enter')
  await cell(page, 7, 3).click()
  await page.keyboard.press('ControlOrMeta+d')
  await expect(cell(page, 7, 3)).toHaveText('40')
  await expect(bar).toHaveValue('=B7*0.2')

  // Copy one formula and paste it over a column: every cell gets it, moved to its own row.
  await cell(page, 2, 3).click()
  await page.keyboard.press('ControlOrMeta+c')
  await cell(page, 2, 5).click()
  await cell(page, 4, 5).click({ modifiers: ['Shift'] })
  await page.keyboard.press('ControlOrMeta+v')
  await cell(page, 4, 5).click()
  await expect(bar).toHaveValue('=D4*0.2')
  await look(page, 'sheet-filled')

  expect(errors).toEqual([])
})

test('A block becomes a table with a name and a type for each column', async ({ page }) => {
  test.setTimeout(120_000)
  await page.setViewportSize({ width: 1440, height: 900 })
  const errors: string[] = []
  page.on('pageerror', (error) => errors.push(error.message))
  await page.goto('/')
  await expect(page.getByRole('heading', { level: 1 })).toBeVisible()
  const { op, projectId, tag } = await freshSpace(page, 'Sheet tables')
  const rows = [
    ['Item', 'Status', 'Cost', 'Paid'],
    ['Rent', 'Open', '1200', 'TRUE'],
    ['Power', 'Done', '80', 'FALSE'],
    ['Water', 'Open', '45', 'FALSE'],
    ['Net', 'Done', '60', 'TRUE'],
  ]
  const sheet = await op('sheet_create', { projectId, name: `Bills ${tag}`, blocks: [{ cell: 'A1', rows }] })
  await page.goto(at(`/projects/${projectId}/sheets/${sheet.id}`))
  await expect(page.getByRole('heading', { level: 1, name: `Bills ${tag}` })).toBeVisible()
  await expect(cell(page, 5, 3)).toHaveText('60')

  // One cell selected: the table is everything the tab holds, each column typed by its cells.
  await page.getByRole('button', { name: 'Format', exact: true }).click()
  await page.getByRole('menuitem', { name: 'Format as a table' }).click()
  const dialog = page.getByRole('dialog', { name: 'Format as a table' })
  await expect(dialog.getByLabel('Cells')).toHaveValue('A1:D5')
  await expect(dialog.getByLabel('Type of Item')).toHaveValue('text')
  await expect(dialog.getByLabel('Type of Status')).toHaveValue('list')
  await expect(dialog.getByLabel('Choices for Status')).toHaveValue('Open, Done')
  await expect(dialog.getByLabel('Type of Cost')).toHaveValue('number')
  await expect(dialog.getByLabel('Type of Paid')).toHaveValue('checkbox')
  // Room for what comes later, and a name of its own.
  await dialog.getByLabel('Cells').fill('A1:D40')
  await dialog.getByLabel('Name').fill('Bills')
  await look(page, 'sheet-table-dialog')
  await dialog.getByRole('button', { name: 'Make table' }).click()
  await expect(dialog).toHaveCount(0)

  // The header is bold and stays put, Paid is a checkbox and Status a dropdown.
  await expect(cell(page, 2, 4).getByRole('checkbox')).toBeChecked()
  await expect(cell(page, 3, 2)).toHaveClass(/has-choices/)
  // A cost that isn't a number is refused, and the cell keeps what it had.
  await cell(page, 2, 3).click()
  await page.keyboard.type('lots')
  await page.keyboard.press('Enter')
  await expect(page.getByText('That change wasn’t saved')).toBeVisible()
  await expect(cell(page, 2, 3)).toHaveText('1,200')
  // A new row under the others takes the same types.
  await cell(page, 6, 4).getByRole('checkbox').check()
  await expect(cell(page, 6, 4).getByRole('checkbox')).toBeChecked()
  // The table is a named range of the sheet.
  await page.getByRole('button', { name: 'Sheet actions' }).click()
  await page.getByRole('menuitem', { name: 'Named ranges and links (1)' }).click()
  const ranges = page.getByRole('dialog', { name: 'Named ranges and links' })
  await expect(ranges.getByText('Bills', { exact: true })).toBeVisible()
  await expect(ranges.getByText('Sheet1!A1:D40')).toBeVisible()
  await ranges.getByRole('contentinfo').getByRole('button', { name: 'Close' }).click()
  await look(page, 'sheet-table')

  // A summary of the table: cost by status, as a table, with the columns offered by their headers.
  await page.getByRole('button', { name: 'Sheet actions' }).click()
  await page.getByRole('menuitem', { name: 'Charts', exact: true }).click()
  const charts = page.getByRole('dialog', { name: 'Charts' })
  await charts.getByRole('button', { name: 'Add a chart' }).click()
  await charts.getByLabel('Title').fill('Cost by status')
  await charts.getByLabel('Cells').fill('Bills')
  await charts.getByLabel('Draw as').selectOption('table')
  await expect(charts.getByRole('checkbox', { name: 'Summarize the rows first' })).toBeChecked()
  await charts.getByLabel('Group by').selectOption('Status')
  await charts.getByLabel('Split across').selectOption('Paid')
  await charts.getByLabel('Of', { exact: true }).selectOption('Cost')
  await charts.getByRole('button', { name: 'Add chart' }).click()
  const summary = charts.getByRole('table', { name: 'Cost by status' })
  await expect(summary.getByRole('row').nth(0)).toHaveText(/Status\s*FALSE\s*TRUE\s*Total/)
  await expect(summary.getByRole('row', { name: /^Done/ })).toHaveText(/Done\s*80\s*60\s*140/)
  await expect(summary.getByRole('row', { name: /^Open/ })).toHaveText(/Open\s*45\s*1,200\s*1,245/)
  await expect(summary.getByRole('row', { name: /^Total/ })).toHaveText(/Total\s*125\s*1,260\s*1,385/)
  await look(page, 'sheet-summary')
  // The same summary as bars: one bar a status.
  await charts.getByRole('button', { name: 'Change Cost by status' }).click()
  await expect(charts.getByLabel('Group by')).toHaveValue('Status')
  await charts.getByLabel('Draw as').selectOption('bar')
  await charts.getByLabel('Split across').selectOption('')
  await charts.getByRole('button', { name: 'Save chart' }).click()
  await expect(charts.getByRole('table', { name: 'Cost by status' })).toHaveCount(0)
  await expect(charts.getByRole('list', { name: 'sum of Cost' })).toBeVisible()
  await look(page, 'sheet-summary-bars')

  expect(errors).toEqual([])
})
