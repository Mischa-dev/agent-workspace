use anyhow::Context;
use tracing_subscriber::{EnvFilter, fmt, layer::SubscriberExt, util::SubscriberInitExt};

/// The filter names the targets to write and how much of each. An error from
/// anything it doesn't name is written too: the libraries under the server
/// report what stops it (no connection can be accepted, say) under their own
/// names, and a filter that lists only the server's would hide exactly that.
/// A filter that sets its own level for everything (`warn`, `off`) wins.
pub fn init_tracing(log_filter: &str) -> anyhow::Result<()> {
    let filter = EnvFilter::try_new(format!("error,{log_filter}")).context("parse log filter")?;

    tracing_subscriber::registry()
        .with(filter)
        .with(
            fmt::layer()
                .json()
                .with_current_span(true)
                .with_span_list(true),
        )
        .try_init()
        .context("initialize tracing subscriber")
}
