//! The harnesses the built-in host drives, by the names the server's code
//! uses for them. They live in the host's crate; the turns the host runs
//! with them are in `hosts::builtin::turns`.

pub(crate) mod registry;

pub use agent_workspace_builtin_host::harness::{
    acp, adapter, claude_cloud, claude_code, codex_app_server, codex_cloud, command_line, demo,
    host, manifest, run_config, secret_fd,
};

pub use adapter::{
    AccountHandle, AccountSummary, HarnessError, HarnessSession, LoginKind, LoginStart,
    ProfileHealth, RateLimitSummary, RateLimitWindow,
};
/// The most pages a harness reads when it lists models, one request each.
pub use codex_app_server::MAX_MODEL_PAGES;
pub use codex_app_server::{CODEX_KIND, codex_manifest};
/// The longest an environment check's command may run.
pub use codex_cloud::COMMAND_TIMEOUT as ENVIRONMENT_CHECK_TIMEOUT;
pub use codex_cloud::{CODEX_CLOUD_KIND, codex_cloud_manifest};
pub use registry::SupervisorRegistry;

pub(crate) use agent_workspace_builtin_host::runtime::recovery::HarnessRecovery as ProviderRecovery;

pub(crate) use crate::hosts::builtin::accounts::ProfileAccount;
