import { SelectField, showToast } from '../../ui'
import { useChangeControl, useControl } from './ask'
import { Answered, NotSaved } from './ControlPart'
import { modelGroups, type ModelPart } from './model'

const SEPARATOR = '\n'

/** The model it thinks with, from the ones its computer can use. Used from its next message. */
export function ModelControl({ account, name, readOnly }: { account: string; name: string; readOnly: boolean }) {
  const asked = useControl(account, 'model')
  const change = useChangeControl(account, 'model', (now, answer) => {
    const next = answer as { model?: ModelPart['model'] | { model: string }; provider?: string | null }
    const model = typeof next.model === 'object' ? next.model.model : next.model
    return now && model !== undefined ? { ...now, model, provider: next.provider ?? now.provider } : now
  })
  return (
    <Answered asked={asked} label="Asking its computer for the models">
      {(part) => {
        const groups = modelGroups(part)
        if (!groups.length) return <p className="aw-quiet">{name} doesn’t say which models it can use. It’s chosen in the program itself.</p>
        const options = (models: { id: string; title: string }[], provider: string) =>
          models.map((model) => (
            <option key={model.id} value={`${provider}${SEPARATOR}${model.id}`}>
              {model.title}
            </option>
          ))
        return (
          <div className="aw-control__form">
            <SelectField
              disabled={readOnly || change.isPending}
              hint="Used from its next message."
              id={`${account}-model`}
              label="Model"
              onChange={(event) => {
                const [provider, model] = event.target.value.split(SEPARATOR)
                change.mutate(provider ? { provider, model } : { model }, {
                  onSuccess: () => showToast({ tone: 'success', title: `${name}’s model changed` }),
                })
              }}
              value={change.isPending ? undefined : `${part.providers ? (part.provider ?? '') : ''}${SEPARATOR}${part.model}`}
            >
              {groups.map((group) =>
                group.name ? (
                  <optgroup key={group.id} label={group.name}>
                    {options(group.models, group.id)}
                  </optgroup>
                ) : (
                  options(group.models, group.id)
                ),
              )}
            </SelectField>
            <NotSaved error={change.error} />
          </div>
        )
      }}
    </Answered>
  )
}
