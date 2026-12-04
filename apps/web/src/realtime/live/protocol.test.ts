import { describe, expect, it } from 'vitest'

import { parseRealtimeEnvelope } from '../realtimeModel'
import { after, awarenessFrame, hello, parseServerFrame, ticketFrame, type DocumentRef } from './protocol'

// The server's example of every frame on the live connection, which its own
// tests parse too: a frame the server sends that the web can't read fails here.
const fixtures = import.meta.glob<{ client: Array<Record<string, unknown>>; server: unknown[] }>(
  '../../../../server/tests/fixtures/realtime_wire_v2.json',
  { eager: true, import: 'default' },
)
const wire = Object.values(fixtures)[0]

describe('protocol 2 frames', () => {
  it('reads every frame the server sends', () => {
    expect(wire, 'apps/server/tests/fixtures/realtime_wire_v2.json').toBeDefined()
    for (const frame of wire.server) {
      const parsed = parseServerFrame(frame)
      expect(parsed, JSON.stringify(frame)).not.toBeNull()
      expect(parsed?.type, JSON.stringify(frame)).not.toBe('other')
      if (parsed?.type === 'event') expect(parseRealtimeEnvelope(parsed.event), 'the envelope inside').not.toBeNull()
    }
  })

  it('sends what the server reads', () => {
    const example = (type: string) => wire.client.find((frame) => frame.type === type) as Record<string, unknown>
    expect(JSON.parse(hello(example('hello').ticket as string))).toEqual(example('hello'))
    expect(JSON.parse(ticketFrame(example('ticket').ticket as string))).toEqual(example('ticket'))
    const cursor = example('awareness')
    expect(JSON.parse(awarenessFrame(cursor.document as DocumentRef, cursor.state))).toEqual(cursor)
    expect(wire.client.map((frame) => frame.type).sort()).toEqual(['awareness', 'hello', 'ticket'])
  })

  it('reads nothing that is not a frame', () => {
    expect(parseServerFrame({ type: 'message.created', event_id: 'x' })).toBeNull()
    expect(parseServerFrame({ type: 'event', position: 'not a number', event: {} })).toBeNull()
  })

  it('orders positions past the safe integers', () => {
    expect(after('10', '9')).toBe(true)
    expect(after('9007199254740993', '9007199254740992')).toBe(true)
    expect(after('18342', '18342')).toBe(false)
    expect(after('1', null)).toBe(true)
  })
})
