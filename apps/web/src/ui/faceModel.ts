/**
 * An agent's face, worked out from its id: the same id always gives the same
 * face, so an agent is recognisable in a list before its name is read. A
 * picture somebody gave it takes the face's place.
 */

/** How the face looks right now. */
export type FaceMood = 'awake' | 'working' | 'asleep' | 'off'

export const FACE_COLORS = ['coral', 'amber', 'lime', 'mint', 'sky', 'iris', 'orchid', 'sand'] as const

/** Outlines in a 40 by 40 box, each with room for eyes at the same height. */
export const FACE_BODIES = [
  // A pebble.
  'M20 4C30 4 36.5 10.5 36.5 20.5S30 36 20 36 3.5 30.5 3.5 20.5 10 4 20 4Z',
  // A soft square.
  'M13 4.5H27C33 4.5 35.5 7 35.5 13V27C35.5 33 33 35.5 27 35.5H13C7 35.5 4.5 33 4.5 27V13C4.5 7 7 4.5 13 4.5Z',
  // A bell: round above, flat below.
  'M20 4C29.5 4 35 11 35 20V31C35 34 33.5 35.5 30.5 35.5H9.5C6.5 35.5 5 34 5 31V20C5 11 10.5 4 20 4Z',
  // A leaf: two corners round, two not.
  'M8 4.5H23C31 4.5 35.5 9 35.5 17V32C35.5 34.5 34.5 35.5 32 35.5H17C9 35.5 4.5 31 4.5 23V8C4.5 5.5 5.5 4.5 8 4.5Z',
  // A six-sided nut.
  'M17 4.6C18.9 3.5 21.1 3.5 23 4.6L32 9.8C33.9 10.9 35 12.8 35 15V25C35 27.2 33.9 29.1 32 30.2L23 35.4C21.1 36.5 18.9 36.5 17 35.4L8 30.2C6.1 29.1 5 27.2 5 25V15C5 12.8 6.1 10.9 8 9.8Z',
  // A cloud: four bumps.
  'M20 4.5C23 4.5 25.5 6 27 8.3C31.8 8 35.5 11.7 35.5 16.2C35.5 17.6 35.1 19 34.5 20.1C35.1 21.2 35.5 22.6 35.5 24C35.5 28.5 31.8 32.2 27 31.9C25.5 34.2 23 35.7 20 35.7S14.5 34.2 13 31.9C8.2 32.2 4.5 28.5 4.5 24C4.5 22.6 4.9 21.2 5.5 20.1C4.9 19 4.5 17.6 4.5 16.2C4.5 11.7 8.2 8 13 8.3C14.5 6 17 4.5 20 4.5Z',
] as const

export const FACE_EYES = ['dots', 'tall', 'wide', 'wink', 'specs'] as const
export type FaceEyes = (typeof FACE_EYES)[number]

export type Face = { color: (typeof FACE_COLORS)[number]; body: string; eyes: FaceEyes; smile: boolean }

/** A spread-out number for each part, so two ids that differ by a digit don't share a face. */
function mix(seed: string, salt: number) {
  let hash = 2166136261 ^ salt
  for (const character of seed) hash = Math.imul(hash ^ (character.codePointAt(0) ?? 0), 16777619)
  hash ^= hash >>> 15
  hash = Math.imul(hash, 2246822507)
  return (hash ^ (hash >>> 13)) >>> 0
}

export function faceFor(seed: string): Face {
  return {
    color: FACE_COLORS[mix(seed, 1) % FACE_COLORS.length],
    body: FACE_BODIES[mix(seed, 2) % FACE_BODIES.length],
    eyes: FACE_EYES[mix(seed, 3) % FACE_EYES.length],
    smile: mix(seed, 4) % 3 === 0,
  }
}

/** The colour an agent is known by, as a CSS value for `--who`. */
export function faceColor(seed: string) {
  return `var(--face-${faceFor(seed).color})`
}
