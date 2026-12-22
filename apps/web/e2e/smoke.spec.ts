import { expect, test, type Response } from '@playwright/test'

import { seeded, seededValue } from './environment'

// The flows that many parallel PRs could break without any unit test noticing.
// Each one runs in a fresh, signed-out browser.

test('signs in with a password and lands on Home', async ({ page }) => {
  await page.goto('/')
  await expect(page).toHaveURL(/\/sign-in/)
  await expect(page.getByRole('heading', { name: 'Sign in' })).toBeVisible()

  await page.getByLabel('Username').fill(seeded.loginName)
  await page.getByLabel('Password').fill(seededValue('E2E_PASSWORD'))
  await page.getByRole('button', { name: 'Sign in' }).click()

  await expect(page).toHaveURL(/\/home$/)
  await expect(page.getByRole('heading', { name: new RegExp(`^(Welcome|Good \\w+), ${seeded.displayName.split(' ')[0]}$`) })).toBeVisible()
  // Projects are listed; which ones depends on what other specs opened last.
  await expect(
    page.getByRole('navigation', { name: 'Sidebar' }).locator('[data-project]').first(),
  ).toBeVisible()
})

test('rejects a wrong password', async ({ page }) => {
  await page.goto('/sign-in')
  await page.getByLabel('Username').fill(seeded.loginName)
  await page.getByLabel('Password').fill('not-the-right-password')
  await page.getByRole('button', { name: 'Sign in' }).click()
  await expect(page.getByRole('alert').first()).toBeVisible()
  await expect(page).toHaveURL(/\/sign-in/)
})

test('creates a task and moves it across the board', async ({ page }) => {
  const title = `Smoke task ${Date.now()}`

  await page.goto('/sign-in')
  await page.getByLabel('Username').fill(seeded.loginName)
  await page.getByLabel('Password').fill(seededValue('E2E_PASSWORD'))
  await page.getByRole('button', { name: 'Sign in' }).click()
  await expect(page).toHaveURL(/\/home$/)

  // Into the project and its tasks, the way a person would get there.
  // The sidebar reopens the last place this person was in the Project, which
  // another spec may have left on its settings, so start from the channel.
  await page.goto(`/projects/${seededValue('E2E_PROJECT_ID')}/channels/${seededValue('E2E_CHANNEL_ID')}`)
  await page.getByRole('navigation', { name: 'Sidebar' }).locator(`[data-project="${seededValue('E2E_PROJECT_ID')}"]`).getByRole('link', { name: 'Tasks', exact: true }).click()
  await expect(page.getByRole('heading', { name: 'Tasks', exact: true })).toBeVisible()

  await page.getByRole('button', { name: 'New task' }).first().click()
  const dialog = page.getByRole('dialog', { name: 'New task' })
  await dialog.getByLabel('Title').fill(title)
  await dialog.getByLabel('Type').selectOption({ label: 'Task' })
  await dialog.getByRole('button', { name: 'Create task' }).click()

  // Creating opens the new item in the task panel beside the list; the URL
  // carries it, so the panel survives a reload or a shared link.
  await expect(page).toHaveURL(/[?&]task=[^&]+/)
  const heading = page.getByRole('heading', { name: new RegExp(`^${seeded.projectKey}-\\d+: ${title}$`) })
  await expect(heading).toHaveCount(1)
  // Its key is the Project key plus a number. Read it off the panel, since
  // the seeded item sits on the same board.
  const key = (await heading.textContent())?.split(':')[0]
  expect(key).toMatch(new RegExp(`^${seeded.projectKey}-\\d+$`))

  await page.goto(`/projects/${seededValue('E2E_PROJECT_ID')}/work-items`)
  await page.getByRole('radiogroup', { name: 'View' }).getByRole('radio', { name: 'Board' }).click()
  await expect(page).toHaveURL(/view=board/)
  const board = page.getByRole('region', { name: 'Task board' })
  const column = (name: string) => board.getByRole('region', { name, exact: true })
  const card = (name: string) => column(name).getByRole('listitem', { name: `${key} ${title}` })

  // New items start in Backlog.
  await expect(card('Backlog')).toBeVisible()

  // Each move saves with its own request; the board shows it before then.
  const moves: Response[] = []
  page.on('response', (response) => {
    // A board move is a task_update with the status it moves to.
    if (response.request().method() === 'POST' && /\/ops\/task_update$/.test(new URL(response.url()).pathname)) {
      moves.push(response)
    }
  })

  // Move with the keyboard: Space picks the card up, an arrow carries it to
  // the next column, Space drops it. Backlog → Ready.
  // Each step waits for the board's screen-reader announcement, as a person
  // would wait to see the card lift and move.
  const announced = (text: string | RegExp) => expect(page.getByText(text, { exact: true })).toBeAttached()
  await card('Backlog').focus()
  await page.keyboard.press('Space')
  await announced(`Picked up ${key}. Arrow keys move it, Space drops it, Escape puts it back.`)
  await page.keyboard.press('ArrowRight')
  // Other specs (live-streams) leave tasks in Ready on the same board, so the card can land below them.
  await announced(/^Ready, position \d+\.$/)
  await page.keyboard.press('Space')
  await expect(card('Ready')).toBeVisible()
  await expect(card('Backlog')).toHaveCount(0)

  // And by dragging the card: Ready → In Progress.
  await card('Ready').dragTo(column('In Progress'), { steps: 10 })
  await expect(card('In Progress')).toBeVisible()
  await expect(card('Ready')).toHaveCount(0)

  // Both moves saved, the second right behind the first, before anything
  // reloads: a reload mid-request would cancel the save it's checking.
  await expect.poll(() => moves.map((response) => response.status())).toEqual([200, 200])

  // The move is stored on the server, not just shown: it survives a reload.
  await page.reload()
  await expect(card('In Progress')).toBeVisible()
})
