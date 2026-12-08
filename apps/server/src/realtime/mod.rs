//! Live updates (K5 3.4). Browsers connect the live contract's way
//! (`contract`, `docs/contracts/live.md`): a signed ticket from `api`, one
//! socket on the live side. `hub` is this instance's live side and what a
//! resume reads from the log; `wake` is the one listening connection that
//! says when to look; `tail` follows the event log on every instance and
//! feeds the hub (K5.5); `ephemeral` carries what is never stored between
//! instances; `presence` is who holds a ticket that works; `kept` says which
//! accounts a restricted thing's frames go to.

pub mod contract;
pub mod documents;
pub mod ephemeral;
mod frame;
mod hub;
mod kept;
pub mod log_moved;
pub mod presence;
mod subscriptions;
pub mod tail;
pub mod wake;
mod wire;

pub use frame::FRAME_VERSION;
pub use hub::*;
