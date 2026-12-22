import { TimeZoneField } from '../settings/TimeZoneField'
import { Checkbox, SelectField, TextField } from '../ui'
import './automations.css'
import { WEEKDAYS } from './ruleModel'
import type { Schedule } from './schedule'

/** When something runs on its own: how often, on which days, at what time and where that time is. */
export function ScheduleFields({ onChange, schedule }: { onChange: (schedule: Schedule) => void; schedule: Schedule }) {
  return (
    <>
      <div className="aw-rule-inline">
        <SelectField
          id="rule-schedule-frequency"
          label="Repeats"
          onChange={(event) => onChange({ ...schedule, frequency: event.target.value as Schedule['frequency'] })}
          value={schedule.frequency}
        >
          <option value="daily">Daily</option>
          <option value="weekly">Weekly</option>
          <option value="monthly">Monthly</option>
        </SelectField>
        <TextField
          id="rule-schedule-every"
          label="Every"
          max={52}
          min={1}
          onChange={(event) => onChange({ ...schedule, every: Math.max(1, Number(event.target.value) || 1) })}
          type="number"
          value={schedule.every}
        />
        <TextField id="rule-schedule-time" label="At" onChange={(event) => onChange({ ...schedule, time: event.target.value })} type="time" value={schedule.time} />
      </div>
      {schedule.frequency === 'weekly' && (
        <div aria-label="On" className="aw-rule-choices aw-rule-choices--row" role="group">
          {WEEKDAYS.map((day, index) => (
            <Checkbox
              checked={schedule.weekdays?.includes(index + 1) ?? false}
              key={day}
              label={day}
              onChange={(checked) =>
                onChange({
                  ...schedule,
                  weekdays: checked ? [...(schedule.weekdays ?? []), index + 1].sort() : (schedule.weekdays ?? []).filter((entry) => entry !== index + 1),
                })
              }
            />
          ))}
        </div>
      )}
      {schedule.frequency === 'monthly' && (
        <TextField
          id="rule-schedule-day"
          label="On day"
          max={31}
          min={1}
          onChange={(event) => onChange({ ...schedule, monthDay: Number(event.target.value) || null })}
          type="number"
          value={schedule.monthDay ?? ''}
        />
      )}
      <TimeZoneField id="rule-schedule-timezone" onChange={(timezone) => onChange({ ...schedule, timezone })} value={schedule.timezone} />
    </>
  )
}
