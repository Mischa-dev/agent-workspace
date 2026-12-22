import { expect, test, type Page } from '@playwright/test'

import { spaceHref } from '../src/app/href'
import { at } from './addresses'
import { storageStatePath } from './environment'
import { freshSpace, look } from './support/review'

// AWD-340: the template library. A budget sheet and a plan page in one
// project are saved as templates from their own menus into the person's
// library; the plan shows the budget's chart, which belongs to that project
// and so stays behind. In another project the library lists them, shows a
// preview with the sheet's formulas marked, and starts a new sheet that
// still calculates and a new page that names the project it is in. At a
// desk and on a phone, light and dark.

test.use({ storageState: storageStatePath })

test.beforeEach(async ({ page }) => {
  await page.addInitScript(() => {
    window.localStorage.setItem('agent-workspace:appearance:v2', JSON.stringify({ theme: 'system', overrides: {}, density: 'comfortable', textSize: 'default' }))
  })
})

/** Saves the open thing as a template into the person's own library, from its menu. */
async function saveAsTemplate(page: Page, menu: string, title: string, shot?: string) {
  await page.getByRole('button', { name: menu }).click()
  await page.getByRole('menuitem', { name: 'Save as template' }).click()
  const dialog = page.getByRole('dialog', { name: `Save “${title}” as a template` })
  await expect(dialog.getByLabel('Template name')).toHaveValue(`${title} template`)
  await dialog.getByLabel('Save to').selectOption({ label: 'My templates' })
  await expect(dialog.getByText('Only you can use it.')).toBeVisible()
  if (shot) await look(page, shot)
  await dialog.getByRole('button', { name: 'Save as template' }).click()
  await expect(dialog).toHaveCount(0)
}

for (const width of [1440, 390] as const) {
  test(`a sheet and a page become templates and start new ones elsewhere at ${width}px`, async ({ page }) => {
    test.setTimeout(240_000)
    await page.setViewportSize({ width, height: width === 390 ? 844 : 900 })
    const errors: string[] = []
    page.on('pageerror', (error) => errors.push(error.message))
    await page.goto('/')
    await expect(page.getByRole('heading', { level: 1 })).toBeVisible()
    const { op, projectId, tag } = await freshSpace(page, 'Planning')
    const elsewhere = await op('space_create', { name: `Launch ${tag}`, key: `LA${tag.toUpperCase()}` })

    const budget = `Budget ${tag}`
    const sheet = await op('sheet_create', {
      projectId,
      name: budget,
      cells: [
        { cell: 'A1', input: 'Item' },
        { cell: 'B1', input: 'Cost' },
        { cell: 'A2', input: 'Venue' },
        { cell: 'B2', input: '4200' },
        { cell: 'A3', input: 'Catering' },
        { cell: 'B3', input: '2810' },
        { cell: 'A4', input: 'Total' },
        { cell: 'B4', input: '=SUM(B2:B3)' },
      ],
    })
    const chart = await op('sheet_chart_set', { sheetId: sheet.id, title: 'Costs', source: 'A1:B3' })
    const plan = `Kickoff ${tag}`
    const note = await op('page_create', {
      projectId,
      title: plan,
      body: `# Kickoff for {{project}}\n\nWritten by {{author}}.\n\n[${budget} · Costs](${spaceHref(projectId, `/sheets/${sheet.id}`)}?chart=${chart.chartId} "embed")\n\n## Agenda\n\n1. Goals\n2. Risks\n`,
    })

    // The sheet's menu saves it as a template; the sheet stays a sheet.
    await page.goto(at(spaceHref(projectId, `/sheets/${sheet.id}`)))
    await expect(page.getByRole('heading', { level: 1, name: budget })).toBeVisible()
    await saveAsTemplate(page, 'Sheet actions', budget, 'template-save')
    await expect(page.getByText(`“${budget} template” saved as a template`)).toBeVisible()
    await expect(page.getByText('This sheet is a template')).toHaveCount(0)

    // The page's menu does the same, and says what stayed behind: the
    // chart belongs to this project, not to the person's own space.
    await page.goto(at(spaceHref(projectId, `/pages/${note.id}`)))
    await expect(page.getByRole('heading', { level: 1, name: plan })).toBeVisible()
    await saveAsTemplate(page, 'More page actions', plan)
    await expect(page.getByText(`“${plan} template” saved as a template`)).toBeVisible()
    await expect(page.getByText('Left out: 1 embed of something in another space.')).toBeVisible()

    // Another project's library: built-in ones, and the person's own.
    await page.goto(at(spaceHref(elsewhere.id, '/docs')))
    await page.getByRole('link', { name: 'Templates' }).click()
    await expect(page.getByRole('heading', { level: 1, name: 'Templates' })).toBeVisible()
    const mine = page.getByRole('region', { name: 'Yours templates' })
    await expect(mine.getByRole('heading', { level: 3, name: `${budget} template` })).toBeVisible()
    await expect(mine.getByRole('heading', { level: 3, name: `${plan} template` })).toBeVisible()
    await expect(page.getByRole('region', { name: 'Built in templates' })).toBeVisible()
    await look(page, 'template-library')

    // Words narrow it.
    await page.getByRole('searchbox', { name: 'Find a template' }).fill(`budget ${tag}`)
    await expect(mine.getByRole('heading', { level: 3 })).toHaveCount(1)
    await expect(page.getByRole('region', { name: 'Built in templates' })).toHaveCount(0)

    // The preview shows the first cells, with the formula marked.
    await page.getByRole('button', { name: `Preview ${budget} template` }).click()
    const preview = page.getByRole('dialog', { name: `${budget} template` })
    const total = preview.getByRole('cell', { name: '7010' })
    await expect(total).toBeVisible()
    await expect(total).toHaveAttribute('title', '=SUM(B2:B3)')
    await look(page, 'template-preview')

    // Starting from it makes a sheet here that still calculates.
    await preview.getByRole('button', { name: 'Use this template' }).click()
    const starting = page.getByRole('dialog', { name: `Start from ${budget} template` })
    await starting.getByLabel('Name').fill(`Launch budget ${tag}`)
    await starting.getByRole('button', { name: 'Create sheet' }).click()
    await expect(page.getByRole('heading', { level: 1, name: `Launch budget ${tag}` })).toBeVisible()
    await expect(page).toHaveURL(new RegExp(`/sheets/`))
    await expect(page.getByText('7,010').first()).toBeVisible()
    await expect(page.getByText('This sheet is a template')).toHaveCount(0)

    // The page template fills in the project it lands in, and holds no
    // trace of the chart that stayed behind.
    await page.goto(at(spaceHref(elsewhere.id, '/templates')))
    await page.getByRole('button', { name: `Use ${plan} template` }).click()
    await page.getByRole('dialog', { name: `Start from ${plan} template` }).getByRole('button', { name: 'Create page' }).click()
    await expect(page.getByRole('heading', { name: `Kickoff for Launch ${tag}` })).toBeVisible()
    await expect(page.getByText(budget)).toHaveCount(0)

    // The template itself opens as a sheet that says what it is.
    await page.goto(at(spaceHref(elsewhere.id, '/templates')))
    await page.getByRole('button', { name: `Preview ${budget} template` }).click()
    await page.getByRole('dialog', { name: `${budget} template` }).getByRole('link', { name: 'Open the template' }).click()
    await expect(page.getByText('This sheet is a template.')).toBeVisible()
    await look(page, 'template-sheet')

    expect(errors).toEqual([])
  })
}
