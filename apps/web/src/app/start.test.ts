import { beforeEach, describe, expect, it, vi } from 'vitest'

import startSource from '../../public/start.js?raw'

type Start = NonNullable<Window['awStart']>

/** A `/api/v1/start` answer the test writes line by line. */
function answerInParts() {
  let controller!: ReadableStreamDefaultController<Uint8Array>
  const body = new ReadableStream<Uint8Array>({ start: (given) => void (controller = given) })
  const encoder = new TextEncoder()
  return {
    response: new Response(body, { headers: { 'content-type': 'application/x-ndjson' } }),
    write: (text: string) => controller.enqueue(encoder.encode(text)),
    end: () => controller.close(),
  }
}

const promise = (...reads: unknown[][]) => `${JSON.stringify({ reads })}\n`
const kept = (read: number, body: unknown, status = 200) => `${JSON.stringify({ read, status })}\n${JSON.stringify(body)}\n`

let answers: ReturnType<typeof answerInParts>[]
let asked: string[]

/** Runs the page's script at an address, as the browser does before the app loads. */
function openPage(address: string): Start {
  window.history.replaceState(null, '', address)
  new Function(startSource)()
  return window.awStart!
}

describe('the first reads of a page', () => {
  beforeEach(() => {
    answers = []
    asked = []
    vi.stubGlobal('fetch', (url: string) => {
      asked.push(url)
      if (url === '/client-config') return Promise.resolve(new Response('{}'))
      const answer = answerInParts()
      answers.push(answer)
      return Promise.resolve(answer.response)
    })
    return () => {
      delete window.awStart
      vi.unstubAllGlobals()
    }
  })

  it('hands each answer over once, whatever order the parameters come in', async () => {
    const start = openPage('/w/acme/inbox?view=unread')
    expect(asked[0]).toBe('/client-config')
    expect(new URL(asked[1], 'http://app').searchParams.get('path')).toBe('/w/acme/inbox?view=unread')
    // Asked for before the server has said what will come.
    const early = start.take('GET', '/api/v1/inbox?limit=50&view=unread', undefined)
    answers[0].write(
      promise(['GET', '/api/v1/inbox?view=unread&limit=50'], ['POST', '/api/v2/ops/view_list', { a: 1, b: { d: 2, c: 3 } }]),
    )
    // The lines arrive cut anywhere.
    const lines = kept(0, { items: ['é'] }) + kept(1, { value: 7 }, 404)
    for (let at = 0; at < lines.length; at += 9) answers[0].write(lines.slice(at, at + 9))
    expect(await (await early)!.json()).toEqual({ items: ['é'] })
    const op = await start.take('POST', '/api/v2/ops/view_list', { b: { c: 3, d: 2 }, a: 1 })
    expect(op!.status).toBe(404)
    expect(await op!.json()).toEqual({ value: 7 })
    answers[0].end()
    await vi.waitFor(() => expect(start.take('GET', '/api/v1/inbox?limit=50&view=unread', undefined)).toBeNull())
  })

  it('never answers for another workspace than the one it was read in', async () => {
    const start = openPage('/w/acme/s/1/docs')
    answers[0].write(promise(['POST', '/api/v2/ops/file_store_list', {}, 'labs']))
    answers[0].write(kept(0, { value: 'labs' }))
    expect(await start.take('POST', '/api/v2/ops/file_store_list', {}, 'acme')).toBeNull()
    expect(await start.take('POST', '/api/v2/ops/file_store_list', {})).toBeNull()
    expect(await (await start.take('POST', '/api/v2/ops/file_store_list', {}, 'labs'))!.json()).toEqual({ value: 'labs' })
  })

  it('leaves the app to ask for itself what isn’t promised, didn’t come, or may have changed', async () => {
    const start = openPage('/w/acme/home')
    const unlisted = start.take('GET', '/api/v1/other', undefined)
    answers[0].write(promise(['GET', '/api/v1/home'], ['GET', '/api/v1/usage'], ['GET', '/api/v1/my-work']) + kept(2, {}))
    expect(await unlisted).toBeNull()
    const broken = start.take('GET', '/api/v1/home', undefined)
    answers[0].end()
    expect(await broken).toBeNull()
    start.drop()
    expect(await start.take('GET', '/api/v1/my-work', undefined)).toBeNull()
  })

  it('stops what is still on its way when someone else signs in', async () => {
    const start = openPage('/w/acme/home')
    const unlisted = start.take('GET', '/api/v1/inbox', undefined)
    start.drop()
    expect(await unlisted).toBeNull()
    // The first account's answers, sent before the stop took hold.
    answers[0].write(promise(['GET', '/api/v1/inbox'], ['GET', '/api/v1/home']) + kept(0, { of: 'the first' }))
    await new Promise((resolve) => setTimeout(resolve, 20))
    expect(start.take('GET', '/api/v1/inbox', undefined)).toBeNull()

    void start.open('/w/acme/inbox', '/w/acme/home')
    answers[1].write(promise(['GET', '/api/v1/inbox']))
    window.history.replaceState(null, '', '/w/acme/inbox')
    const waiting = start.take('GET', '/api/v1/inbox', undefined)
    await new Promise((resolve) => setTimeout(resolve, 20))
    start.drop()
    answers[1].write(kept(0, { of: 'the first' }))
    expect(await waiting).toBeNull()
  })

  it('lets go of what nobody asked for', async () => {
    vi.useFakeTimers()
    try {
      const start = openPage('/w/acme/home')
      const has = vi.spyOn(Map.prototype, 'delete')
      answers[0].write(promise(['GET', '/api/v1/home']) + kept(0, {}))
      await vi.advanceTimersByTimeAsync(60_000)
      expect(has.mock.calls.some(([name]) => String(name).startsWith('GET /api/v1/home'))).toBe(true)
      expect(start.take('GET', '/api/v1/home', undefined)).toBeNull()
      has.mockRestore()
    } finally {
      vi.useRealTimers()
    }
  })

  it('opens a page from another once, and doesn’t hold up reads of the page still showing', async () => {
    const start = openPage('/w/acme/home')
    answers[0].write(promise(['GET', '/api/v1/home']))
    answers[0].end()
    await vi.waitFor(() => expect(start.take('GET', '/api/v1/nothing', undefined)).toBeNull())
    const listed = start.open('/w/acme/inbox', '/w/acme/home')
    expect(new URL(asked[2], 'http://app').searchParams.get('from')).toBe('/w/acme/home')
    expect(start.open('/w/acme/inbox', '/w/acme/home')).toBe(listed)
    expect(asked).toHaveLength(3)
    expect(start.take('GET', '/api/v1/home/more', undefined)).toBeNull()
    answers[1].write(promise(['GET', '/api/v1/inbox']) + kept(0, { items: [] }))
    await listed
    expect(await (await start.take('GET', '/api/v1/inbox', undefined))!.json()).toEqual({ items: [] })
  })

  it('lets idle Home collect a hover’s listed reads once, until expiry or a drop', async () => {
    vi.useFakeTimers()
    try {
      const start = openPage('/w/acme/docs')
      const home = () => start.open('/w/acme/home', '/w/acme/docs')
      const hover = home()
      answers[1].write(promise(['GET', '/api/v1/my-work']) + kept(0, { assigned: [] }))
      await hover
      await expect(home()).resolves.toBeUndefined()
      expect(answers).toHaveLength(2)
      expect(await (await start.take('GET', '/api/v1/my-work', undefined))!.json()).toEqual({ assigned: [] })
      answers[0].end()
      answers[1].end()
      await vi.advanceTimersByTimeAsync(10_000)
      const next = home()
      expect(answers).toHaveLength(3)
      expect(home()).toBe(next)
      start.drop()
      const fresh = home()
      expect(fresh).not.toBe(next)
      expect(answers).toHaveLength(4)
      await next
      expect(home()).toBe(fresh)
      start.drop()
      await fresh
    } finally {
      vi.useRealTimers()
    }
  })

  it('reads nothing on a page for people who aren’t signed in, or where the server answers something else', async () => {
    openPage('/sign-in?next=%2Finbox')
    expect(asked).toEqual(['/client-config'])
    vi.stubGlobal('fetch', () => Promise.resolve(new Response('<!doctype html>', { headers: { 'content-type': 'text/html' } })))
    const start = openPage('/w/acme/home')
    expect(await start.take('GET', '/api/v1/home', undefined)).toBeNull()
  })
})
