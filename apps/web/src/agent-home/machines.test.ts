import { describe, expect, it } from 'vitest'

import { linkableUrl, readReport } from './machines'

describe('readReport', () => {
  it('reads a well-formed report as sent', () => {
    const r = readReport({
      format: 'machine-report/1',
      machine: { os: 'linux', load: [0.5, 0.4, 0.3], memory: { totalMb: 8192, freeMb: 4096 }, disks: [{ path: '/', totalGb: 100, freeGb: 40 }] },
      processes: [{ name: 'web', state: 'running', restarts: 1 }],
      changes: [{ id: 3, what: 'started web', undo: ['stop web'] }],
      problems: ['disk nearly full'],
    })
    expect(r.machine.load).toEqual([0.5, 0.4, 0.3])
    expect(r.machine.disks).toEqual([{ path: '/', totalGb: 100, freeGb: 40 }])
    expect(r.processes).toEqual([expect.objectContaining({ name: 'web', state: 'running', restarts: 1 })])
    expect(r.changes[0]).toEqual(expect.objectContaining({ id: 3, what: 'started web', undo: ['stop web'] }))
    expect(r.problems).toEqual(['disk nearly full'])
  })

  it('drops what is out of shape instead of throwing', () => {
    const r = readReport({
      format: 'machine-report/1',
      machine: { load: '0.5', disks: {}, memory: 'lots', cpus: 'four' },
      processes: [null, 'web', {}, { name: 7 }, { name: 'ok', pid: '12' }],
      services: 'none',
      tunnels: [{ name: 'site', url: 42 }],
      changes: [{ id: 1, what: 'x', undo: 'text' }, { what: 'no id' }, { id: {}, what: 'bad id' }],
      recent: [{ text: null }, { text: 'fine' }],
      problems: [{}, 'real one', 3],
      ports: [{ port: '80' }],
    })
    expect(r.machine).toEqual(expect.objectContaining({ load: undefined, disks: [], memory: undefined, cpus: undefined }))
    expect(r.processes).toEqual([expect.objectContaining({ name: 'ok', pid: undefined })])
    expect(r.services).toEqual([])
    expect(r.tunnels).toEqual([expect.objectContaining({ name: 'site', url: undefined })])
    expect(r.changes).toEqual([expect.objectContaining({ id: 1, what: 'x', undo: undefined })])
    expect(r.recent).toEqual([{ at: undefined, text: 'fine' }])
    expect(r.problems).toEqual(['real one'])
    expect(r.ports).toEqual([])
  })

  it('takes anything at all', () => {
    for (const report of [null, undefined, 'text', 3, [], { machine: null }]) {
      expect(readReport(report).processes).toEqual([])
    }
  })
})

describe('linkableUrl', () => {
  it('links http and https only', () => {
    expect(linkableUrl('https://abc.trycloudflare.com')).toBe(true)
    expect(linkableUrl('http://localhost:8080')).toBe(true)
    expect(linkableUrl('javascript:alert(1)')).toBe(false)
    expect(linkableUrl('file:///etc/passwd')).toBe(false)
    expect(linkableUrl(undefined)).toBe(false)
  })
})
