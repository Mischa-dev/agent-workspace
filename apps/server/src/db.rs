//! Database work in a tenancy scope (H1.20).
//!
//! [`scoped_tx`] begins a transaction whose first statement, sent with
//! `BEGIN` in one round trip, sets `app.tenancy` transaction-locally to the
//! current [`crate::tenancy::Tenancy`]. [`scoped_one`] runs one piece of
//! work in such a transaction and commits it. Nothing is ever set on the
//! session, so a transaction-mode pooler in front of PostgreSQL is safe:
//! the setting ends with the transaction (R24 rule 3).
//!
//! [`scoped`] stands in for the pool where a query is handed one
//! (`.fetch_one(db::scoped(&state.pool))`): every statement run through it
//! gets a scoped transaction of its own, committed when it finishes, which is
//! [`scoped_one`] without the closure. H1.45 to H1.62 move the pool call
//! sites onto these, one module directory at a time.
//!
//! The call sites that still query the pool outside a scoped transaction are
//! counted per directory by the ratchet in `tenancy/ratchet.json` (H1.44),
//! which may only go down.

use std::{future::Future, panic::Location};

use futures_util::{
    StreamExt, TryStreamExt,
    future::BoxFuture,
    stream::{self, BoxStream},
};
use sqlx::{
    Describe, Either, Execute, Executor, PgConnection, PgPool, Postgres, Row, Transaction,
    postgres::{PgConnectOptions, PgPoolOptions, PgQueryResult, PgRow, PgStatement, PgTypeInfo},
};

use crate::tenancy::{self, Tenancy};

/// How the server connects: the database URL, with as many prepared
/// statements per connection as configured (none behind a transaction-mode
/// pooler, K5.17).
pub fn connect_options(config: &crate::config::AppConfig) -> Result<PgConnectOptions, sqlx::Error> {
    Ok(config
        .database_url
        .expose()
        .parse::<PgConnectOptions>()?
        .statement_cache_capacity(config.database_statement_cache))
}

/// The server's pool, sized and connected as configured.
pub async fn connect(config: &crate::config::AppConfig) -> Result<PgPool, sqlx::Error> {
    let options = connect_options(config)?;
    if requiring_post_quantum() {
        require_post_quantum(&options)
            .await
            .map_err(|reason| sqlx::Error::Configuration(reason.into()))?;
        // The wake listener connects on its own, and may be pointed straight
        // at PostgreSQL past a pooler: its URL must pass the same check.
        if let Some(listen) = config.database_listen_url.as_ref()
            && listen.expose() != config.database_url.expose()
        {
            require_post_quantum_listen(listen.expose())
                .await
                .map_err(|reason| sqlx::Error::Configuration(reason.into()))?;
        }
    }
    pool_options()
        .max_connections(config.database_max_connections)
        .connect_with(options)
        .await
}

/// A pool that only takes back connections with no transaction left open.
///
/// The driver counts a transaction as begun once PostgreSQL has answered its
/// `BEGIN`. A caller that goes away before that (a request whose client hung
/// up, a timeout), or whose `BEGIN` statement fails, leaves a transaction the
/// driver doesn't know it has to roll back. The connection would go back to
/// the pool inside it, and every later caller it was handed to would fail
/// (`25001`, then `25P02`), for as long as the connection lives.
pub fn pool_options() -> PgPoolOptions {
    PgPoolOptions::new()
        .max_lifetime(CONNECTION_LIFETIME)
        .after_release(|connection, _| Box::pin(outside_transaction(connection)))
}

/// Whether a connection being given back is outside any transaction. If it
/// isn't, the pool closes it, which rolls the transaction back, and opens
/// another when one is needed. Nothing is retried.
///
/// Outside a transaction this statement starts its own, so `now()` (when the
/// transaction began) is the statement's own time. In one that is still open
/// `now()` is earlier, and in one that has failed the statement is refused.
/// It runs after the caller has its answer, prepares nothing and sets
/// nothing, so it is safe behind a transaction-mode pooler.
async fn outside_transaction(connection: &mut PgConnection) -> Result<bool, sqlx::Error> {
    let answer = connection
        .fetch_one(sqlx::raw_sql("SELECT now() = statement_timestamp()"))
        .await;
    let left = match answer {
        Ok(row) if row.try_get::<bool, _>(0)? => return Ok(true),
        Ok(_) => "open",
        Err(sqlx::Error::Database(error)) if error.code().as_deref() == Some("25P02") => "failed",
        Err(error) => return Err(error),
    };
    crate::metrics::connection_discarded(left);
    tracing::warn!(
        transaction = left,
        "closed a database connection given back inside a transaction"
    );
    Ok(false)
}

/// How long a pooled connection is kept before it is replaced.
///
/// PostgreSQL keeps a prepared statement and its plan with the connection.
/// On a new connection every statement is parsed again, and PostgreSQL
/// plans each of its first five runs from scratch before it settles on a
/// plan to keep; the pool hands its connections out in turn, so a statement
/// has to run about six times per connection before it is cheap everywhere.
/// The driver's default replaces every connection after 30 minutes, which
/// on anything but a busy server means most requests run on connections
/// that have not got there yet (a task list in a project with 48,000 tasks:
/// 330 ms on a new connection, 17 ms once its plans are kept). A day keeps
/// the plans and still returns whatever a connection's PostgreSQL process
/// has gathered. A connection that is broken is replaced when it is next
/// taken, whatever its age.
const CONNECTION_LIFETIME: std::time::Duration = std::time::Duration::from_secs(24 * 60 * 60);

/// The role the server is connected as, and whether PostgreSQL lets it past
/// the row rules: a superuser, or a role with `BYPASSRLS`, is never bound by
/// row security, however a table is marked, so every tenancy rule would be
/// decoration.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ConnectedRole {
    pub name: String,
    pub superuser: bool,
    pub bypasses_row_rules: bool,
}

impl ConnectedRole {
    /// Why the server must not serve as this role, if it mustn't.
    pub fn problem(&self) -> Option<String> {
        let power = match (self.superuser, self.bypasses_row_rules) {
            (true, _) => "a superuser",
            (false, true) => "allowed to bypass row security (BYPASSRLS)",
            (false, false) => return None,
        };
        Some(format!(
            "the database role \"{}\" is {power}, so PostgreSQL applies no row rules to it and \
             nothing in the database keeps one workspace's rows from another; connect as a plain \
             role that owns the schema (NOSUPERUSER NOBYPASSRLS), see \
             docs/operations/database-role.md",
            self.name
        ))
    }
}

/// Reads the connected role from the catalog.
pub async fn connected_role(pool: &PgPool) -> Result<ConnectedRole, sqlx::Error> {
    let (name, superuser, bypasses_row_rules): (String, bool, bool) = sqlx::query_as(
        "SELECT rolname::text, rolsuper, rolbypassrls FROM pg_roles WHERE rolname = current_user",
    )
    .fetch_one(scoped(pool))
    .await?;
    Ok(ConnectedRole {
        name,
        superuser,
        bypasses_row_rules,
    })
}

/// Before serving: outside development and tests the server refuses a role
/// the row rules don't bind; there it only warns, since a developer's
/// database container starts with one superuser and nothing else.
pub async fn require_row_rules_bind(
    pool: &PgPool,
    environment: crate::config::Environment,
) -> Result<(), sqlx::Error> {
    let Some(problem) = connected_role(pool).await?.problem() else {
        return Ok(());
    };
    if environment.is_production() {
        return Err(sqlx::Error::Configuration(problem.into()));
    }
    tracing::warn!("{problem}");
    Ok(())
}

/// Whether `AGENT_WORKSPACE_TLS_POST_QUANTUM=require` is set.
pub(crate) fn requiring_post_quantum() -> bool {
    agent_workspace_tls::Policy::from_env() == Ok(agent_workspace_tls::Policy::Require)
}

/// [`require_post_quantum`] for `AGENT_WORKSPACE_DATABASE_LISTEN_URL`, saying
/// which URL failed.
async fn require_post_quantum_listen(url: &str) -> Result<(), String> {
    const SETTING: &str = "AGENT_WORKSPACE_DATABASE_LISTEN_URL";
    let options = url
        .parse::<PgConnectOptions>()
        .map_err(|error| format!("{SETTING}: {error}"))?;
    require_post_quantum(&options)
        .await
        .map_err(|reason| format!("{SETTING}: {reason}"))
}

/// Under `AGENT_WORKSPACE_TLS_POST_QUANTUM=require`, a database across the
/// network must take TLS and settle on the post-quantum hybrid. sqlx builds
/// its own TLS (it offers the hybrid first, but would fall back to X25519),
/// so the server asks the database itself once, before connecting, and
/// refuses to start otherwise; the URL's `sslmode` must insist on TLS too,
/// so no connection made from it can go without. A Unix socket or a
/// loopback address never leaves the machine and needs neither.
pub(crate) async fn require_post_quantum(options: &PgConnectOptions) -> Result<(), String> {
    use sqlx::postgres::PgSslMode;
    let host = options.get_host();
    let local = options.get_socket().is_some()
        || host.starts_with('/')
        || host.eq_ignore_ascii_case("localhost")
        || host
            .trim_start_matches('[')
            .trim_end_matches(']')
            .parse::<std::net::IpAddr>()
            .is_ok_and(|address| address.to_canonical().is_loopback());
    if local {
        return Ok(());
    }
    const REQUIRED: &str = "AGENT_WORKSPACE_TLS_POST_QUANTUM=require";
    // disable, allow and prefer all let a connection go without TLS (prefer
    // whenever the server, or someone in the way, declines it); every
    // connection made from this URL must insist on it.
    if !matches!(
        options.get_ssl_mode(),
        PgSslMode::Require | PgSslMode::VerifyCa | PgSslMode::VerifyFull
    ) {
        return Err(format!(
            "{REQUIRED}, but the database URL lets a connection go without TLS: set sslmode=require, verify-ca or verify-full"
        ));
    }
    match agent_workspace_tls::probe_postgres(
        host,
        options.get_port(),
        agent_workspace_tls::Policy::Require,
        std::time::Duration::from_secs(10),
    )
    .await
    {
        Ok(Some(negotiated)) if negotiated.post_quantum() => Ok(()),
        Ok(Some(negotiated)) => Err(format!(
            "{REQUIRED}, but the database settled on {}",
            negotiated.key_exchange_name()
        )),
        Ok(None) => Err(format!("{REQUIRED}, but the database doesn't take TLS")),
        Err(error) => Err(format!(
            "{REQUIRED}, but the database couldn't agree on X25519MLKEM768: {error}"
        )),
    }
}

/// Begins a transaction in the current tenancy scope.
///
/// Every scoped transaction is strict (H1.63): row rules refuse tenant rows
/// outside its scope. With no scope at all (a background loop not yet given
/// one) it sees no tenant rows, and the call site is logged once and
/// counted.
#[track_caller]
pub fn scoped_tx(
    pool: &PgPool,
) -> impl Future<Output = Result<Transaction<'static, Postgres>, sqlx::Error>> + '_ {
    begin_scoped(pool, Location::caller(), "")
}

/// A read-only snapshot in the current tenancy scope: [`scoped_tx`] begun
/// `ISOLATION LEVEL REPEATABLE READ, READ ONLY`, for reads that must agree
/// with each other (a page of results and its count). The mode is set by the
/// `BEGIN` itself, since nothing may run before it.
#[track_caller]
pub fn scoped_snapshot(
    pool: &PgPool,
) -> impl Future<Output = Result<Transaction<'static, Postgres>, sqlx::Error>> + '_ {
    begin_scoped(
        pool,
        Location::caller(),
        " ISOLATION LEVEL REPEATABLE READ, READ ONLY",
    )
}

async fn begin_scoped(
    pool: &PgPool,
    caller: &'static Location<'static>,
    mode: &'static str,
) -> Result<Transaction<'static, Postgres>, sqlx::Error> {
    let tenancy = tenancy::resolved(pool).await?;
    crate::metrics::tenancy_transaction(tenancy.as_ref().map_or("unscoped", Tenancy::kind));
    // Strict (H1.63): row rules refuse every tenant row outside the scope,
    // and a transaction with no scope at all sees none.
    //
    // JIT compilation is off for the transaction. PostgreSQL compiles a
    // query it estimates as dear (over `jit_above_cost`, 100,000), again on
    // every run, and the row rules on each table push a query that reads a
    // page of rows over that: the inbox's list spent 340 ms compiling and
    // 24 ms running. Nothing here reads enough rows to earn that back. It
    // rides on the statement that sets the scope, for the transaction only
    // (rule 14).
    //
    // What the call acts on rides along too (`events::chain`): everything
    // written in the transaction says what woke whoever writes it.
    let cause = crate::events::chain::setting();
    match tenancy {
        Some(tenancy) => {
            pool.begin_with(format!(
                "BEGIN{mode}; SELECT set_config('app.tenancy', '{}', true), \
                 set_config('app.tenancy_strict', 'on', true), set_config('jit', 'off', true), \
                 set_config('aw.cause', '{cause}', true)",
                tenancy.setting()
            ))
            .await
        }
        None => {
            observe_unscoped(caller);
            pool.begin_with(format!(
                "BEGIN{mode}; SELECT set_config('app.tenancy_strict', 'on', true), \
                 set_config('jit', 'off', true), set_config('aw.cause', '{cause}', true)"
            ))
            .await
        }
    }
}

/// Runs `work` on a connection inside a scoped transaction and commits it:
/// for a single statement that used to run on the pool.
///
/// ```ignore
/// let name = db::scoped_one(&state.pool, async |connection| {
///     sqlx::query_scalar::<_, String>("SELECT name FROM projects WHERE id = $1")
///         .bind(project_id)
///         .fetch_one(connection)
///         .await
/// })
/// .await?;
/// ```
#[track_caller]
pub fn scoped_one<'p, T, E, F>(pool: &'p PgPool, work: F) -> impl Future<Output = Result<T, E>> + 'p
where
    F: AsyncFnOnce(&mut PgConnection) -> Result<T, E> + 'p,
    E: From<sqlx::Error>,
{
    let begin = scoped_tx(pool);
    async move {
        let mut transaction = begin.await?;
        let value = work(&mut *transaction).await?;
        transaction.commit().await?;
        Ok(value)
    }
}

/// The pool, with every statement in a scoped transaction of its own: hand
/// it to a query where the pool used to go.
///
/// ```ignore
/// let name = sqlx::query_scalar::<_, String>("SELECT name FROM projects WHERE id = $1")
///     .bind(project_id)
///     .fetch_one(db::scoped(&state.pool))
///     .await?;
/// ```
///
/// Each statement begins its transaction with the current scope set (as
/// [`scoped_tx`] does) and commits it once the statement's results are in.
/// A streamed query (`fetch`) reads its rows before the first is yielded,
/// since the transaction has to end; work through a large result set in a
/// [`scoped_tx`] instead.
#[derive(Clone, Copy, Debug)]
pub struct Scoped<'p> {
    pool: &'p PgPool,
    caller: &'static Location<'static>,
}

/// The pool `pool`, scoped: see [`Scoped`].
#[track_caller]
pub fn scoped(pool: &PgPool) -> Scoped<'_> {
    Scoped {
        pool,
        caller: Location::caller(),
    }
}

impl<'p> Executor<'p> for Scoped<'p> {
    type Database = Postgres;

    fn fetch_many<'e, 'q: 'e, E>(
        self,
        query: E,
    ) -> BoxStream<'e, Result<Either<PgQueryResult, PgRow>, sqlx::Error>>
    where
        'p: 'e,
        E: 'q + Execute<'q, Postgres>,
    {
        stream::once(async move {
            let mut transaction = begin_scoped(self.pool, self.caller, "").await?;
            let steps = (&mut *transaction)
                .fetch_many(query)
                .try_collect::<Vec<_>>()
                .await?;
            transaction.commit().await?;
            Ok::<_, sqlx::Error>(stream::iter(steps.into_iter().map(Ok)))
        })
        .try_flatten()
        .boxed()
    }

    fn fetch_optional<'e, 'q: 'e, E>(
        self,
        query: E,
    ) -> BoxFuture<'e, Result<Option<PgRow>, sqlx::Error>>
    where
        'p: 'e,
        E: 'q + Execute<'q, Postgres>,
    {
        Box::pin(async move {
            let mut transaction = begin_scoped(self.pool, self.caller, "").await?;
            let row = (&mut *transaction).fetch_optional(query).await?;
            transaction.commit().await?;
            Ok(row)
        })
    }

    fn prepare_with<'e, 'q: 'e>(
        self,
        sql: &'q str,
        parameters: &'e [PgTypeInfo],
    ) -> BoxFuture<'e, Result<PgStatement<'q>, sqlx::Error>>
    where
        'p: 'e,
    {
        self.pool.prepare_with(sql, parameters)
    }

    fn describe<'e, 'q: 'e>(
        self,
        sql: &'q str,
    ) -> BoxFuture<'e, Result<Describe<Postgres>, sqlx::Error>>
    where
        'p: 'e,
    {
        self.pool.describe(sql)
    }
}

/// Counts a call site that began a transaction with no tenancy scope in the
/// metrics (`aw_tenancy_unscoped_sites_total`), and logs it the first time.
fn observe_unscoped(caller: &'static Location<'static>) {
    if crate::metrics::unscoped_call_site(caller.file(), caller.line()) {
        tracing::warn!(
            target: "agent_workspace::tenancy",
            file = caller.file(),
            line = caller.line(),
            "a scoped transaction began with no tenancy scope"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_plain_role_may_serve() {
        let role = |superuser, bypasses_row_rules| ConnectedRole {
            name: "app".to_owned(),
            superuser,
            bypasses_row_rules,
        };
        assert_eq!(role(false, false).problem(), None);
        let superuser = role(true, false).problem().expect("a superuser is refused");
        assert!(superuser.contains("\"app\" is a superuser"), "{superuser}");
        let bypass = role(false, true).problem().expect("BYPASSRLS is refused");
        assert!(bypass.contains("BYPASSRLS"), "{bypass}");
        assert!(role(true, true).problem().is_some());
    }

    #[tokio::test]
    async fn requiring_post_quantum_skips_only_local_databases() {
        for local in [
            "postgres://u@127.0.0.1:5432/d?sslmode=disable",
            "postgres://u@localhost/d?sslmode=disable",
            "postgres://u@[::1]/d?sslmode=disable",
            "postgres://u@[::ffff:127.0.0.1]/d?sslmode=disable",
            "postgres://u@%2Frun%2Fpostgresql/d",
        ] {
            let options = local.parse::<PgConnectOptions>().expect("options");
            assert_eq!(require_post_quantum(&options).await, Ok(()), "{local}");
        }
        for mode in ["disable", "allow", "prefer"] {
            let remote = format!("postgres://u@db.example.invalid/d?sslmode={mode}")
                .parse::<PgConnectOptions>()
                .expect("options");
            let refused = require_post_quantum(&remote).await.expect_err(mode);
            assert!(refused.contains("sslmode=require"), "{mode}: {refused}");
        }
    }

    #[tokio::test]
    async fn requiring_post_quantum_checks_a_separate_listen_url() {
        assert_eq!(
            require_post_quantum_listen("postgres://u@127.0.0.1:5432/d?sslmode=disable").await,
            Ok(())
        );
        for mode in ["disable", "allow", "prefer"] {
            let refused = require_post_quantum_listen(&format!(
                "postgres://u@db.example.invalid/d?sslmode={mode}"
            ))
            .await
            .expect_err(mode);
            assert!(
                refused.starts_with("AGENT_WORKSPACE_DATABASE_LISTEN_URL: ")
                    && refused.contains("sslmode=require"),
                "{mode}: {refused}"
            );
        }
    }
}
