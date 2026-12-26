//! The kernel: the server's decisions that touch no database.
//!
//! Everything here is a pure function of its arguments: no SQL, no clock, no
//! network, no task-local state. The server loads rows and calls these; it
//! decides nothing of its own about what a role allows, whether a need is
//! met, what a retried call gets, whether a job's lease or a cluster lease
//! can still be counted on, or where a run may go next.
//!
//! Being pure is what lets this code be checked harder than the rest:
//!
//! - `proofs` (run with `cargo kani -p agent-workspace-kernel`) proves the
//!   rules people rely on for every input, not the inputs a test thought of:
//!   narrowing a role never adds a permission, a delegated credential never
//!   holds more than its limit or its requester, a read-only credential never
//!   writes, a finished run stays finished.
//! - `tests/properties.rs` checks the same rules, and the ones a bounded
//!   proof can't reach (stored keys, long logs of run events), on generated
//!   inputs with every ordinary test run.
//! - `receipts::model`, `leases::model` and `cluster::model` explore every
//!   order of steps of a protocol with `model_check`, calling the functions
//!   the server runs.
//! - `visibility` is the one rule here the server doesn't run: who sees
//!   which space, conversation and doc, which PostgreSQL decides. It is that
//!   rule worked out a second way, and the server's visibility oracle
//!   compares the two on thousands of generated worlds.
//! - Mutation testing (`.cargo/mutants.toml`, weekly in CI) changes this
//!   code one operator at a time and fails when no test or model notices.
//!
//! Rules for adding to it: no dependency that does I/O (the manifest holds
//! `serde` only, for the stored names of run states), nothing that reads the
//! account's kind, and a proof or a property for every rule a caller relies
//! on.

pub mod cluster;
pub mod decide;
pub mod holding;
pub mod leases;
pub mod model_check;
pub mod permissions;
pub mod pickups;
#[cfg(kani)]
mod proofs;
pub mod receipts;
pub mod roles;
pub mod room;
pub mod runs;
pub mod sign_in;
pub mod visibility;
pub mod wakes;
