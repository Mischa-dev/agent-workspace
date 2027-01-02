import path from 'node:path'

import { expect, test, type Page } from '@playwright/test'

import { screenshotDir, seededValue, storageStatePath, webOrigin } from './environment'
import { agentIn } from './support/acceptance'

// Opportunities: what an agent noticed is on the project's agenda, a person
// moves one on, teaches an agent in private, gives feedback and makes a task.

test.use({ storageState: storageStatePath })

const shoot = async (page: Page, name: string) => {
  if (!process.env.E2E_LOOK) return
  for (const [width, height] of [[1440, 900], [390, 844]] as const) {
    await page.setViewportSize({ width, height })
    // The sidebar slides away on a phone.
    await page.waitForTimeout(500)
    for (const scheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme: scheme })
      // Colors fade from one scheme to the other.
      await page.waitForTimeout(300)
      await page.screenshot({ path: path.join(screenshotDir, `opportunities-${name}-${width}-${scheme}.png`) })
    }
  }
  await page.setViewportSize({ width: 1440, height: 900 })
  await page.emulateMedia({ colorScheme: 'light' })
}

test('an agent’s finds are on the agenda, and a person teaches it, answers it and makes a task', async ({ page, playwright }) => {
  const space = seededValue('E2E_PROJECT_ID')
  await page.goto(`/projects/${space}/opportunities`)
  await expect(page.getByRole('heading', { name: 'Opportunities' })).toBeVisible()
  const bare = await playwright.request.newContext({ baseURL: webOrigin, storageState: { cookies: [], origins: [] } })
  const scout = await agentIn(page, bare, space, 'Scout')
  await scout.done('opportunity_record', {
    spaceId: space,
    title: 'The nightly build has failed three times',
    detail: 'The same browser test times out each night, and nobody has looked at it.',
    why: 'A real failure would go unseen behind it.',
    holder: 'me',
    stage: 'suggested',
    kind: 'fix',
  })
  await scout.done('opportunity_record', {
    spaceId: space,
    title: 'Look at the slow search again after the release',
    holder: 'me',
    stage: 'revisit',
    waitUntil: new Date(Date.now() + 3 * 86_400_000).toISOString(),
  })
  await scout.done('opportunity_record', { spaceId: space, title: 'Two pages describe the same setup steps', holder: 'me', kind: 'idea' })

  // They arrive while the page is open, each in its group.
  const main = page.getByRole('main')
  await expect(main.getByRole('list', { name: 'Suggested' })).toContainText('The nightly build has failed three times')
  await expect(main.getByRole('list', { name: 'Keeping an eye on' })).toContainText('Look at the slow search again')
  await expect(main.getByRole('list', { name: 'Curious about' })).toContainText('Two pages describe the same setup steps')
  await shoot(page, 'agenda')

  await main.getByRole('button', { name: 'The nightly build has failed three times', exact: true }).click()
  await expect(page.getByRole('dialog')).toContainText('A real failure would go unseen behind it.')
  // By name, though it joined after the page opened.
  await expect(page.getByRole('dialog')).toContainText('Scout')
  await shoot(page, 'details')
  await page.getByRole('dialog').getByRole('button', { name: 'Give feedback' }).click()
  await page.getByLabel('Worth bringing up?').selectOption('yes')
  await page.getByLabel('Next time').selectOption('tell_me')
  await shoot(page, 'feedback')
  await page.getByRole('button', { name: 'Send feedback' }).click()
  await expect(page.getByRole('dialog')).toBeHidden()

  // Dismissed, and back again with Undo.
  await main.getByRole('button', { name: 'Actions for Two pages describe the same setup steps' }).click()
  await page.getByRole('menuitem', { name: 'Dismiss' }).click()
  await expect(main.getByText('Two pages describe the same setup steps')).toBeHidden()
  await page.getByRole('button', { name: 'Undo' }).click()
  await expect(main.getByText('Two pages describe the same setup steps')).toBeVisible()

  await main.getByRole('button', { name: 'Actions for The nightly build has failed three times' }).click()
  await page.getByRole('menuitem', { name: 'Make a task' }).click()
  await expect(page.getByText(/^Made [A-Z]+-\d+$/)).toBeVisible()
  await expect(main.getByText('The nightly build has failed three times')).toBeHidden()

  // Teach: the agent finds it on its agenda, private to the two of them.
  await page.getByRole('button', { name: 'Teach', exact: true }).first().click()
  const teach = page.getByRole('dialog', { name: 'Teach' })
  await teach.getByLabel('Who').selectOption(scout.actorId)
  await teach.getByLabel('I wish you’d brought up').fill('Tell me when a review has waited a day')
  await teach.getByLabel('Why it matters').fill('Reviews that wait hold up the release.')
  await shoot(page, 'teach')
  await teach.getByRole('button', { name: 'Teach' }).click()
  await expect(teach).toBeHidden()
  const agenda = await scout.done('opportunity_list', { spaceId: space, origin: 'taught' })
  expect(agenda.opportunities.map((one) => [one.title, one.private])).toEqual([['Tell me when a review has waited a day', true]])

  await main.getByRole('radio', { name: 'Taught' }).or(main.getByRole('button', { name: 'Taught' })).first().click()
  await expect(main.getByText('Tell me when a review has waited a day')).toBeVisible()
  await shoot(page, 'taught')
  await bare.dispose()
})
