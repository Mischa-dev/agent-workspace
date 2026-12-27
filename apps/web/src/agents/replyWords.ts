// Plain words for why an agent was asked and where a request stands
// (AWD-338). The server's keys are in `crates/kernel/src/wakes.rs`.

/** Why it was asked, as a short phrase. */
export const BECAUSE_WORDS: Record<string, string> = {
  direct: 'in a DM',
  named: 'named',
  group: 'in a group',
  follow_up: 'following up',
  joins_in: 'joining in',
  note: 'a note',
  offered: 'its turn to look',
}

/** Where a request stands. */
export const STATUS_WORDS: Record<string, string> = {
  pending: 'Waiting',
  claimed: 'Working',
  replied: 'Answered',
  passed: 'Passed',
  released: 'Handed back',
  expired: 'Lapsed',
  superseded: 'Replaced',
  cancelled: 'Stopped',
}
