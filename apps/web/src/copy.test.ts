/**
 * Copy guards (DESIGN.md, "Restraint" and "Copy"): the words the app says are
 * plain and about the person's work. These fail on the words a product page
 * uses to sound impressive, and on emoji used as icons.
 */
import { describe, expect, it } from 'vitest'

const sources = import.meta.glob<string>(['./**/*.tsx', '!./**/*.test.tsx', '!./**/test/**'], {
  eager: true,
  import: 'default',
  query: '?raw',
})

/** Each line of every component, without the comments around it. */
const lines = Object.entries(sources).flatMap(([file, source]) =>
  source
    .replace(/\/\*[\s\S]*?\*\//g, (comment) => comment.replace(/[^\n]/g, ''))
    .split('\n')
    .map((text, index) => ({ at: `${file.slice(2)}:${index + 1}`, text: text.replace(/(^|\s)\/\/.*$/, '') })),
)

const SALES = /\b(?:elevate|supercharge|unleash|seamless(?:ly)?|effortless(?:ly)?|empower(?:s|ing)?|cutting[- ]edge|next[- ]generation|intuitive|game[- ]chang\w+|revolutionary|blazing(?:ly)?|welcome back)\b/i

// Pictographs. Arrows, ticks and keyboard marks (⌘, ↩, ✓) are type, not emoji.
const EMOJI = /[\u{1F300}-\u{1FAFF}\u{2728}\u{2B50}\u{26A1}]/u
// Where an emoji is the data: someone's status, a reaction, a project's icon.
const EMOJI_IS_DATA = /emoji|reaction/i

describe('copy', () => {
  it('says what a thing does, without sales words', () => {
    expect(lines.filter((line) => SALES.test(line.text)).map((line) => `${line.at}  ${line.text.trim()}`)).toEqual([])
  })

  it('uses icons from the kit, never an emoji, in labels and headings', () => {
    expect(
      lines.filter((line) => EMOJI.test(line.text) && !EMOJI_IS_DATA.test(line.text)).map((line) => `${line.at}  ${line.text.trim()}`),
    ).toEqual([])
  })
})
