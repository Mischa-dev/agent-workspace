import { describe, expect, it, vi } from 'vitest'
import { takeCodeFromLink } from './link'

const page = (hash: string) => ({
  location: { hash, pathname: '/setup', search: '' } as Location,
  history: { replaceState: vi.fn() } as unknown as History,
})

describe('the setup link', () => {
  it('fills in the code and takes it out of the address', () => {
    const target = page('#code=ga9q-xhym-nk9y-5nam')
    expect(takeCodeFromLink(target)).toBe('ga9q-xhym-nk9y-5nam')
    expect(target.history.replaceState).toHaveBeenCalledWith(null, '', '/setup')
  })

  it('ignores anything that is not a code', () => {
    for (const hash of ['', '#', '#code=', '#code=<script>', '#other=abcd', '#code=ABCD']) {
      const target = page(hash)
      expect(takeCodeFromLink(target)).toBe('')
      expect(target.history.replaceState).not.toHaveBeenCalled()
    }
  })
})
