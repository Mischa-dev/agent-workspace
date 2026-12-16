import { callOp } from '../api/ops'

/**
 * The Machine view of an agent's home: what an agent reports about a
 * machine it runs on (machine_report), read back for the agent itself or
 * someone who manages it. The report is the agent's own JSON in the
 * machine-report/1 format; every field is read defensively, since an agent
 * may leave any of them out.
 */
export type MachineReport = {
  format: string
  at?: string
  machine?: {
    name?: string
    os?: string
    arch?: string
    cpus?: number
    uptimeSeconds?: number
    load?: number[]
    memory?: { totalMb?: number; freeMb?: number }
    disks?: { path: string; totalGb: number; freeGb: number }[]
  }
  processes?: { name: string; role?: string; about?: string; command?: string; state?: string; pid?: number; since?: string; restarts?: number; why?: string }[]
  services?: { name: string; manager?: string; state?: string; command?: string; about?: string }[]
  deploys?: { name: string; live?: string; releases?: number; lastFailed?: string }[]
  tunnels?: { name: string; port?: number; via?: string; url?: string; state?: string }[]
  jobs?: { repo: string; job: string; branch?: string; path?: string; since?: string }[]
  ports?: { port: number; address?: string; pid?: number; program?: string }[]
  changes?: { id: number | string; at?: string; kind?: string; what: string; undo?: string[]; undone?: boolean }[]
  recent?: { at?: string; text: string }[]
  problems?: string[]
}

export type Machine = { id: string; accountId: string; name: string; reportedAt: string; report: MachineReport }

/** A report older than this is shown as not current: the agent stopped sending. */
export const STALE_AFTER_MS = 20 * 60_000
/** Reports arrive every few minutes; the view looks again as often. */
export const MACHINE_REFRESH_MS = 60_000

export const machineKeys = {
  list: (agentId: string) => ['agent', agentId, 'machines'] as const,
}

export const listMachines = (agentId: string) =>
  callOp('machine_list', { account: agentId }).then((value) => ({ machines: value.machines as unknown as Machine[] }))

export const forgetMachine = (agentId: string, machine: string) => callOp('machine_delete', { account: agentId, machine })

const list = <T,>(value: T[] | undefined): T[] => (Array.isArray(value) ? value : [])

/** The parts of a report a view draws, with every list present. */
export function readReport(report: MachineReport) {
  return {
    machine: report.machine ?? {},
    processes: list(report.processes),
    services: list(report.services),
    deploys: list(report.deploys),
    tunnels: list(report.tunnels),
    jobs: list(report.jobs),
    ports: list(report.ports),
    changes: list(report.changes),
    recent: list(report.recent),
    problems: list(report.problems),
  }
}

/** "3 d 4 h", "5 h 12 min", "40 min". */
export function uptimeText(seconds: number | undefined): string {
  if (!seconds || seconds < 0) return 'unknown'
  const minutes = Math.floor(seconds / 60)
  const hours = Math.floor(minutes / 60)
  const days = Math.floor(hours / 24)
  if (days) return `${days} d ${hours % 24} h`
  if (hours) return `${hours} h ${minutes % 60} min`
  return `${minutes} min`
}

/** How a state word reads as a chip. */
export function stateTone(state: string | undefined): 'success' | 'warning' | 'danger' | 'muted' {
  if (!state) return 'muted'
  if (['running', 'active', 'live'].includes(state)) return 'success'
  if (['failed', 'missing'].includes(state)) return 'danger'
  if (['exited', 'starting', 'activating', 'deactivating'].includes(state)) return 'warning'
  return 'muted'
}
