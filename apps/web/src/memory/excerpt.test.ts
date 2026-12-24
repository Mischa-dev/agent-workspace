import { describe, expect, it } from 'vitest'

import { excerptText } from './excerpt'

describe('a page\'s excerpt', () => {
  it('leaves out the title when the page opens with it as a heading', () => {
    expect(excerptText('# Release Shipped yesterday after testing.', 'Release')).toBe('Shipped yesterday after testing.')
  })

  it('keeps words that only start like the title', () => {
    expect(excerptText('APIs must reject expired credentials.', 'API')).toBe('APIs must reject expired credentials.')
    expect(excerptText('Released yesterday after testing.', 'Release')).toBe('Released yesterday after testing.')
    expect(excerptText('# Runtime configuration', 'Run')).toBe('Runtime configuration')
  })

  it('takes a number for a list item only where a list would have it', () => {
    expect(excerptText('Weekly fleet review (Nov 3) went well')).toBe('Weekly fleet review (Nov 3) went well')
    expect(excerptText('The freeze starts on Nov 4. Then we wait.')).toBe('The freeze starts on Nov 4. Then we wait.')
    expect(excerptText('Goals 1. Ship it 2. Tell people')).toBe('Goals · Ship it · Tell people')
    expect(excerptText('1. Check lag 2. Skip it')).toBe('Check lag · Skip it')
  })

  it('says so when the server cut it', () => {
    const words = 'one two three four five six seven eight nine ten '.repeat(6).slice(0, 240)
    expect(excerptText(words)).toMatch(/ (one|two|three|four|five|six|seven|eight|nine|ten)…$/)
  })

  it('keeps prose that opens with the title', () => {
    expect(excerptText('Release notes live here.', 'Release')).toBe('Release notes live here.')
  })
})
