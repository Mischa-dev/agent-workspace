import { spawnSync } from 'node:child_process'
import { randomUUID } from 'node:crypto'

import { expect, test, type APIRequestContext, type Browser, type Page } from '@playwright/test'

import type { Envelope, Operations, OpName } from '../../src/api/generated/operations'
import { seededValue, webOrigin } from '../environment'
import { workspaceId, writer } from './done'

// AWD-340: helpers for the acceptance scenarios (e2e/acceptance/). Each
// scenario is one long walk through several parts of the app with real
// accounts: the signed-in owner, a teammate who joined by invitation, agents
// with their own connections, and someone who isn't signed in.

/** Runs psql with values passed as variables (:'name'), never spliced into the SQL. */
export function sql(statement: string, variables: Record<string, string> = {}) {
  const args = [seededValue('E2E_DATABASE_URL'), '-X', '-q', '-t', '-A', '-v', 'ON_ERROR_STOP=1']
  for (const [name, value] of Object.entries(variables)) args.push('-v', `${name}=${value}`)
  const result = spawnSync('psql', args, { input: statement, encoding: 'utf8' })
  if (result.status !== 0) throw new Error(result.stderr || result.error?.message || 'psql failed')
  return result.stdout.trim()
}

/**
 * An answer without its ids and times, for checking that it doesn't give a
 * number away: any four digits turn up in a random id now and then.
 */
export function withoutIds(answer: string) {
  return answer
    .replace(/[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}/gi, 'ID')
    .replace(/\d{4}-\d\d-\d\d[T ]\d\d:\d\d:\d\d(\.\d+)?/g, 'TIME')
}

/** A connected repository with an open and a merged pull request, as a sync would have stored them: no code host is called. */
export function connectCode(space: string, name: string) {
  const host = String(1_000_000 + Math.floor(Math.random() * 800_000_000))
  const install = String(1_000_000 + Math.floor(Math.random() * 800_000_000))
  const ids = { repository: randomUUID(), open: randomUUID(), merged: randomUUID() }
  sql(
    `
    BEGIN;
    INSERT INTO actors (id, kind, status, owner_workspace_id)
      SELECT :'integration', 'integration', 'active', organization_id FROM projects WHERE id = :'space';
    INSERT INTO project_memberships (id, project_id, actor_id, role, display_name, handle)
      VALUES (:'membership', :'space', :'integration', 'member', 'Code host', 'code_host_integration');
    INSERT INTO github_installations (
        id, project_id, integration_actor_id, app_id, installation_id, account_id, account_login,
        target_type, repository_selection, metadata_permission, contents_permission,
        pull_requests_permission, checks_permission, subscribed_events, state, enabled, last_success_at)
      VALUES (:'installation', :'space', :'integration', 4442593, :'install', 777, 'quokka-works',
        'Organization', 'selected', 'read', 'write', 'write', 'read',
        ARRAY['push', 'pull_request', 'pull_request_review', 'check_suite', 'check_run'], 'available', true, now());
    INSERT INTO repositories (
        id, project_id, github_repository_id, github_app_installation_id, owner, name, clone_url,
        default_branch, mirror_path, trusted, enabled, preparation_state, prepared_at)
      VALUES (:'repository', :'space', :'host', :'install', 'quokka-works', :'name',
        'https://github.com/quokka-works/' || :'name' || '.git', 'main',
        '/tmp/agent-workspace-e2e-' || :'repository' || '.git', true, true, 'ready', now());
    INSERT INTO github_pull_requests (
        id, project_id, repository_id, github_installation_id, github_repository_id,
        pull_request_number, node_id, html_url, head_ref, head_sha, base_ref, title, author_login,
        draft, state, merged_at, merge_commit_sha, external_created_at, external_updated_at)
      VALUES
        (:'open', :'space', :'repository', :'installation', :'host', 7, 'PR_' || :'open',
         'https://github.com/quokka-works/' || :'name' || '/pull/7', 'offline-mode', repeat('a', 40),
         'main', 'Offline mode for the field app', 'quokka', false, 'open', NULL, NULL, now(), now()),
        (:'merged', :'space', :'repository', :'installation', :'host', 4, 'PR_' || :'merged',
         'https://github.com/quokka-works/' || :'name' || '/pull/4', 'sync-queue', repeat('b', 40),
         'main', 'Queue edits while there is no signal', 'quokka', false, 'merged', now(),
         repeat('c', 40), now(), now());
    COMMIT;
    `,
    { space, name, host, install, integration: randomUUID(), membership: randomUUID(), installation: randomUUID(), ...ids },
  )
  return { ...ids, headSha: 'a'.repeat(40) }
}

/** One call of an operation, answered whole so a refusal can be read. `key` is the request id: the same one again is a retry. */
export type AgentCall = <N extends OpName>(name: N, input: Operations[N]['input'], key?: string) => Promise<Envelope<Operations[N]['output']>>

/** An agent with its own connection in a space: what it may do is its role there and its connection's scopes. */
export async function agentIn(
  page: Page,
  bare: APIRequestContext,
  projectId: string,
  name: string,
  options: { role?: string; scopes?: string[] } = {},
) {
  const { headers } = await writer(page.context(), page)
  const workspace = await workspaceId(page.request)
  const tag = randomUUID().slice(0, 6)
  const made = await page.request.post(`/api/v1/projects/${projectId}/external-agents`, {
    headers: headers(),
    data: {
      connectionName: `${name} ${tag}`,
      displayName: name,
      handle: `${name.toLowerCase()}-${tag}`,
      role: options.role ?? 'member',
      scopes: options.scopes ?? ['read', 'write'],
    },
  })
  if (!made.ok()) throw new Error(`Could not create the agent ${name} (HTTP ${made.status()}): ${await made.text()}`)
  const { connection, oneTimeCredential } = (await made.json()) as { connection: { actorId: string; id: string }; oneTimeCredential: { token: string } }
  const call: AgentCall = async (operation, input, key) => {
    // v2 refuses a write without an Idempotency-Key (ruling R52).
    const response = await bare.post(`/api/v2/w/${encodeURIComponent(workspace)}/ops/${operation}`, {
      headers: { authorization: `Bearer ${oneTimeCredential.token}`, 'idempotency-key': key ?? randomUUID() },
      data: input,
    })
    return (await response.json()) as never
  }
  /** The call's value, or the test fails with what the server said. */
  const done = async <N extends OpName>(operation: N, input: Operations[N]['input'], key?: string) => {
    const answer = await call(operation, input, key)
    if (answer.outcome !== 'ok') throw new Error(`${name} ${operation}: ${answer.outcome} ${answer.message ?? ''}`)
    return answer.value
  }
  return { actorId: connection.actorId, call, connectionId: connection.id, done, name }
}

/** A teammate: someone who joins the workspace from an invitation link, in a browser of their own. */
export async function teammate(browser: Browser, owner: Page, viewport: { width: number; height: number }) {
  const { headers } = await writer(owner.context(), owner)
  const workspace = await workspaceId(owner.request)
  const invited = await owner.request.post(`/api/v2/w/${workspace}/ops/invite_link_create`, { headers: headers(randomUUID()), data: {} })
  const answer = (await invited.json()) as Envelope<Operations['invite_link_create']['output']>
  if (answer.outcome !== 'ok') throw new Error(`invite_link_create: ${answer.message}`)
  if (!answer.value.url) throw new Error('invite_link_create answered no address')
  const link = new URL(answer.value.url, webOrigin)
  const name = `mate${randomUUID().slice(0, 6)}`
  const context = await browser.newContext({ storageState: { cookies: [], origins: [] }, viewport, deviceScaleFactor: 1 })
  await context.addInitScript(() => {
    if (window.top !== window) return
    window.localStorage.setItem('agent-workspace:appearance:v2', JSON.stringify({ theme: 'system', overrides: {}, density: 'comfortable', textSize: 'default' }))
  })
  const page = await context.newPage()
  await page.goto(`${link.pathname}${link.search}${link.hash}`)
  await page.getByLabel('Create an account').check()
  await page.getByLabel('Display name').fill(`Teammate ${name}`)
  await page.getByLabel('Username').fill(name)
  await page.getByLabel('Handle').fill(name)
  await page.getByLabel('Password', { exact: true }).fill('correct horse battery staple')
  await page.getByLabel('Confirm password').fill('correct horse battery staple')
  await page.getByRole('button', { name: 'Create account and join' }).click()
  await expect(page).toHaveURL(/\/w\/[^/]+\//)
  const session = (await (await page.request.get('/api/v1/auth/session')).json()) as { user?: { actorId?: string } }
  const actorId = session.user?.actorId
  if (!actorId) throw new Error('The teammate has no account id in their session')
  const mine = await writer(context, page)
  /** One of the teammate's own calls, answered whole so a refusal can be read. */
  const call: AgentCall = async (operation, input) => {
    const response = await page.request.post(`/api/v2/w/${workspace}/ops/${operation}`, { headers: mine.headers(randomUUID()), data: input })
    return (await response.json()) as never
  }
  return { actorId, call, context, displayName: `Teammate ${name}`, handle: name, page }
}

/** Makes the next artifacts sweep due now, as its five-minute timer would. */
export function sweepArtifactsNow() {
  sql("UPDATE background_jobs SET run_at = now() WHERE kind = 'artifacts.sweep' AND state = 'queued'")
}

/** Says, in the run's report, a part of a scenario the app doesn't do, so the account of the run is honest about it. */
export function notBuilt(what: string) {
  test.info().annotations.push({ type: 'not built', description: what })
}

/** The appearance every walk starts from: follow the browser's colour scheme. */
export const APPEARANCE = () => {
  // This runs in an artifact's frame too, which has no storage to write.
  if (window.top !== window) return
  window.localStorage.setItem('agent-workspace:appearance:v2', JSON.stringify({ theme: 'system', overrides: {}, density: 'comfortable', textSize: 'default' }))
}
