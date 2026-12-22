/**
 * The choices a look is made of, besides its colours: how the app is laid
 * out, how an agent is drawn, how messages look. The first option of each is
 * the standard one. contract.json lists the same with labels (a custom theme
 * can set them too), and public/theme-boot.js puts them on <html> before the
 * first paint; contract.test.ts holds the three together.
 */
export const CHOICES = {
  shell: ['sidebar', 'desk'],
  side: ['left', 'right'],
  home: ['list', 'one'],
  chat: ['plain', 'bubbles'],
  faces: ['letters', 'characters'],
  color: ['calm', 'vivid'],
  corners: ['standard', 'crisp', 'round'],
  gap: ['standard', 'none', 'wide'],
  font: ['standard', 'serif', 'mono'],
  motion: ['calm', 'lively'],
} as const

export type ChoiceId = keyof typeof CHOICES
export type ChoiceValue<Id extends ChoiceId = ChoiceId> = (typeof CHOICES)[Id][number]
/** Some of the choices: what a preset, a custom theme or a person sets. */
export type Choices = { [Id in ChoiceId]?: ChoiceValue<Id> }
/** Every choice, settled. */
export type Look = { [Id in ChoiceId]: ChoiceValue<Id> }

const IDS = Object.keys(CHOICES) as ChoiceId[]

/** Only choices the app has, with values it knows. */
export function readChoices(value: unknown): Choices {
  const found = value && typeof value === 'object' ? (value as Record<string, unknown>) : {}
  return Object.fromEntries(IDS.filter((id) => (CHOICES[id] as readonly unknown[]).includes(found[id])).map((id) => [id, found[id]]))
}

/** The look several sets of choices make, a later set winning over an earlier one. */
export function lookFrom(...sets: readonly (Choices | undefined)[]): Look {
  return Object.assign(Object.fromEntries(IDS.map((id) => [id, CHOICES[id][0]])), ...sets) as Look
}

/** The choices of a look that aren't the standard ones. */
export function changedFrom(look: Look): Choices {
  return Object.fromEntries(IDS.filter((id) => look[id] !== CHOICES[id][0]).map((id) => [id, look[id]]))
}

/** What <html> carries for a look: `data-chat="bubbles"`, and nothing for a standard choice. */
export function lookAttributes(look: Look): [name: string, value: string | null][] {
  return IDS.map((id) => [`data-${id}`, look[id] === CHOICES[id][0] ? null : look[id]])
}
