// What the New artifact dialog asks for each built-in template, and how the
// answers become the template's inputs. Agents fill the same inputs through
// artifact_create; a template the dialog has no form for isn't offered here.

export type TemplateForm = {
  heading: string
  detail: string
  lines: string
  sheetId: string
  range: string
  vote: boolean
  notes: boolean
  changeable: boolean
  /** The brand pack the design starts from. */
  look: string
  /** A name shown above the design. */
  brandName: string
  /** The accent colour, as #rgb or #rrggbb. */
  accent: string
}

export const EMPTY_FORM: TemplateForm = { heading: '', detail: '', lines: '', sheetId: '', range: '', vote: true, notes: false, changeable: true, look: 'workspace', brandName: '', accent: '' }

export type TemplateKey = 'poll' | 'form' | 'compare' | 'what_if' | 'blank'

export const TEMPLATE_KEYS: readonly TemplateKey[] = ['compare', 'poll', 'form', 'what_if', 'blank']

export const FORM_WORDS: Record<TemplateKey, { heading: string; detail?: string; lines?: string; linesHint?: string }> = {
  poll: { heading: 'Question', detail: 'A line under the question', lines: 'Choices', linesHint: 'One per line, 2 to 10.' },
  form: { heading: 'Heading', detail: 'A line under the heading', lines: 'Questions', linesHint: 'One per line. Each becomes a text box.' },
  compare: { heading: 'Heading', detail: 'A line under the heading', lines: 'Options', linesHint: 'One per line: a name, then a colon and a description if you like.' },
  what_if: { heading: 'Heading', detail: 'A line under the heading' },
  blank: { heading: 'Heading', detail: 'Text under the heading' },
}

function listed(text: string): string[] {
  return text
    .split('\n')
    .map((line) => line.trim())
    .filter(Boolean)
}

/** What still has to be filled in, as a sentence, or null when the form can be sent. */
export function formProblem(key: TemplateKey, form: TemplateForm): string | null {
  if (!form.heading.trim()) return `Give it a ${FORM_WORDS[key].heading.toLowerCase()}.`
  const lines = listed(form.lines)
  if (key === 'poll' && (lines.length < 2 || lines.length > 10)) return 'A poll needs 2 to 10 choices.'
  if (key === 'compare' && (lines.length < 2 || lines.length > 6)) return 'Give 2 to 6 options to compare.'
  if (key === 'form' && (lines.length < 1 || lines.length > 20)) return 'A form needs 1 to 20 questions.'
  if (key === 'what_if' && !form.sheetId) return 'Choose the sheet whose numbers it reads.'
  if (key === 'what_if' && !/^[A-Za-z]{1,3}[0-9]{1,5}:[A-Za-z]{1,3}[0-9]{1,5}$/.test(form.range.trim())) return 'Give the cells as a block, such as A1:B12.'
  if (form.accent.trim() && !COLOUR.test(form.accent.trim())) return 'Give the accent colour as a hex colour, such as #1d4ed8.'
  return null
}

const COLOUR = /^#(?:[0-9a-f]{3}|[0-9a-f]{6})$/i

/** How the design looks, when the form asks for anything but the workspace's own look. */
export function brandOf(form: TemplateForm): Record<string, string> | null {
  const name = form.brandName.trim()
  const accent = form.accent.trim().toLowerCase()
  if (form.look === 'workspace' && !name && !accent) return null
  return { ...(form.look === 'workspace' ? {} : { pack: form.look }), ...(name ? { name } : {}), ...(accent ? { accent } : {}) }
}

/** The template's inputs, as the server's template reads them. */
export function templateInputs(key: TemplateKey, form: TemplateForm): Record<string, unknown> {
  const brand = brandOf(form)
  return brand ? { ...ownInputs(key, form), brand } : ownInputs(key, form)
}

function ownInputs(key: TemplateKey, form: TemplateForm): Record<string, unknown> {
  const detail = form.detail.trim() || undefined
  const lines = listed(form.lines)
  switch (key) {
    case 'poll':
      return {
        question: form.heading.trim(),
        detail,
        choices: lines.map((label, index) => ({ id: `c${index + 1}`, label })),
        changeable: form.changeable,
      }
    case 'form':
      return {
        heading: form.heading.trim(),
        intro: detail,
        fields: lines.map((label, index) => ({ id: `q${index + 1}`, label, type: 'long_text' })),
      }
    case 'compare':
      return {
        heading: form.heading.trim(),
        intro: detail,
        options: lines.map((line, index) => {
          const colon = line.indexOf(':')
          const title = (colon > 0 ? line.slice(0, colon) : line).trim()
          const description = colon > 0 ? line.slice(colon + 1).trim() : ''
          return { id: `o${index + 1}`, title, ...(description ? { description } : {}) }
        }),
        vote: form.vote,
        notes: form.notes,
      }
    case 'what_if':
      return { heading: form.heading.trim(), intro: detail, sheetId: form.sheetId, range: form.range.trim().toUpperCase() }
    case 'blank':
      return { heading: form.heading.trim(), body: detail }
  }
}
