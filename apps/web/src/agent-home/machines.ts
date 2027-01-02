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
  callOp('machine_list', { account: agentId }, { workspaceId: workspaceId ?? undefined, signal }).then((value) => ({
    machines: value.machines as unknown as Machine[],
  }))

export const forgetMachine = (agentId: string, machine: string, workspaceId?: string | null) =>
  callOp('machine_delete', { account: agentId, machine }, { workspaceId: workspaceId ?? undefined })

// The server checks only a report's format, so every field below is read as
// untrusted JSON: a wrong type becomes "left out", never a crash.
type Json = unknown
const isObject = (value: Json): value is Record<string, Json> => typeof value === 'object' && value !== null && !Array.isArray(value)
const text = (value: Json): string | undefined => (typeof value === 'string' ? value : undefined)
const num = (value: Json): number | undefined => (typeof value === 'number' && Number.isFinite(value) ? value : undefined)
const bool = (value: Json): boolean | undefined => (typeof value === 'boolean' ? value : undefined)
/** Items of a list that read as objects, each shaped by `read`; dropped where `read` finds nothing to show. */
function items<T>(value: Json, read: (item: Record<string, Json>) => T | undefined): T[] {
  if (!Array.isArray(value)) return []
  const out: T[] = []
  for (const item of value) {
    if (!isObject(item)) continue
    const shaped = read(item)
    if (shaped !== undefined) out.push(shaped)
  }
  return out
}

function readMachine(value: Json): NonNullable<MachineReport['machine']> {
  if (!isObject(value)) return {}
  const memory = isObject(value.memory) ? { totalMb: num(value.memory.totalMb), freeMb: num(value.memory.freeMb) } : undefined
  return {
    name: text(value.name),
    os: text(value.os),
    arch: text(value.arch),
    cpus: num(value.cpus),
    uptimeSeconds: num(value.uptimeSeconds),
    load: Array.isArray(value.load) ? value.load.filter((n): n is number => num(n) !== undefined) : undefined,
    memory,
    disks: items(value.disks, (d) => {
      const path = text(d.path)
      const totalGb = num(d.totalGb)
      const freeGb = num(d.freeGb)
      return path !== undefined && totalGb !== undefined && freeGb !== undefined ? { path, totalGb, freeGb } : undefined
    }),
  }
}

/** The parts of a report a view draws, with every list present and every item in shape. */
export function readReport(report: Json) {
  const r = isObject(report) ? report : {}
  return {
    machine: readMachine(r.machine),
    processes: items(r.processes, (p) => {
      const name = text(p.name)
      return name === undefined
        ? undefined
        : { name, role: text(p.role), about: text(p.about), command: text(p.command), state: text(p.state), pid: num(p.pid), since: text(p.since), restarts: num(p.restarts), why: text(p.why) }
    }),
    services: items(r.services, (v) => {
      const name = text(v.name)
      return name === undefined ? undefined : { name, manager: text(v.manager), state: text(v.state), command: text(v.command), about: text(v.about) }
    }),
    deploys: items(r.deploys, (d) => {
      const name = text(d.name)
      return name === undefined ? undefined : { name, live: text(d.live), releases: num(d.releases), lastFailed: text(d.lastFailed) }
    }),
    tunnels: items(r.tunnels, (t) => {
      const name = text(t.name)
      return name === undefined ? undefined : { name, port: num(t.port), via: text(t.via), url: text(t.url), state: text(t.state) }
    }),
    jobs: items(r.jobs, (j) => {
      const repo = text(j.repo)
      const job = text(j.job)
      return repo === undefined || job === undefined ? undefined : { repo, job, branch: text(j.branch), path: text(j.path), since: text(j.since) }
    }),
    ports: items(r.ports, (p) => {
      const port = num(p.port)
      return port === undefined ? undefined : { port, address: text(p.address), pid: num(p.pid), program: text(p.program) }
    }),
    changes: items(r.changes, (c) => {
      const what = text(c.what)
      const id = text(c.id) ?? num(c.id)
      if (what === undefined || id === undefined) return undefined
      const undo = Array.isArray(c.undo) ? c.undo.filter((step): step is string => typeof step === 'string') : undefined
      return { id, at: text(c.at), kind: text(c.kind), what, undo, undone: bool(c.undone) }
    }),
    recent: items(r.recent, (e) => {
      const line = text(e.text)
      return line === undefined ? undefined : { at: text(e.at), text: line }
    }),
    problems: Array.isArray(r.problems) ? r.problems.filter((p): p is string => typeof p === 'string') : [],
  }
}

/** Whether a reported address may be a link: http or https only, never script or file. */
export function linkableUrl(url: string | undefined): url is string {
  return typeof url === 'string' && /^https?:\/\/[^\s]+$/i.test(url)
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
