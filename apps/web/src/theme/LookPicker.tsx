import type { ReactNode } from 'react'

import { Button, Section, SegmentedControl } from '../ui'
import { useRovingButtons } from '../ui/useRovingButtons'
import { CHOICE_LIST } from './contract'
import type { ChoiceId, Look } from './looks'
import { followsDevice, isLook, resolvePreset, type ThemeChoice } from './preferences'
import { isDarkScheme, presetChoices, type ThemePreset } from './slots'
import { PresetMini } from './ThemePreview'
import { useTheme } from './themeContext'

const LOOKS = [
  { id: 'quiet', name: 'Quiet', note: 'Calm and professional' },
  { id: 'desk', name: 'Desk', note: 'Everything on one screen' },
  { id: 'studio', name: 'Studio', note: 'Playful, agents as characters' },
  { id: 'paper', name: 'Paper', note: 'Warm, for reading' },
  { id: 'arcade', name: 'Arcade', note: 'Loud and colorful' },
  { id: 'terminal', name: 'Terminal', note: 'One typeface, no corners' },
] as const satisfies readonly { id: ThemePreset; name: string; note: string }[]

type LookId = (typeof LOOKS)[number]['id']
type Light = 'device' | 'light' | 'dark'

/** The choice that shows a look light, dark, or as the device is. */
function themeFor(look: LookId, light: Light): ThemeChoice {
  if (light === 'light') return look
  if (light === 'dark') return `${look}-dark`
  return look === 'quiet' ? 'system' : `system-${look}`
}

/** Whole looks: one click changes colours, shapes and how the app is arranged. */
export function LookPicker({ onChoose }: { onChoose: (theme: ThemeChoice) => void }) {
  const theme = useTheme()
  const roving = useRovingButtons('choices')
  const light: Light = followsDevice(theme.theme) ? 'device' : isDarkScheme(theme.theme) ? 'dark' : 'light'
  const base = theme.preset.replace(/-dark$/, '')
  const picked = theme.customTheme || !isLook(theme.theme) ? undefined : LOOKS.find((look) => look.id === base)?.id
  return (
    <Section title="Look">
      <div {...roving} aria-description="Browse with the arrow keys. Press Space to apply a look." aria-label="Look" className="aw-looks" role="radiogroup">
        {LOOKS.map((look) => (
          <button
            aria-checked={picked === look.id}
            className="aw-look"
            key={look.id}
            onClick={() => onChoose(themeFor(look.id, light))}
            role="radio"
            type="button"
          >
            <PresetMini
              id={resolvePreset(themeFor(look.id, light), theme.shownMode === 'dark')}
              look={presetChoices(look.id)}
            />
            <span className="aw-look__name">{look.name}</span>
            <span className="aw-look__note">{look.note}</span>
          </button>
        ))}
      </div>
      {picked ? (
        <div className="aw-appearance__row">
          <div>
            <p className="aw-appearance__label">Light or dark</p>
          </div>
          <SegmentedControl
            label="Light or dark"
            onChange={(next) => onChoose(themeFor(picked, next))}
            options={[
              { value: 'device', label: 'Match device' },
              { value: 'light', label: 'Light' },
              { value: 'dark', label: 'Dark' },
            ]}
            value={light}
          />
        </div>
      ) : null}
    </Section>
  )
}

/** One thing at a time, over whichever look is on. */
export function MakeItYours({ children }: { children: ReactNode }) {
  const theme = useTheme()
  const changed = Object.keys(theme.choices).length > 0
  return (
    <Section
      actions={
        changed ? (
          <Button
            icon="undo"
            onClick={() => theme.replaceChoices({})}
            size="sm"
            variant="ghost"
          >
            Put it all back
          </Button>
        ) : null
      }
      description="Change one thing at a time. It works with every look and every set of colors."
      title="Make it yours"
    >
      {CHOICE_LIST.map((choice) => (
        <div className="aw-appearance__row" key={choice.id}>
          <div>
            <p className="aw-appearance__label">{choice.label}</p>
            <p className="aw-appearance__hint">{choice.hint}</p>
          </div>
          <SegmentedControl
            label={choice.label}
            onChange={(value) => theme.setChoice(choice.id, value as Look[ChoiceId])}
            options={choice.options.map((option) => ({ value: option.id, label: option.label }))}
            value={theme.look[choice.id] as string}
          />
        </div>
      ))}
      {children}
    </Section>
  )
}
