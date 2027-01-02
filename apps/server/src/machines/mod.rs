//! The Machine view of an agent's home: an agent with a machine of its own
//! (a laptop, a server, a container) reports what it looks like, and the
//! people who manage the agent see it. Nothing here knows any particular
//! agent: the report is the generic `machine-report/1` shape, kept whole as
//! the agent sent it, latest only, one per machine name.

pub mod ops;
