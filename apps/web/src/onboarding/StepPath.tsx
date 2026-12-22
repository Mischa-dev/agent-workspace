import { Icon } from '../ui'
import { STEP_TITLES, type OnboardingStep, type OnboardingStepId } from './api'
import './onboarding.css'

/** Where you are in setup. Once there's an account every step can be opened, done or not. */
export function StepPath({
  active,
  onGoTo,
  steps,
}: {
  active: OnboardingStepId | null
  onGoTo?: (id: OnboardingStepId) => void
  steps: Pick<OnboardingStep, 'id' | 'done' | 'skipped'>[]
}) {
  return (
    <nav aria-label="Setup steps" className="aw-onboarding__steps" data-part="setup-steps">
      <ol>
        {steps.map((step, index) => {
          const shared = {
            'aria-current': step.id === active ? ('step' as const) : undefined,
            className: 'aw-onboarding__step',
            'data-state': step.done ? 'done' : step.skipped ? 'later' : 'todo',
          }
          const inside = (
            <>
              <span aria-hidden="true" className="aw-onboarding__mark">
                {step.done ? <Icon name="check" size={14} /> : index + 1}
              </span>
              <span className="aw-onboarding__stepname">{STEP_TITLES[step.id]}</span>
              <span className="aw-sr-only">{step.done ? ', done' : step.skipped ? ', left for later' : ''}</span>
            </>
          )
          return (
            <li key={step.id}>
              {onGoTo ? (
                <button {...shared} onClick={() => onGoTo(step.id)} type="button">
                  {inside}
                </button>
              ) : (
                <span {...shared}>{inside}</span>
              )}
            </li>
          )
        })}
      </ol>
    </nav>
  )
}
