import { defineConfig, devices } from '@playwright/test'

import { outputRoot, ports, serverOrigin, webOrigin } from './e2e/environment'

const built = process.env.E2E_STATIC_DIST

// Browser smoke tests: a few real flows against a throwaway server. See e2e/README.md.
export default defineConfig({
  testDir: './e2e',
  // The UI tour has its own config and seed (playwright.tour.config.ts).
  testIgnore: ['tour/**'],
  outputDir: `${outputRoot}/test-results`,
  globalSetup: './e2e/global-setup.ts',
  // One seeded User and Project shared by every spec, so run them in order.
  workers: 1,
  fullyParallel: false,
  forbidOnly: Boolean(process.env.CI),
  // A flaky pass is a failure (P0.3): no retries, here or in CI.
  retries: 0,
  timeout: 60_000,
  expect: { timeout: 10_000 },
  reporter: [
    ['list'],
    ['html', { outputFolder: `${outputRoot}/report`, open: 'never' }],
    // Per-test times, which tools/ci/e2e_shard.py balances CI's shards by.
    ['json', { outputFile: `${outputRoot}/results.json` }],
    ['./e2e/support/owners-reporter.ts'],
  ],
  use: {
    baseURL: webOrigin,
    trace: 'retain-on-failure',
    screenshot: 'only-on-failure',
    launchOptions: {
      // For machines whose Chromium isn't Playwright's own build (NixOS, a
      // preinstalled browser): PLAYWRIGHT_CHROMIUM_EXECUTABLE=/path/to/chrome.
      executablePath: process.env.PLAYWRIGHT_CHROMIUM_EXECUTABLE || undefined,
    },
  },
  projects: [
    { name: 'chromium', testIgnore: ['tour/**', 'done/**'], use: { ...devices['Desktop Chrome'] } },
    // W1.35: the test for "done" (e2e/done/), at a desktop and on a phone. Items
    // not built yet are fixme, with the owning workstreams as an annotation.
    { name: 'desktop', testMatch: 'done/**/*.spec.ts', use: { ...devices['Desktop Chrome'], viewport: { width: 1440, height: 900 } } },
    { name: 'phone', testMatch: 'done/**/*.spec.ts', use: { ...devices['Pixel 7'] } },
  ],
  webServer: {
    // The build CI just made (E2E_STATIC_DIST) or Vite's dev server, either
    // one proxying /api to the server the global setup starts.
    command: `node ./node_modules/vite/bin/vite.js ${built ? `preview --outDir ${built}` : ''} --host 127.0.0.1 --port ${ports.web} --strictPort`,
    url: webOrigin,
    env: { AGENT_WORKSPACE_API_PROXY_TARGET: serverOrigin },
    reuseExistingServer: false,
    timeout: 120_000,
  },
})
