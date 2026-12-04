//! The harness registry lives in the built-in host's crate; the server
//! keeps the cluster its lease comes from beside it.

use std::{ops::Deref, sync::Arc};

#[cfg(test)]
pub use agent_workspace_builtin_host::harness::registry::ShutdownSignal;
pub use agent_workspace_builtin_host::harness::registry::{CustomAdapter, HostLease};

use crate::{
    config::AppConfig, hosts::builtin::transport::InProcess, provider::adapter::HarnessError,
};

/// The harness adapters the server can run agents on, and the cluster whose
/// `builtin-host` lease decides where their turns run.
#[derive(Clone)]
pub struct SupervisorRegistry {
    inner: agent_workspace_builtin_host::harness::registry::SupervisorRegistry,
    cluster: Arc<std::sync::OnceLock<crate::cluster::Cluster>>,
    /// The built-in host's way into this server's own router, while anyone
    /// holds it (`in_process`). Weak: the router holds the state this
    /// registry is part of.
    transport: Arc<std::sync::Mutex<std::sync::Weak<InProcess>>>,
}

impl Deref for SupervisorRegistry {
    type Target = agent_workspace_builtin_host::harness::registry::SupervisorRegistry;

    fn deref(&self) -> &Self::Target {
        &self.inner
    }
}

impl SupervisorRegistry {
    pub fn new(config: &AppConfig) -> Result<Self, HarnessError> {
        Ok(Self {
            inner: agent_workspace_builtin_host::harness::registry::SupervisorRegistry::new(
                &config.harness(),
            )?,
            cluster: Arc::new(std::sync::OnceLock::new()),
            transport: Arc::default(),
        })
    }

    /// The in-process transport every built-in host client of this server
    /// shares: `make` builds it (the whole router) only when nobody holds
    /// one. A running server holds one for its life, so its clients never
    /// build another.
    pub(crate) fn in_process(&self, make: impl FnOnce() -> InProcess) -> Arc<InProcess> {
        let mut held = self
            .transport
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(shared) = held.upgrade() {
            return shared;
        }
        let made = Arc::new(make());
        *held = Arc::downgrade(&made);
        made
    }

    /// The instance whose lease decides where local turns run (K5.3). Set
    /// once when the server starts.
    pub fn set_cluster(&self, cluster: crate::cluster::Cluster) {
        let _ = self.cluster.set(cluster.clone());
        self.inner.set_lease(Arc::new(ClusterLease(cluster)));
    }

    pub fn cluster(&self) -> Option<&crate::cluster::Cluster> {
        self.cluster.get()
    }
}

/// The built-in host's lease as the cluster holds it.
struct ClusterLease(crate::cluster::Cluster);

impl HostLease for ClusterLease {
    fn lost(&self) -> tokio_util::sync::CancellationToken {
        match self.0.held_lease(&crate::cluster::LeaseName::BuiltinHost) {
            Some(lease) => lease.lost.clone(),
            None => {
                let lost = tokio_util::sync::CancellationToken::new();
                lost.cancel();
                lost
            }
        }
    }

    fn released(&self) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send + '_>> {
        Box::pin(self.0.released())
    }
}
