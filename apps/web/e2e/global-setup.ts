import { spawn, spawnSync, type ChildProcess } from 'node:child_process'
import { randomBytes, randomUUID } from 'node:crypto'
import { createWriteStream, existsSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs'
import os from 'node:os'
import path from 'node:path'

import { request, type APIRequestContext } from '@playwright/test'

import {
  outputRoot,
  ports,
  seeded,
  serverBinary,
  serverOrigin,
  staticOrigin,
  storageStatePath,
  webOrigin,
} from './environment'
import { startWorkOsStandIn, workOsStandIn } from './workos-stand-in'

/**
 * Prepares a fresh database, creates the first User through the real
 * `bootstrap-admin` command, starts the built server, and seeds a Project with
 * a channel through the public API. Returns the teardown.
 */
export default async function globalSetup() {
  const databaseBase = (process.env.E2E_DATABASE_BASE ?? process.env.CI_DATABASE_BASE ?? '').replace(/\/+$/, '')
  if (!databaseBase) {
    throw new Error(
      'Set E2E_DATABASE_BASE to a PostgreSQL URL without a database, e.g. postgres://user:pass@127.0.0.1:5432',
    )
  }
  if (!existsSync(serverBinary)) {
    throw new Error(
      `No server binary at ${serverBinary}. Run \`cargo build -p agent-workspace-server\` or set E2E_SERVER_BINARY.`,
    )
  }
  // A server left running by an earlier run would answer the health check and
  // every request after it, and turn down this run's password.
  if (await answers(`${serverOrigin}/health/ready`)) {
    throw new Error(
      `A server is already listening at ${serverOrigin}, probably left running by an earlier run. ` +
        'Stop it, or set E2E_SERVER_PORT to another port.',
    )
  }
  const databaseName = process.env.E2E_DATABASE_NAME ?? 'aw_e2e'
  if (!/^aw_e2e[a-z0-9_]*$/.test(databaseName)) {
    throw new Error('E2E_DATABASE_NAME must start with aw_e2e and use only a-z, 0-9 and _')
  }

  mkdirSync(outputRoot, { recursive: true })
  const runtimeRoot = mkdtempSync(path.join(os.tmpdir(), 'aw-e2e-'))
  // Single sign-on goes through a local stand-in for WorkOS (see workos-stand-in.ts).
  const workOs = await startWorkOsStandIn(ports.workos)
  const workOsKeyPath = path.join(runtimeRoot, 'workos-api-key')
  writeFileSync(workOsKeyPath, workOsStandIn.apiKey, { mode: 0o600 })
  const maintenance = `${databaseBase}/postgres`
  const dropDatabase = () =>
    run('dropdb', ['--force', '--if-exists', `--maintenance-db=${maintenance}`, databaseName])
  dropDatabase()
  run('createdb', [`--maintenance-db=${maintenance}`, databaseName])

  // Only these variables reach the server: CI exports AGENT_WORKSPACE_ENV=test
  // and its own database URL, and a developer's .env must not leak in either
  // (the server runs from an empty directory, so dotenv finds nothing).
  const serverEnvironment: NodeJS.ProcessEnv = {
    PATH: process.env.PATH,
    HOME: process.env.HOME,
    AGENT_WORKSPACE_ENV: 'development',
    AGENT_WORKSPACE_DATABASE_URL: `${databaseBase}/${databaseName}`,
    AGENT_WORKSPACE_SERVER_ADDR: `127.0.0.1:${ports.server}`,
    AGENT_WORKSPACE_WEBHOOK_ADDR: `127.0.0.1:${ports.webhook}`,
    // The local dummy start-call receiver in agent-wakes.spec.ts.
    AGENT_WORKSPACE_WEBHOOK_TRUSTED_ORIGINS: `http://127.0.0.1:${ports.server + 3}`,
    // The static-host spec serves the built app from its own origin (W1.38).
    AGENT_WORKSPACE_ALLOWED_ORIGINS: `${webOrigin},${staticOrigin}`,
    AGENT_WORKSPACE_PUBLIC_ORIGIN: webOrigin,
    // Artifacts' files come from a host of their own (AWD-340): the same
    // server under its other loopback name, which the app is never served from.
    AGENT_WORKSPACE_CONTENT_ORIGIN: `http://localhost:${ports.server}`,
    AGENT_WORKSPACE_DATA_ROOT: path.join(runtimeRoot, 'data'),
    AGENT_WORKSPACE_WEB_ROOT: path.join(runtimeRoot, 'web'),
    // Account homes must sit inside the data root.
    AGENT_WORKSPACE_PROVIDER_HOME_ROOT: path.join(runtimeRoot, 'data', 'codex', 'profiles'),
    AGENT_WORKSPACE_MINIMUM_FREE_BYTES: String(1024 * 1024 * 1024),
    AGENT_WORKSPACE_LOG_FILTER: 'agent_workspace=info,tower_http=warn',
    AGENT_WORKSPACE_WORKOS_CLIENT_ID: workOsStandIn.clientId,
    AGENT_WORKSPACE_WORKOS_API_KEY_PATH: workOsKeyPath,
    AGENT_WORKSPACE_WORKOS_API_BASE: workOs.origin,
    // The UI tour seeds runs on the development-only demo harness.
    ...(process.env.E2E_SEED === 'tour' ? { AGENT_WORKSPACE_DEMO_EXECUTOR: 'true' } : {}),
  }

  // A fresh throwaway password per run, handed over on stdin only.
  const password = `e2e-${randomBytes(18).toString('base64url')}`
  const bootstrap = spawnSync(
    'python3',
    [
      path.join(import.meta.dirname, 'bootstrap-admin.py'),
      serverBinary,
      'bootstrap-admin',
      '--login-name',
      seeded.loginName,
      '--display-name',
      seeded.displayName,
      '--organization-name',
      'Smoke Org',
      '--organization-slug',
      'smoke-org',
    ],
    { cwd: runtimeRoot, env: serverEnvironment, input: `${password}\n`, encoding: 'utf8', timeout: 180_000 },
  )
  if (bootstrap.status !== 0) {
    await workOs.close()
    dropDatabase()
    // bootstrap.error says when python3 itself is missing.
    throw new Error(`bootstrap-admin failed (${bootstrap.status}): ${bootstrap.error?.message ?? ''}\n${bootstrap.stdout}\n${bootstrap.stderr}`)
  }

  const log = createWriteStream(path.join(outputRoot, 'server.log'))
  const server = spawn(serverBinary, [], { cwd: runtimeRoot, env: serverEnvironment, stdio: ['ignore', 'pipe', 'pipe'] })
  server.stdout.pipe(log)
  server.stderr.pipe(log)

  const teardown = async () => {
    await stop(server)
    await workOs.close()
    log.end()
    dropDatabase()
    rmSync(runtimeRoot, { recursive: true, force: true })
  }

  try {
    await waitForHealth(server)
    const seededIds = await seed(password, `${databaseBase}/${databaseName}`)
    process.env.E2E_PASSWORD = password
    process.env.E2E_PROJECT_ID = seededIds.projectId
    process.env.E2E_CHANNEL_ID = seededIds.channelId
    // For specs that set up what the API can't yet, such as a second workspace.
    process.env.E2E_DATABASE_URL = `${databaseBase}/${databaseName}`
    // For specs that run the server's own commands (workspace-import) against this server.
    process.env.E2E_SERVER_ENVIRONMENT = JSON.stringify({ ...serverEnvironment, cwd: runtimeRoot })
  } catch (error) {
    await teardown()
    throw error
  }
  return teardown
}

function run(command: string, args: string[]) {
  const result = spawnSync(command, args, { encoding: 'utf8' })
  if (result.status !== 0) {
    // stderr from the PostgreSQL tools never includes the password.
    throw new Error(`${command} ${args.at(-1)} failed: ${result.error?.message ?? result.stderr}`)
  }
}

async function answers(url: string) {
  try {
    await fetch(url, { signal: AbortSignal.timeout(2_000) })
    return true
  } catch {
    return false
  }
}

async function waitForHealth(server: ChildProcess) {
  const deadline = Date.now() + 120_000
  while (Date.now() < deadline) {
    if (server.exitCode !== null) {
      throw new Error(`The server exited with ${server.exitCode}; see e2e-output/server.log`)
    }
    try {
      if ((await fetch(`${serverOrigin}/health/ready`)).ok) return
    } catch {
      // not listening yet
    }
    await new Promise((resolve) => setTimeout(resolve, 250))
  }
  throw new Error('The server did not become healthy in time; see e2e-output/server.log')
}

async function stop(server: ChildProcess) {
  if (server.exitCode !== null) return
  const exited = new Promise((resolve) => server.once('exit', resolve))
  server.kill('SIGTERM')
  const timer = setTimeout(() => server.kill('SIGKILL'), 10_000)
  await exited
  clearTimeout(timer)
}

/** Signs in through the API, saves that session for the screenshot spec, and creates the Project. */
async function seed(password: string, databaseUrl: string) {
  const api = await request.newContext({ baseURL: serverOrigin, extraHTTPHeaders: { origin: webOrigin } })
  try {
    await expectOk(api.post('/api/v1/auth/login', { data: { loginName: seeded.loginName, password } }), 'sign in')
    const session = await expectOk(api.get('/api/v1/auth/session'), 'read the session')
    const organizationId = session.organizations?.[0]?.id
    if (!organizationId) throw new Error('The bootstrapped User has no organization')

    const write = async (url: string, data: unknown, what: string) => {
      const state = await api.storageState()
      const csrf = state.cookies.find((cookie) => cookie.name.endsWith('agent_workspace_csrf'))?.value ?? ''
      return expectOk(
        api.post(url, { data, headers: { 'x-csrf-token': csrf, 'idempotency-key': randomUUID() } }),
        what,
      )
    }
    // `bootstrap-admin` starts a workspace with the few things everyone uses;
    // the specs cover all of the app.
    await write(`/api/v2/w/${organizationId}/ops/workspace_update`, { projectId: 'workspace', preset: 'everything' }, 'turn every module on')
    await write(
      `/api/v2/w/${organizationId}/ops/layout_update`,
      { projectId: 'workspace', wholeWorkspace: true },
      'show every part of the app',
    )
    const project = (
      await write(
        `/api/v2/w/${organizationId}/ops/space_create`,
        { key: seeded.projectKey, name: seeded.projectName, shape: {} },
        'create the Project',
      )
    ).value ?? {}
    const channel = await write('/api/v2/ops/channel_create', { projectId: project.id, name: seeded.channelName }, 'create a channel')
    const channelId = channel.value?.id
    if (!project.id || !channelId) throw new Error('Project or channel creation returned no id')
    await write(
      '/api/v2/ops/message_send',
      { conversationId: channelId, content: { version: 1, nodes: [{ type: 'text', text: 'Hello from the smoke tests.' }] } },
      'post a message',
    )
    // Many specs share this project, each with agents of its own: what one
    // writes must not be put to another's agent.
    for (const key of ['team.messages', 'team.tasks', 'team.checks']) {
      await write(`/api/v2/w/${organizationId}/ops/setting_update`, { key, spaceId: project.id, value: false }, `turn off ${key}`)
    }
    // So the list and board screenshots show a card, whichever spec runs first.
    await write(
      '/api/v2/ops/task_create',
      { projectId: project.id, title: 'Seeded work item', priority: 'medium' },
      'create a work item',
    )
    // The UI tour (playwright.tour.config.ts) adds a busy workspace on top.
    if (process.env.E2E_SEED === 'tour') {
      const { seedTour } = await import('./tour/seed')
      await seedTour({ admin: api, organizationId, serverOrigin, webOrigin, databaseUrl })
    }

    mkdirSync(path.dirname(storageStatePath), { recursive: true })
    await api.storageState({ path: storageStatePath })
    return { projectId: project.id, channelId }
  } finally {
    await api.dispose()
  }
}

/** The few response fields the seeding reads. */
type Wire = { id?: string; organizations?: Array<{ id?: string }>; conversation?: { id?: string }; channel?: { id?: string }; value?: { id?: string } }

async function expectOk(response: ReturnType<APIRequestContext['get']>, what: string): Promise<Wire> {
  const resolved = await response
  if (!resolved.ok()) {
    throw new Error(`Could not ${what}: HTTP ${resolved.status()} ${await resolved.text()}`)
  }
  return (await resolved.json()) as Wire
}
