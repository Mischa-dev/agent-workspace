import { useState } from 'react'

import { Button } from '../ui'
import { useWorkspaceLayout } from './api'
import { PresetCards } from './LayoutEditor'
import { presetChoices } from './presetChoices'
import { layoutShape, presetName } from './registry'

/** How many choices show before "Show all". */
const FIRST = 8

/** "What's this project for?" on New project: a preset, or the workspace's default. */
export default function PresetPicker({
  onChange,
  organizationId,
  value,
}: {
  onChange: (preset: string | null) => void
  organizationId: string
  value: string | null
}) {
  const workspace = useWorkspaceLayout(organizationId)
  const saved = workspace.data?.savedPresets ?? []
  const fallback = workspace.data?.layout ?? null
  const choices = presetChoices(saved, {
    name: 'Workspace default',
    description: fallback ? `Like other projects here: ${presetName(fallback.preset, saved)}.` : 'Like other projects here: everything shows.',
    shape: layoutShape(fallback, saved),
  })
  // Two rows to start with, so Create project stays in reach: the workspace's
  // own presets and the one picked always show, the rest wait behind a button.
  const [all, setAll] = useState(false)
  const shown = all ? choices : choices.filter((choice, index) => index < FIRST || Boolean(choice.tag) || choice.id === value)
  return (
    <details className="aw-presetpicker">
      <summary>
        Project layout <span>{choices.find((choice) => choice.id === value)?.name ?? 'Workspace default'}</span>
      </summary>
      <p className="aw-presetpicker__hint">Choose which tools appear and what they’re called. You can change these in settings.</p>
      <PresetCards choices={shown} label="What’s this project for?" onChange={onChange} value={value} />
      {shown.length < choices.length ? (
        <div>
          <Button iconEnd="chevron-down" onClick={() => setAll(true)} size="sm" variant="ghost">
            {`Show all ${choices.length}`}
          </Button>
        </div>
      ) : null}
    </details>
  )
}
