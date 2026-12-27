// Plain words for why an agent was asked and where a request stands
// (AWD-338). The server's keys are in `crates/kernel/src/wakes.rs`.

/** Why it was asked, as a short phrase. */
export const BECAUSE_WORDS: Record<string, string> = {
  direct: 'in a DM',
  named: 'named',
  group: 'in a group',
  follow_up: 'following up',
  joins_in: 'heard by everyone',
  note: 'a note',
  ready: 'a ready task',
  check: 'finished work to check',
  notice: 'word about a task',
}

/** Where a request stands. */
export const STATUS_WORDS: Record<string, string> = {
  pending: 'Waiting',
  claimed: 'Working',
  replied: 'Answered',
  passed: 'Stayed quiet',
  released: 'Handed back',
  expired: 'Lapsed',
  superseded: 'Replaced',
  cancelled: 'Stopped',
}
