import { render } from '@testing-library/react'
import { describe, expect, it } from 'vitest'

import { MarkedText } from './MarkedText'

describe('words found by a search', () => {
  it('marks what matched and leaves out the bars of a table', () => {
    const { container } = render(<MarkedText text="Owner | **Amara** | | Nov 4 | soak" />)
    expect(container.textContent).toContain('Owner · Amara · Nov 4 · soak')
    expect(container.querySelector('mark')?.textContent).toBe('Amara')
  })

  it('keeps the bars of code', () => {
    const { container } = render(<MarkedText text="run a || b" />)
    expect(container.textContent).toContain('run a || b')
  })
})
