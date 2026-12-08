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

  it('keeps prose that opens with the title', () => {
    expect(excerptText('Release notes live here.', 'Release')).toBe('Release notes live here.')
  })
})
