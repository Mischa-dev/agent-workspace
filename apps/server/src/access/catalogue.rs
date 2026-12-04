//! The permission catalogue (K1 §3.3, K1.9): every permission a role can
//! hold, its module, where it applies, its built-in defaults, and its shape.
//! It lives in the kernel crate (`crates/kernel/src/permissions.rs`), where
//! the set maths is proved; this is its name in the server.

pub use agent_workspace_kernel::permissions::*;
