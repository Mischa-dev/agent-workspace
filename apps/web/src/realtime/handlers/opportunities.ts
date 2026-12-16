import { opAnswers, type Handler } from './touches'

// Opportunities: one was noticed, taught, moved on, given feedback, stopped
// waiting or expired. The lists and the one open go stale.

const changed: Handler = () => [opAnswers('opportunity_list'), opAnswers('opportunity_get')]

export const opportunityHandlers: Record<string, Handler> = {
  'opportunity.recorded': changed,
  'opportunity.updated': changed,
  'opportunity.responded': changed,
  'opportunity.taught': changed,
  'opportunity.due': changed,
}
