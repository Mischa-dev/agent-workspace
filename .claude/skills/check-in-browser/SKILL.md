---
name: check-in-browser
description: Use when a change to the Agent Workspace web app needs looking at in a real browser, such as checking a page renders, taking light and dark screenshots, or walking a flow on a phone-sized screen.
---

# Check a change in a real browser

The Playwright setup in `apps/web/e2e` starts the real server built from this
tree against a throwaway PostgreSQL database, seeds a user and a project, and
signs in. Use it rather than starting servers by hand.

## Run it

In a Claude Code or Codex cloud session (after `tools/cloud/setup.sh`):

```bash
cargo build -p agent-workspace-server --bin agent-workspace-server
E2E_DATABASE_BASE=postgres://agent_workspace:agent_workspace@127.0.0.1:5432 \
PLAYWRIGHT_CHROMIUM_EXECUTABLE=/opt/pw-browsers/chromium \
corepack pnpm test:e2e
```

Never run `playwright install` in a cloud session; Chromium is already there.
Elsewhere, `apps/web/e2e/README.md` says what's needed.

## Look at one page

Write a throwaway spec, say `apps/web/e2e/my-check.spec.ts`, and delete it
before committing. `look` (`apps/web/e2e/support/done.ts`) opens the page at
1440 and 390 px, light and dark, and saves the four screenshots to
`apps/web/e2e-output/screenshots/done/`:

```ts
import { expect, test } from '@playwright/test'
import { seededValue, storageStatePath } from './environment'
import { look } from './support/done'

test.use({ storageState: storageStatePath })

test('the page renders', async ({ page }) => {
  await look(page, `/projects/${seededValue('E2E_PROJECT_ID')}/pages`, 'my-check')
  await expect(page.getByRole('heading', { name: 'Pages' })).toBeVisible()
})
```

Run it alone with the same variables and
`corepack pnpm --filter @agent-workspace/web exec playwright test my-check`,
then read the PNGs.

For a live feature, open a second browser context as another person, and
drive an agent with `asAgent(request, token).call(operation, input)` to
watch its change arrive.

## What to look for

New pages must pass `docs/frontend/polish-checklist.md`: loading, empty,
error, keyboard and phone states. New pages go in lazy chunks; the initial
load is capped (`corepack pnpm check:assets` runs the budget).
