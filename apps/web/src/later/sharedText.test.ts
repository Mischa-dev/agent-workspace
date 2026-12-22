import { describe, expect, it } from 'vitest'

import { SHARED_CHARACTERS, sharedText } from './sharedText'

describe('sharedText', () => {
  it('keeps a short message whole', () => {
    expect(sharedText('Hello **there**')).toEqual({ text: 'Hello **there**', cut: false })
  })

  it('cuts where the server does, counting characters, not UTF-16 units', () => {
    const long = '😀'.repeat(SHARED_CHARACTERS + 5)
    const shared = sharedText(long)
    expect(Array.from(shared.text)).toHaveLength(SHARED_CHARACTERS)
    expect(shared.cut).toBe(true)
  })

  it('treats a missing text as empty', () => {
    expect(sharedText(null)).toEqual({ text: '', cut: false })
  })
})
