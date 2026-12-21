import { expect, test, type FrameLocator } from '@playwright/test'

import { spaceHref } from '../../src/app/href'
import { at } from '../addresses'
import { storageStatePath, webOrigin } from '../environment'
import { APPEARANCE, agentIn, teammate } from '../support/acceptance'
import { freshSpace, look } from '../support/review'

// AWD-340, acceptance scenario 6. A listening page is made from three audio
// clips that are files of the artifact itself. Each participant has one
// vote; the votes and a note are kept apart from the design, and only who
// manages responses reads them. The page's design is revised and the votes
// stand. Then a clean copy with only the chosen clip is published, and
// someone who isn't signed in hears that clip and can reach nothing else.

test.use({ storageState: storageStatePath, deviceScaleFactor: 1 })

test.beforeEach(async ({ page }) => {
  await page.addInitScript(APPEARANCE)
})

/** A short tone as a WAV file (8 kHz, 8 bit, mono), in base64. */
function tone(hertz: number) {
  const rate = 8000
  const samples = Buffer.alloc(rate / 4)
  for (let index = 0; index < samples.length; index += 1) samples[index] = 128 + Math.round(90 * Math.sin((2 * Math.PI * hertz * index) / rate))
  const header = Buffer.alloc(44)
  header.write('RIFF', 0)
  header.writeUInt32LE(36 + samples.length, 4)
  header.write('WAVEfmt ', 8)
  header.writeUInt32LE(16, 16)
  header.writeUInt16LE(1, 20)
  header.writeUInt16LE(1, 22)
  header.writeUInt32LE(rate, 24)
  header.writeUInt32LE(rate, 28)
  header.writeUInt16LE(1, 32)
  header.writeUInt16LE(8, 34)
  header.write('data', 36)
  header.writeUInt32LE(samples.length, 40)
  return Buffer.concat([header, samples]).toString('base64')
}

const CLIPS = [
  { id: 'a', name: 'Warm', file: 'clips/warm.wav', hertz: 220 },
  { id: 'b', name: 'Bright', file: 'clips/bright.wav', hertz: 440 },
  { id: 'c', name: 'Calm', file: 'clips/calm.wav', hertz: 330 },
] as const

const listening = (heading: string) => `<!doctype html>
<html lang="en">
<head><meta charset="utf-8"><title>${heading}</title><link rel="stylesheet" href="page.css"></head>
<body>
<h1>${heading}</h1>
${CLIPS.map((clip) => `<section><h2>${clip.name}</h2><audio controls preload="metadata" src="${clip.file}"></audio> <button type="button" data-vote="${clip.id}" data-name="${clip.name}">Vote for ${clip.name}</button></section>`).join('\n')}
<p id="status" role="status"></p>
<p id="tally"></p>
<script src="_aw/host.js"></script>
<script src="page.js"></script>
</body>
</html>`

const SCRIPT = `workspace.ready().then(function (info) {
  var status = document.getElementById('status')
  var buttons = Array.prototype.slice.call(document.querySelectorAll('[data-vote]'))
  function show(polls) {
    var poll = polls.filter(function (one) { return one.id === 'pick' })[0] || {}
    var mine = ''
    buttons.forEach(function (button) {
      button.disabled = !poll.canVote
      if (poll.myChoice === button.dataset.vote) mine = button.dataset.name
    })
    status.textContent = mine ? 'Your vote is in: ' + mine + '.' : info.collecting ? 'Listen, then pick one.' : 'Voting is closed.'
    document.getElementById('tally').textContent = poll.tally ? 'Counted so far: ' + buttons.map(function (button) { return button.dataset.name + ' ' + (poll.tally[button.dataset.vote] || 0) }).join(', ') : ''
    workspace.resize(document.documentElement.scrollHeight)
  }
  function load() { return workspace.polls().then(show) }
  buttons.forEach(function (button) {
    button.addEventListener('click', function () {
      workspace.vote('pick', button.dataset.vote).then(load, function (error) { status.textContent = error.message })
    })
  })
  workspace.on('data', load)
  load()
})
`

const STYLE = 'body{font:16px/1.5 system-ui,sans-serif;margin:24px;color:#1c1c1c;background:#fff}section{margin:16px 0}button{font:inherit;padding:6px 12px}'

/** Whether every audio element in the frame has loaded a clip with a length. */
async function clipsLoad(frame: FrameLocator, count: number) {
  await expect(frame.locator('audio')).toHaveCount(count)
  for (let index = 0; index < count; index += 1) {
    const length = await frame
      .locator('audio')
      .nth(index)
      .evaluate(
        (audio: HTMLAudioElement) =>
          new Promise<number>((resolve, reject) => {
            if (audio.readyState >= 1) return resolve(audio.duration)
            audio.addEventListener('loadedmetadata', () => resolve(audio.duration), { once: true })
            audio.addEventListener('error', () => reject(new Error(`The clip ${audio.src} did not load`)), { once: true })
            audio.load()
          }),
      )
    expect(length).toBeGreaterThan(0.1)
  }
}

test('6. a listening page takes one vote each, keeps the answers apart, is revised, and a clean copy with the chosen clip is published', async ({ page, browser, playwright }) => {
  test.setTimeout(300_000)
  const viewport = { width: 1440, height: 900 }
  await page.setViewportSize(viewport)
  const errors: string[] = []
  page.on('pageerror', (error) => errors.push(error.message))
  await page.goto('/')
  await expect(page.getByRole('heading', { level: 1 })).toBeVisible()
  const { op, projectId, tag, workspace } = await freshSpace(page, 'Show')
  const bare = await playwright.request.newContext({ baseURL: webOrigin, storageState: { cookies: [], origins: [] } })
  const finch = await agentIn(page, bare, projectId, 'Finch')
  const mate = await teammate(browser, page, viewport)
  await op('space_member_add', { spaceId: projectId, account: mate.actorId, role: 'member' })

  // The listening page: its clips are its own files, and it declares one poll and a channel for notes.
  const title = `Jingle pick ${tag}`
  const clips = CLIPS.map((clip) => ({ path: clip.file, base64: tone(clip.hertz) }))
  const made = await op('artifact_create', {
    spaceId: projectId,
    title,
    retention: 'kept',
    files: [{ path: 'index.html', text: listening('Which jingle?') }, { path: 'page.js', text: SCRIPT }, { path: 'page.css', text: STYLE }, ...clips],
    manifest: {
      polls: [{ id: 'pick', title: 'Which jingle?', choices: ['a', 'b', 'c'], labels: { a: 'Warm', b: 'Bright', c: 'Calm' }, changeable: false, results: 'managers' }],
      responses: [{ channel: 'notes', title: 'Notes', labels: { text: 'Note' } }],
    },
  })
  const artifactId = made.artifact.id
  const address = at(spaceHref(projectId, `/artifacts/${artifactId}`, workspace))
  // A file that isn't a clip, a picture or a page is refused when the design is saved.
  const smuggled = await finch.call('artifact_update', { artifactId, expectedRevision: 1, files: [{ path: 'tool.exe', base64: 'TVqQAAMAAAAEAAAA' }] })
  expect(smuggled.outcome).not.toBe('ok')

  await page.goto(address)
  await expect(page.getByRole('heading', { level: 1, name: title })).toBeVisible()
  const mine = page.frameLocator(`iframe[title="${title}"]`)
  await expect(mine.getByRole('heading', { name: 'Which jingle?' })).toBeVisible()
  await clipsLoad(mine, 3)
  await look(page, 'acceptance-6-listening')

  // The teammate listens and votes in the page itself. One vote: the buttons close, and a second one is refused.
  await mate.page.goto(address)
  const theirs = mate.page.frameLocator(`iframe[title="${title}"]`)
  await clipsLoad(theirs, 3)
  await theirs.getByRole('button', { name: 'Vote for Bright' }).click()
  await expect(theirs.getByText('Your vote is in: Bright.')).toBeVisible()
  await expect(theirs.getByRole('button', { name: 'Vote for Warm' })).toBeDisabled()
  expect((await mate.call('artifact_vote_set', { artifactId, poll: 'pick', choice: 'a' })).outcome).not.toBe('ok')
  // They see their own vote and no count.
  await expect(theirs.getByText('Counted so far')).toHaveCount(0)
  await look(mate.page, 'acceptance-6-voted')
  const note = `Bright is too loud for the opening (${tag}).`
  expect((await mate.call('artifact_response_send', { artifactId, channel: 'notes', payload: { text: note } })).outcome).toBe('ok')
  // The agent is a participant like any other: one vote.
  await finch.done('artifact_vote_set', { artifactId, poll: 'pick', choice: 'b' })
  expect((await finch.call('artifact_vote_set', { artifactId, poll: 'pick', choice: 'c' })).outcome).not.toBe('ok')
  // The person who made it votes too, in the page.
  await mine.getByRole('button', { name: 'Vote for Calm' }).click()
  await expect(mine.getByText('Your vote is in: Calm.')).toBeVisible()

  // Nobody reads another's answer: a participant gets their own choice and no count, and no list of what was sent.
  for (const participant of [mate, finch]) {
    const data = await participant.call('artifact_data_get', { artifactId })
    if (data.outcome !== 'ok') throw new Error('A participant could not read their own view of the poll')
    expect(data.value.polls[0]).toMatchObject({ id: 'pick', canVote: false, myChoice: 'b' })
    expect(data.value.polls[0].tally ?? null).toBeNull()
    const listed = await participant.call('artifact_response_list', { artifactId })
    expect(listed.outcome).not.toBe('ok')
    expect(JSON.stringify(listed)).not.toContain(note)
    expect(JSON.stringify(data)).not.toContain(note)
  }
  // Who manages responses reads the count and the note, in the page and on its Responses tab.
  await expect(mine.getByText('Counted so far: Warm 0, Bright 2, Calm 1')).toBeVisible()
  await page.getByRole('radio', { name: 'Responses' }).click()
  await expect(page.getByText(note)).toBeVisible()
  await look(page, 'acceptance-6-responses')
  // The answers are no part of the design: the same six files, and one design.
  const stored = await op('artifact_get', { artifactId, includeFiles: true })
  expect((stored.files ?? []).map((file) => file.path).sort()).toEqual(['clips/bright.wav', 'clips/calm.wav', 'clips/warm.wav', 'index.html', 'page.css', 'page.js'])
  expect(stored.artifact.revision).toBe(1)

  // The design is revised by the agent. Every vote stands, and nobody gets a second one.
  await finch.done('artifact_update', { artifactId, expectedRevision: 1, note: 'A clearer question', files: [{ path: 'index.html', text: listening('Which jingle should open the show?') }] })
  await mate.page.reload()
  await expect(theirs.getByRole('heading', { name: 'Which jingle should open the show?' })).toBeVisible()
  await expect(theirs.getByText('Your vote is in: Bright.')).toBeVisible()
  await expect(theirs.getByRole('button', { name: 'Vote for Calm' })).toBeDisabled()
  const after = await op('artifact_data_get', { artifactId })
  expect(after.revision).toBe(2)
  expect(after.polls[0]).toMatchObject({ tally: { b: 2, c: 1 }, total: 3, myChoice: 'c' })
  expect((await op('artifact_response_list', { artifactId })).responses).toHaveLength(1)

  // A clean copy for the public: a new artifact with the chosen clip and nothing to answer.
  const chosen = CLIPS[1]
  const clean = `Our jingle ${tag}`
  const published = await op('artifact_create', {
    spaceId: projectId,
    title: clean,
    retention: 'kept',
    files: [
      { path: 'index.html', text: `<!doctype html><html lang="en"><head><meta charset="utf-8"><title>${clean}</title><link rel="stylesheet" href="page.css"></head><body><h1>Our jingle</h1><audio controls preload="metadata" src="${chosen.file}"></audio></body></html>` },
      { path: 'page.css', text: STYLE },
      { path: chosen.file, base64: tone(chosen.hertz) },
    ],
  })
  const link = await op('thing_link_create', { kind: 'artifact', id: published.artifact.id, public: true })
  const outside = await browser.newContext({ storageState: { cookies: [], origins: [] }, viewport, deviceScaleFactor: 1 })
  await outside.addInitScript(APPEARANCE)
  const visitor = await outside.newPage()
  await visitor.goto(`/p/${link.token}`)
  await expect(visitor.getByRole('heading', { level: 1, name: clean })).toBeVisible()
  const shell = visitor.locator('iframe.aw-artifact-frame__window')
  await expect(shell).toHaveAttribute('sandbox', 'allow-scripts')
  const heard = visitor.frameLocator(`iframe[title="${clean}"]`)
  await expect(heard.getByRole('heading', { name: 'Our jingle' })).toBeVisible()
  await clipsLoad(heard, 1)
  await look(visitor, 'acceptance-6-public-copy')
  // Through the public copy: the chosen clip, and nothing of the page it came from.
  const base = new URL((await shell.getAttribute('src')) ?? '')
  const beside = (path: string) => new URL(path, base).toString()
  expect((await visitor.request.get(beside(chosen.file))).status()).toBe(200)
  for (const other of ['clips/warm.wav', 'clips/calm.wav', 'page.js']) expect((await visitor.request.get(beside(other))).status()).toBe(404)
  const open = await visitor.request.get(`/api/v1/public/things/${link.token}`)
  expect(open.status()).toBe(200)
  const body = await open.text()
  for (const hidden of [note, artifactId, 'Warm', 'Calm', 'tally']) expect(body).not.toContain(hidden)
  // The listening page itself was never published, and its votes are where they were.
  expect((await op('thing_share_list', { kind: 'artifact', id: artifactId })).links).toEqual([])
  expect((await op('artifact_data_get', { artifactId })).polls[0]).toMatchObject({ total: 3 })
  expect((await op('artifact_data_get', { artifactId: published.artifact.id })).polls).toEqual([])

  await outside.close()
  await mate.context.close()
  expect(errors).toEqual([])
})
