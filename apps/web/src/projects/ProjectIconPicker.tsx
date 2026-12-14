import { useRef, useState, type CSSProperties, type RefObject } from 'react'

import { Button, Dialog, Icon, IconButton, TextField, swatchFor } from '../ui'
import { SWATCHES, type Swatch } from '../ui/identityModel'
import { useRovingButtons } from '../ui/useRovingButtons'
import { ProjectInitials, type ProjectMark } from './ProjectInitials'
import { projectSymbol, symbolNames, symbols, type SymbolName } from './projectSymbols'
import './projectIcon.css'

function label(name: string) {
  return name[0].toUpperCase() + name.slice(1)
}

export function ProjectIconPicker({ project, disabled, onChange }: {
  project: ProjectMark & { name: string }
  disabled?: boolean
  onChange: (value: string) => void
}) {
  const trigger = useRef<HTMLButtonElement>(null)
  const [open, setOpen] = useState(false)
  const current = projectSymbol(project.icon)
  const action = project.icon ? 'Change icon' : 'Choose icon'
  const description = current ? `${label(current.symbol)}, ${current.swatch}` : project.icon ? 'Emoji' : 'Project key'
  return (
    <div className="aw-project-icon">
      <Button aria-haspopup="dialog" aria-label={`${action}. ${description}`} className="aw-project-icon__trigger"
        aria-disabled={disabled || undefined} ref={trigger} onClick={() => { if (!disabled) setOpen(true) }} variant="ghost">
        <ProjectInitials project={project} size={40} />
        <span>{action}</span>
      </Button>
      {project.icon ? <Button disabled={disabled} onClick={() => { trigger.current?.focus(); onChange('') }} variant="ghost">Remove</Button> : null}
      {open ? <PickerDialog returnFocus={trigger} onClose={() => setOpen(false)} onChange={onChange} project={project} /> : null}
    </div>
  )
}

function PickerDialog({ project, onClose, onChange, returnFocus }: {
  returnFocus: RefObject<HTMLButtonElement | null>
  project: ProjectMark & { name: string }
  onClose: () => void
  onChange: (value: string) => void
}) {
  const saved = projectSymbol(project.icon)
  const [symbol, setSymbol] = useState<SymbolName | null>(saved?.symbol ?? (project.icon ? null : 'layers'))
  const [color, setColor] = useState<Swatch>(saved?.swatch ?? (project.id ? swatchFor(project.id) : 'indigo'))
  const [emoji, setEmoji] = useState(saved ? '' : project.icon ?? '')
  const choices = useRovingButtons('choices')
  const colors = useRovingButtons('choices')
  const icon = symbol ? `${symbol}:${color}` : emoji.trim()
  const invalid = !symbol && icon && (!/\p{Extended_Pictographic}|\p{Regional_Indicator}/u.test(icon) ||
    /[a-z0-9\s]/i.test(icon) || [...icon].length > 16 || [...new Intl.Segmenter().segment(icon)].length !== 1)
  return (
    <Dialog open returnFocus={returnFocus} title="Project icon" width={416} onClose={onClose}
      footer={<>
        <Button onClick={onClose}>Cancel</Button>
        <Button disabled={!icon || Boolean(invalid)} onClick={() => { onChange(icon); onClose() }} variant="primary">Use icon</Button>
      </>}>
      <div className="aw-symbols">
        <div className="aw-symbols__preview">
          <ProjectInitials project={{ ...project, icon: invalid ? '' : icon }} size={48} />
          <div>
            <strong>{project.name.trim() || 'New project'}</strong>
            <span aria-live="polite">{symbol ? `${label(symbol)} · ${label(color)}` : 'Emoji'}</span>
          </div>
        </div>
        <div aria-label="Symbols" className="aw-symbols__grid" role="group" {...choices}>
          {symbolNames.map((name) => (
            <IconButton data-autofocus={symbol === name || undefined} icon={symbols[name]} key={name} label={label(name)} pressed={symbol === name} onClick={() => setSymbol(name)} />
          ))}
        </div>
        <div aria-label="Colors" className="aw-symbols__colors" role="group" {...colors}>
          {SWATCHES.map((swatch) => (
            <Button aria-label={label(swatch)} aria-pressed={symbol !== null && swatch === color} key={swatch}
              onClick={() => { setColor(swatch); setSymbol(symbol ?? 'layers') }} title={label(swatch)} variant="ghost">
              <span style={{ '--tile-bg': `var(--swatch-${swatch})` } as CSSProperties}>
                {symbol && swatch === color ? <Icon name="check" /> : null}
              </span>
            </Button>
          ))}
        </div>
        <TextField label="Or use an emoji" value={symbol ? '' : emoji} placeholder="Paste one emoji"
          onChange={(event) => { setSymbol(null); setEmoji(event.target.value) }}
          error={invalid ? 'Choose a single emoji.' : undefined} />
      </div>
    </Dialog>
  )
}
