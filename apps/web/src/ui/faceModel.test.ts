import { describe, expect, it } from 'vitest'

import { FACE_BODIES, FACE_COLORS, FACE_EYES, faceFor } from './faceModel'

describe('faceFor', () => {
  it('gives an id the same face every time', () => {
    expect(faceFor('01a0079d-f61a-7431-b384-72fb3265ce4f')).toEqual(faceFor('01a0079d-f61a-7431-b384-72fb3265ce4f'))
  })

  it('spreads ids made one after another over every color, outline and pair of eyes', () => {
    const faces = Array.from({ length: 200 }, (_, index) => faceFor(`01a0079d-f61a-7431-b384-${String(index).padStart(12, '0')}`))
    expect(new Set(faces.map((face) => face.color)).size).toBe(FACE_COLORS.length)
    expect(new Set(faces.map((face) => face.body)).size).toBe(FACE_BODIES.length)
    expect(new Set(faces.map((face) => face.eyes)).size).toBe(FACE_EYES.length)
    // Two agents in a small workspace should hardly ever look the same.
    expect(new Set(faces.slice(0, 12).map((face) => JSON.stringify(face))).size).toBeGreaterThan(10)
  })
})
