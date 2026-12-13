import { FormattingToolbar } from '../FormattingToolbar'
import { IconButton } from '../controls'
import { formatShortcut } from '../shortcut'
import type { FormatAction } from './editing'
import { tools } from './markdownTools'

export function MarkdownToolbar({
  controls,
  disabled,
  onFormat,
}: {
  controls: string
  disabled?: boolean
  onFormat: (action: FormatAction) => void
}) {
  return (
    <FormattingToolbar controls={controls}>
      {tools.map(({ action, icon, key, label }) => (
        <IconButton
          disabled={disabled}
          icon={icon}
          key={action}
          label={label}
          onClick={() => onFormat(action)}
          onMouseDown={(event) => event.preventDefault()}
          shortcut={key ? formatShortcut(`mod+${key}`) : undefined}
          size="sm"
        />
      ))}
    </FormattingToolbar>
  )
}
