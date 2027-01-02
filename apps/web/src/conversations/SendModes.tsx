import { SegmentedControl } from '../ui'
import { SEND_MODES, type SendMode, type SendModes } from './sendModesModel'
import './live.css'

/** The choice above the message box, where there is room for it. On a phone it is in the box's + menu. */
export function SendModesBar({ modes }: { modes: SendModes }) {
  return (
    <div className="aw-while" data-part="while-working">
      <span className="aw-while__label">{`While ${modes.who} ${modes.several ? 'work' : 'works'}`}</span>
      <SegmentedControl<SendMode> label={`How your message reaches ${modes.who}`} onChange={modes.onChange} options={SEND_MODES} value={modes.value} />
    </div>
  )
}
