// What OpenClaw asks a person, as a question with buttons in Workspace. It
// hands a channel its approvals and its agent's questions as payloads whose
// `presentation` has typed buttons; this reads them. Nothing here talks to
// OpenClaw or Workspace.

import type { AskOption } from '@agent-workspace/runner'

type Action =
  | { type: 'approval'; approvalId: string; approvalKind: ApprovalKind; decision: Decision }
  | { type: 'question'; questionId: string; optionValue?: string; intent?: string }
  | { type: 'command' | 'callback' | 'url' | 'web-app' | 'model-picker'; [key: string]: unknown }

export type ApprovalKind = 'exec' | 'plugin' | 'system-agent'
export type Decision = 'allow-once' | 'allow-always' | 'deny'

/** The parts of OpenClaw's reply payload this plugin reads. */
export type Payload = {
  text?: string
  presentation?: { blocks?: { type: string; text?: string; buttons?: { label: string; action?: Action }[] }[] }
  channelData?: Record<string, unknown>
}

type Shown = { title: string; detail?: string; options: AskOption[]; allowText: boolean }

export type Card =
  | (Shown & { kind: 'approval'; approvalId: string; approvalKind: ApprovalKind })
  | (Shown & { kind: 'question'; questionId: string })

const DECISIONS: Record<Decision, AskOption> = {
  'allow-once': { id: 'allow-once', label: 'Allow once', style: 'approve' },
  'allow-always': { id: 'allow-always', label: 'Always allow' },
  deny: { id: 'deny', label: 'Deny', style: 'deny' },
}

/** The card a payload asks for, or `null` when it is only text. */
export function cardOf(payload: Payload): Card | null {
  const blocks = payload.presentation?.blocks ?? []
  const buttons = blocks.flatMap((block) => (block.type === 'buttons' ? (block.buttons ?? []) : []))
  const actions = buttons.map((button) => ({ label: button.label, action: button.action }))

  const approvals = actions.flatMap(({ action }) => (action?.type === 'approval' ? [action as Extract<Action, { type: 'approval' }>] : []))
  if (approvals.length) {
    const [{ approvalId, approvalKind }] = approvals
    const options = approvals.filter((action) => action.approvalId === approvalId && action.decision in DECISIONS).map((action) => DECISIONS[action.decision])
    return { kind: 'approval', approvalId, approvalKind, options, allowText: false, ...approvalText(payload.text ?? '', approvalKind) }
  }

  const answers = actions.flatMap(({ label, action }) => (action?.type === 'question' ? [{ label, action: action as Extract<Action, { type: 'question' }> }] : []))
  if (!answers.length) return null
  const [{ action: { questionId } }] = answers
  const [question, choices] = blocks.filter((block) => block.type === 'text').map((block) => block.text?.trim() ?? '')
  return {
    kind: 'question',
    questionId,
    title: question || 'The agent has a question',
    ...(describes(choices) && { detail: choicesOf(choices) }),
    options: answers.flatMap(({ label, action }) => (action.optionValue ? [{ id: action.optionValue, label }] : [])),
    allowText: answers.some(({ action }) => action.intent === 'custom-input'),
  }
}

/** A line for each choice, as OpenClaw writes them: "- Label: what it means". */
const choicesOf = (choices = '') => choices.split('\n').filter((line) => line.startsWith('- ')).join('\n')
/** Worth showing beside the buttons only when it says more than they do. */
const describes = (choices = '') => choicesOf(choices).split('\n').some((line) => /^- .+?: \S/.test(line))

/**
 * What is to be approved, without what OpenClaw says for a channel that has
 * no buttons (which command to type, ids).
 */
function approvalText(text: string, kind: ApprovalKind): { title: string; detail?: string } {
  const command = /Pending command:\s*\n(`{3,})[^\n]*\n([\s\S]*?)\n\1/.exec(text)
  if (command) {
    const warning = text.slice(0, text.indexOf('Approval required.')).trim()
    const folder = /^CWD: (.+)$/m.exec(text)?.[1]
    const fenced = `${command[1]}\n${command[2]}\n${command[1]}`
    return { title: 'Run this command?', detail: [warning, fenced, folder && `In ${folder}`].filter(Boolean).join('\n\n') }
  }
  const title = /^Title: (.+)$/m.exec(text)?.[1]?.trim()
  const about = /^Description: ([\s\S]+?)(?=\n(?:Scope|Tool|Plugin|Agent|ID|Expires in): |$)/m.exec(text)?.[1]?.trim()
  if (title) return { title, ...(about && { detail: about }) }
  const plain = text
    .split('\n')
    .filter((line) => !/\/approve\b|^(?:Full id|ID|Expires in):/.test(line))
    .join('\n')
    .trim()
  return { title: kind === 'system-agent' ? 'Allow this change to OpenClaw?' : 'Allow this?', ...(plain && { detail: plain }) }
}
