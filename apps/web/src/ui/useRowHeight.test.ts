import { act, renderHook } from '@testing-library/react'
import { afterEach, describe, expect, it, vi } from 'vitest'

import { useRowHeight } from './useRowHeight'

const root = document.documentElement

describe('useRowHeight', () => {
  afterEach(() => {
    root.removeAttribute('style')
    vi.unstubAllGlobals()
  })

  it('follows the look, as the row in the stylesheet does', async () => {
    const { result } = renderHook(() => useRowHeight())
    expect(result.current).toBe(36)
    await act(async () => root.style.setProperty('--row-default', '31px'))
    expect(result.current).toBe(31)
  })

  it('stays tall enough for a finger in every look', () => {
    vi.stubGlobal('matchMedia', () => ({ matches: true, addEventListener: () => undefined, removeEventListener: () => undefined }))
    root.style.setProperty('--row-default', '31px')
    expect(renderHook(() => useRowHeight()).result.current).toBe(44)
  })
})
