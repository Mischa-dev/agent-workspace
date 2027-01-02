import { showToast } from '../ui'
import { followsDevice, isLook, normalizeAppearancePreferences, type AppearancePreferences, type ThemeChoice } from './preferences'
import { isDarkScheme, type ThemePreset } from './slots'
import type { ThemeContextValue } from './themeContext'

/** The whole looks, as settings and the command menu offer them. */
export const LOOKS = [
  { id: 'quiet', name: 'Quiet', note: 'Calm and professional' },
  { id: 'workroom', name: 'Workroom', note: 'A bright room in a dark frame' },
  { id: 'ledger', name: 'Ledger', note: 'Fast and dense' },
  { id: 'paper', name: 'Paper', note: 'Calm, for reading and writing' },
  { id: 'desk', name: 'Desk', note: 'Everything on one screen' },
  { id: 'studio', name: 'Studio', note: 'Playful, agents as characters' },
  { id: 'arcade', name: 'Arcade', note: 'Loud and colorful' },
  { id: 'terminal', name: 'Terminal', note: 'One typeface, no corners' },
] as const satisfies readonly { id: ThemePreset; name: string; note: string }[]

export type LookId = (typeof LOOKS)[number]['id']
export type Light = 'device' | 'light' | 'dark'

/** The look a built-in theme belongs to, in light or dark; nothing for one that is only colours. */
export function lookOf(preset: ThemePreset): LookId | undefined {
  const base = preset.replace(/-dark$/, '')
  return LOOKS.find((look) => look.id === base)?.id
}

/** The choice that shows a look light, dark, or as the device is. */
export function themeFor(look: LookId, light: Light): ThemeChoice {
  if (light === 'light') return look
  if (light === 'dark') return `${look}-dark`
  return look === 'quiet' ? 'system' : `system-${look}`
}

/** The look in use, and whether it is light, dark or as the device is. A theme of your own has no look. */
export function lookInUse(theme: Pick<ThemeContextValue, 'customTheme' | 'mode' | 'preset' | 'theme'>): { look: LookId | undefined; light: Light } {
  if (theme.customTheme) return { look: undefined, light: theme.mode === 'system' ? 'device' : theme.mode }
  return {
    look: isLook(theme.theme) ? lookOf(theme.preset) : undefined,
    light: followsDevice(theme.theme) ? 'device' : isDarkScheme(theme.theme) ? 'dark' : 'light',
  }
}

/**
 * Puts a built-in theme on. What it takes away, a theme of your own or your
 * changes to the look, can be taken back; with `said`, so can any change.
 */
export function chooseTheme(theme: ThemeContextValue, next: ThemeChoice, said?: string) {
  if (next === theme.theme && !theme.customTheme) return
  const previous: AppearancePreferences = normalizeAppearancePreferences(theme)
  theme.setTheme(next)
  const lost = previous.customTheme
    ? 'Back to a built-in theme'
    : isLook(next) && Object.keys(previous.choices).length
      ? 'Your changes to the look were put back'
      : undefined
  if (said || lost)
    showToast({
      id: 'look',
      title: said ?? lost ?? '',
      description: said ? lost : undefined,
      onUndo: () => theme.replaceAppearance(previous),
    })
}

/** Light, dark or as the device is, in the look or the theme of your own that is on. It can be taken back. */
export function chooseLight(theme: ThemeContextValue, light: Light, said: string) {
  const inUse = lookInUse(theme)
  // Colors alone are only light or only dark, so Quiet stands in for them.
  if (!theme.customTheme) return chooseTheme(theme, themeFor(inUse.look ?? 'quiet', light), said)
  if (inUse.light === light) return
  const previous = normalizeAppearancePreferences(theme)
  theme.setMode(light === 'device' ? 'system' : light)
  showToast({ id: 'look', title: said, onUndo: () => theme.replaceAppearance(previous) })
}
