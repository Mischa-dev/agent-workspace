import { afterEach, describe, expect, it, vi } from 'vitest'

import { showToast } from '../ui'
import { chooseTheme, lookInUse, themeFor } from './lookChoice'
import { lookFrom } from './looks'
import { DEFAULT_APPEARANCE, resolvePreset, type AppearancePreferences } from './preferences'
import type { ThemeContextValue } from './themeContext'

vi.mock('../ui', () => ({ showToast: vi.fn() }))

const using = (set: Partial<AppearancePreferences>) => {
  const preferences = { ...DEFAULT_APPEARANCE, ...set }
  return {
    ...preferences,
    preset: resolvePreset(preferences.theme, true),
    look: lookFrom(preferences.choices),
    setTheme: vi.fn(),
    replaceAppearance: vi.fn(),
  } as unknown as ThemeContextValue & { setTheme: ReturnType<typeof vi.fn>; replaceAppearance: ReturnType<typeof vi.fn> }
}

const own = { id: '01a29acd-823a-75a1-9f26-016c6fd0dcfe', workspaceId: '01a29acd-824b-7c22-8181-2058d076d0fc' }

describe('switching looks', () => {
  afterEach(() => {
    vi.mocked(showToast).mockClear()
  })

  it('keeps light, dark or the device’s when the look changes', () => {
    for (const [theme, next] of [
      ['studio-dark', 'paper-dark'],
      ['studio', 'paper'],
      ['system', 'system-paper'],
      ['nord', 'paper-dark'],
    ] as const) {
      expect(themeFor('paper', lookInUse(using({ theme })).light), theme).toBe(next)
    }
    expect(lookInUse(using({ customTheme: own, mode: 'dark' }))).toEqual({ look: undefined, light: 'dark' })
    expect(lookInUse(using({ theme: 'nord' })).look).toBeUndefined()
  })

  it('gives back your own theme and your changes', () => {
    const mine = using({ theme: 'studio', customTheme: own, choices: { chat: 'plain' }, density: 'compact' })
    chooseTheme(mine, 'desk')
    expect(mine.setTheme).toHaveBeenCalledWith('desk')
    vi.mocked(showToast).mock.calls[0][0].onUndo?.()
    expect(mine.replaceAppearance).toHaveBeenCalledWith({ ...DEFAULT_APPEARANCE, theme: 'studio', customTheme: own, choices: { chat: 'plain' }, density: 'compact' })
  })

  it('says nothing when nothing changes or nothing is lost', () => {
    chooseTheme(using({ theme: 'desk' }), 'desk', 'Desk is on')
    chooseTheme(using({ theme: 'desk' }), 'studio')
    expect(showToast).not.toHaveBeenCalled()
  })
})
