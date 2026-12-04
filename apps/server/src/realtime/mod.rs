//! Live updates (K5 3.4). `hub` is the in-process fan-out to browsers'
//! sockets; `wake` is the one listening connection that says when to look;
//! `tail` follows the event log on every instance and feeds the hub (K5.5);
//! `ephemeral` carries what is never stored between instances.

pub mod contract;
pub mod documents;
pub mod ephemeral;
pub mod follow;
mod frame;
mod hub;
pub mod log_moved;
pub mod presence;
mod subscriptions;
pub mod tail;
pub mod wake;
mod wire;

pub use frame::FRAME_VERSION;
pub use hub::*;
