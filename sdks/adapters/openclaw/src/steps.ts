// What an OpenClaw run does, as the steps people see: one for each tool call,
// named in plain words, and folded into the answer when it comes.

import type { StepOptions } from '@agent-workspace/runner'

type Steps = { step(title: string, stepId: string, options?: StepOptions): void; progress(status: string): void }

/** OpenClaw's own tools by what they do; any other tool is named as it is. */
const TOOLS: Record<string, { kind: string; does: string }> = {
  exec: { kind: 'run', does: 'Run a command' },
  bash: { kind: 'run', does: 'Run a command' },
  process: { kind: 'run', does: 'Check on a command' },
  read: { kind: 'read', does: 'Read a file' },
  write: { kind: 'edit', does: 'Write a file' },
  edit: { kind: 'edit', does: 'Edit a file' },
  apply_patch: { kind: 'edit', does: 'Edit files' },
  web_search: { kind: 'web', does: 'Search the web' },
  web_fetch: { kind: 'web', does: 'Read a web page' },
  browser: { kind: 'web', does: 'Use the browser' },
  memory_search: { kind: 'search', does: 'Search its memory' },
  memory_get: { kind: 'read', does: 'Read its memory' },
  message: { kind: 'message', does: 'Send a message' },
  sessions_send: { kind: 'message', does: 'Message another session' },
  sessions_spawn: { kind: 'run', does: 'Start a helper' },
}
/** Asking a person shows as its own card. */
const SHOWN_ELSEWHERE = new Set(['ask_user', 'progress_card'])
/** The argument worth showing beside a tool's name. */
const TELLING = ['command', 'path', 'file_path', 'filePath', 'query', 'url', 'q', 'pattern', 'title', 'name']

export class StepLog {
  private readonly to: Steps
  private readonly begun = new Set<string>()

  constructor(to: Steps) {
    this.to = to
  }

  /** `onToolStart`: a tool call began, with what it was given. */
  tool({ toolCallId, itemId, name, phase, args }: { toolCallId?: string; itemId?: string; name?: string; phase?: string; args?: Record<string, unknown> }): void {
    const id = toolCallId ?? itemId
    if (!id || !name || SHOWN_ELSEWHERE.has(name) || (phase && phase !== 'start')) return
    this.begin(id, name, telling(args))
  }

  /** `onItemEvent`: a piece of work began, moved on or ended. */
  item(item: { toolCallId?: string; itemId?: string; kind?: string; name?: string; title?: string; meta?: string; phase?: string; status?: string; progressText?: string; summary?: string; hideFromChannelProgress?: boolean }): void {
    if (item.kind === 'preamble') {
      const line = oneLine(item.progressText ?? item.summary ?? '')
      if (line) this.to.progress(line)
      return
    }
    // The same call is also told as a command or a patch: one step is enough.
    const id = item.toolCallId ?? item.itemId
    if (!id || item.kind === 'model-wait' || (item.name && SHOWN_ELSEWHERE.has(item.name))) return
    if (item.phase === 'end') {
      if (this.begun.has(id)) this.to.step('', id, { state: item.status === 'failed' || item.status === 'blocked' ? 'failed' : 'done' })
      return
    }
    if (!item.hideFromChannelProgress) this.begin(id, item.name ?? item.title ?? '', item.meta ?? '')
  }

  private begin(id: string, name: string, detail: string): void {
    if (!name || this.begun.has(id)) return
    this.begun.add(id)
    const known = TOOLS[name]
    const title = known?.does ?? sentence(name)
    const short = oneLine(detail)
    this.to.step(short ? `${title}: ${short}` : title, id, { ...(known && { kind: known.kind }), ...(detail.length > 100 && { detail }) })
  }
}

function telling(args: Record<string, unknown> | undefined): string {
  for (const key of TELLING) {
    const value = args?.[key]
    if (typeof value === 'string' && value.trim()) return value.trim()
  }
  return ''
}

const oneLine = (text: string) => {
  const line = text.split(/\s+/).filter(Boolean).join(' ')
  return line.length > 100 ? `${line.slice(0, 99).trimEnd()}…` : line
}

/** `agent_workspace__task_list` as "Agent workspace: task list". */
function sentence(name: string): string {
  const words = name.replace(/^mcp__/, '').split('__').map((part) => part.replace(/[_-]+/g, ' ').trim()).filter(Boolean).join(': ')
  return words.charAt(0).toUpperCase() + words.slice(1)
}
