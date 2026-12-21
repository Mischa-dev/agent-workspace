import { describe, expect, it } from 'vitest'

import { EMPTY_FORM, brandOf, formProblem, templateInputs } from './templateForms'

describe('what a template still needs', () => {
  it('asks for the heading first, then what each template can’t do without', () => {
    expect(formProblem('poll', EMPTY_FORM)).toBe('Give it a question.')
    expect(formProblem('poll', { ...EMPTY_FORM, heading: 'Lunch?', lines: 'Soup' })).toBe('A poll needs 2 to 10 choices.')
    expect(formProblem('poll', { ...EMPTY_FORM, heading: 'Lunch?', lines: 'Soup\n\n  Salad ' })).toBeNull()
    expect(formProblem('compare', { ...EMPTY_FORM, heading: 'Logos', lines: 'A' })).toBe('Give 2 to 6 options to compare.')
    expect(formProblem('form', { ...EMPTY_FORM, heading: 'Feedback' })).toBe('A form needs 1 to 20 questions.')
    expect(formProblem('what_if', { ...EMPTY_FORM, heading: 'Budget' })).toBe('Choose the sheet whose numbers it reads.')
    expect(formProblem('what_if', { ...EMPTY_FORM, heading: 'Budget', sheetId: 's', range: 'A1' })).toBe('Give the cells as a block, such as A1:B12.')
    expect(formProblem('what_if', { ...EMPTY_FORM, heading: 'Budget', sheetId: 's', range: ' a1:b12 ' })).toBeNull()
    expect(formProblem('blank', { ...EMPTY_FORM, heading: 'Notes' })).toBeNull()
  })
})

describe('a template’s inputs', () => {
  it('are a poll’s question and choices', () => {
    expect(templateInputs('poll', { ...EMPTY_FORM, heading: ' Lunch? ', lines: 'Soup\nSalad', changeable: false })).toEqual({
      question: 'Lunch?',
      detail: undefined,
      choices: [
        { id: 'c1', label: 'Soup' },
        { id: 'c2', label: 'Salad' },
      ],
      changeable: false,
    })
  })

  it('are a form’s questions as long text boxes', () => {
    expect(templateInputs('form', { ...EMPTY_FORM, heading: 'Feedback', detail: 'Two minutes', lines: 'What worked?' })).toEqual({
      heading: 'Feedback',
      intro: 'Two minutes',
      fields: [{ id: 'q1', label: 'What worked?', type: 'long_text' }],
    })
  })

  it('split an option into a name and a description at the first colon', () => {
    expect(templateInputs('compare', { ...EMPTY_FORM, heading: 'Logos', lines: 'Bold: thick lines, one colour: blue\nQuiet', vote: true, notes: true })).toEqual({
      heading: 'Logos',
      intro: undefined,
      options: [
        { id: 'o1', title: 'Bold', description: 'thick lines, one colour: blue' },
        { id: 'o2', title: 'Quiet' },
      ],
      vote: true,
      notes: true,
    })
  })

  it('name the sheet and its cells for a what-if', () => {
    expect(templateInputs('what_if', { ...EMPTY_FORM, heading: 'Budget', sheetId: 's1', range: ' a1:b12 ' })).toEqual({
      heading: 'Budget',
      intro: undefined,
      sheetId: 's1',
      range: 'A1:B12',
    })
  })

  it('carry a look only when one was asked for', () => {
    expect(brandOf(EMPTY_FORM)).toBeNull()
    expect(templateInputs('blank', { ...EMPTY_FORM, heading: 'Notes' })).not.toHaveProperty('brand')
    expect(brandOf({ ...EMPTY_FORM, brandName: ' Quokka Works ', accent: '#0F766E' })).toEqual({ name: 'Quokka Works', accent: '#0f766e' })
    expect(templateInputs('blank', { ...EMPTY_FORM, heading: 'Notes', look: 'generic' })).toEqual({ heading: 'Notes', body: undefined, brand: { pack: 'generic' } })
    expect(formProblem('blank', { ...EMPTY_FORM, heading: 'Notes', accent: 'teal' })).toBe('Give the accent colour as a hex colour, such as #1d4ed8.')
  })
})
