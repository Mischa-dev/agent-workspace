import { callOp, opKey } from '../api/ops'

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
  list: (agentId: string, workspaceId?: string | null) => opKey('machine_list', { account: agentId }, workspaceId ?? undefined),
}

export const listMachines = (agentId: string, workspaceId?: string | null, signal?: AbortSignal) =>
  callOp('machine_list', { account: agentId }, { workspaceId: workspaceId ?? undefined, signal }).then((value) => ({ machines: value.machines as unknown as Machine[] }))

export const forgetMachine = (agentId: string, machine: string, workspaceId?: string | null) =>
  callOp('machine_delete', { account: agentId, machine }, { workspaceId: workspaceId ?? undefined })

const plain = (value: unknown) => ['string', 'number', 'boolean'].includes(typeof value)
const isRecord = (value: unknown): value is Record<string, unknown> => typeof value === 'object' && value !== null && !Array.isArray(value)

/** A record's own plain values, and lists of plain values: anything nested deeper is left out, since a view can't draw it. */
function flat(value: Record<string, unknown>): Record<string, unknown> {
  return Object.fromEntries(
    Object.entries(value).flatMap(([key, held]) => (plain(held) ? [[key, held]] : Array.isArray(held) ? [[key, held.filter(plain)]] : [])),
  )
}

/** The records in a list an agent sent; what isn't one is left out. */
function records<T>(value: T[] | undefined): T[] {
  return Array.isArray(value) ? (value as unknown[]).filter(isRecord).map((item) => flat(item) as T) : []
}

/** The parts of a report a view draws, with every list present. The agent wrote it, so nothing in it is taken on trust. */
export function readReport(report: MachineReport) {
  const machine: Record<string, unknown> = isRecord(report.machine) ? report.machine : {}
  return {
    machine: {
      ...flat(machine),
      memory: isRecord(machine.memory) ? flat(machine.memory) : undefined,
      disks: records(machine.disks as unknown[]),
    } as NonNullable<MachineReport['machine']>,
    processes: records(report.processes),
    services: records(report.services),
    deploys: records(report.deploys),
    tunnels: records(report.tunnels),
    jobs: records(report.jobs),
    ports: records(report.ports),
    changes: records(report.changes),
    problems: Array.isArray(report.problems) ? report.problems.filter(plain).map(String) : [],
  }
}

/** A web address that may be a link; anything else an agent sends stays text. */
export function webAddress(url: string | undefined): string | null {
  return typeof url === 'string' && /^https?:\/\//i.test(url) ? url : null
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
