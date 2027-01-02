import { describe, expect, it } from 'vitest'

import { readReport, webAddress, type MachineReport } from './machines'

describe('a machine report', () => {
  it('is drawn without the parts an agent got wrong', () => {
    const sent = {
      format: 'machine-report/1',
      machine: { os: 'linux', memory: 'lots', disks: [{ path: '/', totalGb: 10, freeGb: 4 }, 'x'], load: [1, { a: 1 }] },
      processes: [{ name: 'dev', why: { deep: true } }, null, 'loose'],
      changes: [{ id: 1, what: 'Installed', undo: ['remove it', { no: 1 }] }],
      problems: ['Disk nearly full', { text: 'nested' }],
      tunnels: 'none',
    } as unknown as MachineReport
    const read = readReport(sent)
    expect(read.machine).toEqual({ os: 'linux', load: [1], memory: undefined, disks: [{ path: '/', totalGb: 10, freeGb: 4 }] })
    expect(read.processes).toEqual([{ name: 'dev' }])
    expect(read.changes).toEqual([{ id: 1, what: 'Installed', undo: ['remove it'] }])
    expect(read.problems).toEqual(['Disk nearly full'])
    expect(read.tunnels).toEqual([])
  })

  it('links web addresses only', () => {
    expect(webAddress('https://blog.example')).toBe('https://blog.example')
    expect(webAddress('javascript:alert(1)')).toBeNull()
    expect(webAddress(undefined)).toBeNull()
  })
})
