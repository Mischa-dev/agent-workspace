#![forbid(unsafe_code)]

use std::{collections::BTreeMap, future::IntoFuture, sync::Arc};

use agent_workspace_server::{
    bootstrap, config::AppConfig, mcp, migration_preflight, retention, seed, server::Server,
    shutdown_signal, startup, telemetry::init_tracing, work_items,
};
use anyhow::{Context, bail};
use tokio::{net::TcpListener, sync::watch};
use uuid::Uuid;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    // Help, the version and "that isn't a command" are answered before any
    // setting is read or anything connects: every command below migrates the
    // database first, so a mistyped one must not get that far.
    {
        use agent_workspace_server::cli::{self, FirstStep};
        let mut arguments = std::env::args().skip(1);
        let first = arguments.next();
        match cli::first_step(first.as_deref()) {
            FirstStep::Run => {}
            FirstStep::Help => {
                match arguments.next() {
                    Some(name) => match cli::command_help(&name) {
                        Some(text) => print!("{text}"),
                        None => {
                            eprint!("{}", cli::unknown_text(&name));
                            std::process::exit(2);
                        }
                    },
                    None => print!("{}", cli::help_text()),
                }
                return Ok(());
            }
            FirstStep::Version => {
                println!("{}", cli::version_line());
                return Ok(());
            }
            FirstStep::Unknown(name) => {
                eprint!("{}", cli::unknown_text(&name));
                std::process::exit(2);
            }
        }
    }
    // Every TLS connection this process opens offers the post-quantum key
    // exchange first; a policy it can't read stops it here, before anything
    // connects.
    agent_workspace_tls::Policy::from_env()?;
    agent_workspace_tls::install_default();
    // Runs without the service configuration: the restore drill pipes secret
    // rows from a spare database in and gets counts back.
    if std::env::args().nth(1).as_deref() == Some("secrets-verify-export") {
        return verify_secret_export();
    }
    // Restoring runs without the service configuration too: it names its
    // own (empty) target database and data root.
    if std::env::args().nth(1).as_deref() == Some("restore") {
        return restore_command().await;
    }
    // The container's health check: is the server here ready? Reads only
    // its address, so it works with nothing else configured.
    if std::env::args().nth(1).as_deref() == Some("health") {
        return health_command().await;
    }
    // Which key exchange outside services settle on; needs no configuration.
    if std::env::args().nth(1).as_deref() == Some("tls-check") {
        return tls_check_command().await;
    }
    let config = Arc::new(AppConfig::load().context("load application configuration")?);
    init_tracing(&config.log_filter)?;
    // Each live connection holds an open file; see `open_files`.
    let open_files = agent_workspace_server::open_files::raise();
    agent_workspace_server::link_previews::set_server_switch(config.link_previews);
    agent_workspace_server::link_previews::set_own_origins(&config);
    // The link that opens first-run setup with the code filled in. It reads
    // this process's data root and nothing else: no database, no migration.
    // The code goes to whoever ran the command, never to the log.
    if std::env::args().nth(1).as_deref() == Some("setup-link") {
        return setup_link_command(&config);
    }
    // Backups read the database as it is, before migrations change it.
    if std::env::args().nth(1).as_deref() == Some("backup") {
        return backup_command(&config).await;
    }

    let pool = agent_workspace_server::db::connect(&config)
        .await
        .context("connect to PostgreSQL")?;

    // Before anything that changes the database: the release script runs this
    // with a new build to see whether it can take over.
    // `doctor` is the same check under the name people try first.
    let checking = std::env::args().nth(1).as_deref() == Some("preflight")
        || std::env::args().nth(1).as_deref() == Some("doctor");
    if checking {
        // Host-only, across every workspace (its mail transports and more).
        let rehearsing = !std::env::args().any(|argument| argument == "--no-rehearsal");
        let report = agent_workspace_server::tenancy::system(
            "server.operator",
            Box::pin(agent_workspace_server::preflight::before_a_release(
                &config, &pool, rehearsing,
            )),
        )
        .await?;
        report.print();
        if report.failed() {
            bail!("the checks found problems (the lines marked FAIL above)");
        }
        return Ok(());
    }

    // The host's updater asks before the new build's migrations run, and
    // must get its answer from either build without changing anything else.
    if std::env::args().nth(1).as_deref() == Some("server-update") {
        let arguments = std::env::args().skip(2).collect::<Vec<_>>();
        let answer = agent_workspace_server::tenancy::system(
            "server.operator",
            Box::pin(agent_workspace_server::server_updates::command::run(
                &config, &pool, &arguments,
            )),
        )
        .await?;
        println!("{answer}");
        return Ok(());
    }

    // Serving (no subcommand): never as a role PostgreSQL lets past the row
    // rules. Checked before anything is served or migrated.
    if std::env::args().nth(1).is_none() {
        agent_workspace_server::tenancy::system(
            "server.operator",
            agent_workspace_server::db::require_row_rules_bind(&pool, config.environment),
        )
        .await
        .context("check the database role")?;
    }

    // Serving (no subcommand): take the address now, so a probe sees the
    // server starting (`/health/ready` 503 with the step) instead of nothing
    // while it migrates (H1.13).
    // An instance without `api` or `live` serves health checks only, on
    // their own address when one is set (K5.7).
    let address = if config.roles.api || config.roles.live {
        config.server_addr
    } else {
        config.health_addr.unwrap_or(config.server_addr)
    };
    let mut starting = if std::env::args().nth(1).is_none() {
        let listener = std::net::TcpListener::bind(address)
            .with_context(|| format!("bind application server to {address}"))?;
        listener
            .set_nonblocking(true)
            .context("make the application listener non-blocking")?;
        let (step, step_receiver) = watch::channel("migrating");
        let (done, done_receiver) = watch::channel(false);
        let answering = TcpListener::from_std(
            listener
                .try_clone()
                .context("share the application listener")?,
        )
        .context("listen while starting")?;
        let answerer: Answerer = Box::pin(
            axum::serve(
                answering,
                agent_workspace_server::health::startup_router(step_receiver).into_make_service(),
            )
            .with_graceful_shutdown(wait_for_shutdown(done_receiver))
            .into_future(),
        );
        Some(Starting {
            listener,
            step,
            done,
            answerer: Some(answerer),
        })
    } else {
        None
    };

    let migrate = async {
        let migration_preflight = migration_preflight::prepare_m3_upgrade(&pool, &config)
            .await
            .context("prepare legacy data for M3 migration")?;
        if migration_preflight.required {
            tracing::warn!(
                profile_paths_repaired = migration_preflight.profile_paths_repaired,
                repository_paths_repaired = migration_preflight.repository_paths_repaired,
                workers_disabled = migration_preflight.workers_disabled,
                "prepared legacy execution data for the M3 migration"
            );
        }
        let repository_preflight =
            migration_preflight::prepare_m3_repository_upgrade(&pool, &config)
                .await
                .context("prepare canonical M3 repository mirrors")?;
        if repository_preflight.required {
            tracing::warn!(
                mirrors_adopted = repository_preflight.mirrors_adopted,
                "prepared retained repository mirrors for the canonical M3 layout"
            );
        }

        sqlx::migrate!()
            .run(&pool)
            .await
            .context("apply database migrations")?;
        // Both read and write every workspace's rows: under strict row rules
        // they run server-wide, or they would see none.
        let reconciled_roles = agent_workspace_server::tenancy::system(
            "server.operator",
            agent_workspace_server::roles::reconcile(&pool),
        )
        .await
        .context("reconcile role permissions with the catalogue")?;
        if reconciled_roles > 0 {
            tracing::info!(
                reconciled_roles,
                "reconciled role permissions with the catalogue"
            );
        }
        let provisioned_workflows = agent_workspace_server::tenancy::system(
            "server.operator",
            work_items::provision_missing_default_workflows(&pool),
        )
        .await
        .context("provision default Work Item workflows")?;
        if provisioned_workflows > 0 {
            tracing::info!(
                provisioned_workflows,
                "provisioned default Work Item workflows"
            );
        }
        // A restored database carries message positions from the server it
        // was dumped from (AWD-220).
        let rebased_messages = agent_workspace_server::tenancy::system(
            "server.operator",
            agent_workspace_server::conversations::catch_up::rebase_positions(&pool),
        )
        .await
        .context("rebase restored message positions")?;
        if rebased_messages > 0 {
            tracing::info!(rebased_messages, "rebased restored message positions");
        }
        Ok::<_, anyhow::Error>(())
    };
    // Serving, only `work` migrates: an `api` or `live` instance starts cold
    // and answers "not ready" until the schema is its release's (K5.18).
    // Every command migrates first; `migrate` does nothing else.
    let serving = std::env::args().nth(1).is_none();
    if !serving || config.roles.work {
        // Under the `server.startup` lease (H1.15): one process at a time.
        let step = starting.as_ref().map(|starting| starting.step.clone());
        let waiting = move || {
            if let Some(step) = step {
                let _ = step.send("waiting");
            }
        };
        while_starting(
            &mut starting,
            startup::under_lease(&pool, config.startup_wait, waiting, migrate),
        )
        .await?;
    } else {
        drop(migrate);
    }
    if let Some(starting) = &starting {
        let _ = starting.step.send("starting");
    }

    let mut arguments = std::env::args().skip(1);
    match arguments.next().as_deref() {
        Some("bootstrap-admin") => {
            let command = bootstrap::parse_command(arguments)
                .context("parse host-local bootstrap command")?;
            let password =
                bootstrap::read_password_interactively().context("read administrator password")?;
            let bootstrapped = bootstrap::bootstrap_admin_in_shape(
                &pool,
                command,
                password,
                Some(agent_workspace_server::packages::first::default_shape()?),
            )
            .await
            .context("bootstrap administrator")?;
            println!("{}", serde_json::to_string_pretty(&bootstrapped)?);
            return Ok(());
        }
        Some("bootstrap-member") => {
            if !config.environment.is_development() || !config.server_addr.ip().is_loopback() {
                bail!("member bootstrap is available only in development on a loopback listener");
            }
            let command = bootstrap::parse_member_command(arguments)
                .context("parse development member bootstrap command")?;
            let password =
                bootstrap::read_password_interactively().context("read member password")?;
            let bootstrapped = bootstrap::bootstrap_development_member(&pool, command, password)
                .await
                .context("bootstrap development member")?;
            println!(
                "{}",
                serde_json::to_string_pretty(&serde_json::json!({
                    "userId": bootstrapped.user_id,
                    "actorId": bootstrapped.actor_id,
                    "organizationId": bootstrapped.organization_id,
                }))?
            );
            return Ok(());
        }
        Some("dev-seed") => {
            let seeded = seed::dev_seed(&pool, &config)
                .await
                .context("seed development data")?;
            println!("{}", serde_json::to_string_pretty(&seeded)?);
            return Ok(());
        }
        Some("user-password-rotate") => {
            let command = bootstrap::parse_password_rotation_command(arguments)
                .context("parse host-local password rotation command")?;
            let password =
                bootstrap::read_password_interactively().context("read replacement password")?;
            let rotated = bootstrap::rotate_password(&pool, command, password)
                .await
                .context("rotate User password and sessions")?;
            println!("{}", serde_json::to_string_pretty(&rotated)?);
            return Ok(());
        }
        Some(command @ ("workspace-suspend" | "workspace-resume")) => {
            // H1.24: an operator stops or restarts a workspace by address.
            let options = parse_options(arguments)?;
            let action = if command == "workspace-suspend" {
                reject_unknown_options(&options, &["slug", "reason"])?;
                let reason = options.get("reason").map_or("operator", String::as_str);
                let reason =
                    agent_workspace_server::workspace::lifecycle::SuspendReason::parse(reason)
                        .context("--reason is operator, abuse or billing")?;
                agent_workspace_server::workspace::lifecycle::OperatorAction::Suspend(reason)
            } else {
                reject_unknown_options(&options, &["slug"])?;
                agent_workspace_server::workspace::lifecycle::OperatorAction::Resume
            };
            let workspace = agent_workspace_server::workspace::lifecycle::operator_command(
                &pool,
                required_option(&options, "slug")?,
                action,
            )
            .await
            .context("change the workspace's lifecycle")?;
            println!(
                "{}",
                serde_json::to_string_pretty(
                    &serde_json::json!({ "workspaceId": workspace, "done": command })
                )?
            );
            return Ok(());
        }
        Some("workspace-import") => {
            // H1.10: a workspace from an export archive on this server's
            // disk, owned by an account here. `--resume <transfer>` goes on
            // with one that stopped.
            let options = parse_options(arguments)?;
            reject_unknown_options(&options, &["file", "owner-login", "slug", "resume"])?;
            let state = agent_workspace_server::AppState {
                config: Arc::clone(&config),
                pool: pool.clone(),
                rate_limits: agent_workspace_server::rate_limit::RateLimiters::for_config(&config),
                realtime: agent_workspace_server::realtime::RealtimeHub::new(256),
                supervisors: agent_workspace_server::provider::SupervisorRegistry::new(&config)
                    .context("configure provider supervisors")?,
            };
            use agent_workspace_server::export::import;
            let transfer = match options.get("resume") {
                Some(resume) => Uuid::parse_str(resume).context("--resume is a transfer's id")?,
                None => {
                    let owner =
                        import::account_by_login(&pool, required_option(&options, "owner-login")?)
                            .await
                            .context("find the owner")?;
                    let path = std::path::PathBuf::from(required_option(&options, "file")?);
                    let started = import::start_import(
                        &state,
                        import::StartImport {
                            path: &path,
                            owner,
                            slug: options.get("slug").cloned(),
                        },
                    )
                    .await
                    .map_err(|error| anyhow::anyhow!("{error}"))?;
                    println!("{}", serde_json::to_string_pretty(&started)?);
                    started.transfer.id
                }
            };
            let finished = import::run_import(&state, transfer, import::RunLimits::default())
                .await
                .context("import the workspace")?;
            if !finished {
                bail!(
                    "another process is importing this archive; run again with --resume {transfer} later"
                );
            }
            println!(
                "{}",
                serde_json::to_string_pretty(
                    &serde_json::json!({ "transfer": transfer, "done": true })
                )?
            );
            return Ok(());
        }
        Some("files-move") => {
            // K5.13: copy every file (or one workspace's) to another store.
            let options = parse_options(arguments)?;
            reject_unknown_options(&options, &["to", "workspace-id"])?;
            let workspace = options
                .get("workspace-id")
                .map(|value| uuid::Uuid::parse_str(value))
                .transpose()
                .context("--workspace-id is a workspace's id")?;
            let to = required_option(&options, "to")?;
            let queued = agent_workspace_server::tenancy::system(
                "server.operator",
                Box::pin(agent_workspace_server::files::migrate::start(
                    &pool, &config, to, workspace,
                )),
            )
            .await
            .context("start moving files")?;
            println!(
                "{}",
                serde_json::to_string_pretty(&serde_json::json!({
                    "queued": matches!(queued, agent_workspace_server::jobs::Enqueued::Created(_)),
                    "note": "the move runs as background jobs on a running server, 100 files at a time"
                }))?
            );
            return Ok(());
        }
        Some("files-prune-source") => {
            // K5.13: delete the old copies of files a move copied.
            let options = parse_options(arguments)?;
            reject_unknown_options(&options, &[])?;
            let pruned = agent_workspace_server::files::migrate::prune_sources(&pool, &config)
                .await
                .context("delete moved files' old copies")?;
            println!(
                "{}",
                serde_json::to_string_pretty(&serde_json::json!({ "pruned": pruned }))?
            );
            return Ok(());
        }
        Some("secret-key-init") => {
            // Creates a new keyring file; refuses to replace one.
            let options = parse_options(arguments)?;
            reject_unknown_options(&options, &["path"])?;
            let path = std::path::PathBuf::from(required_option(&options, "path")?);
            // Checked before the key exists: a later config check can't take
            // back a key already written somewhere it can be served or committed.
            if let Err(reason) =
                agent_workspace_server::config::validate_new_secret_location(&path, &config)
            {
                bail!("--path {}: {reason}", path.display());
            }
            let keyring = agent_workspace_server::secrets::FileKeyring::generate();
            agent_workspace_server::secrets::write_new_keyring(&path, &keyring)
                .with_context(|| format!("create {}", path.display()))?;
            println!(
                "{}",
                serde_json::to_string_pretty(&serde_json::json!({
                    "path": path,
                    "activeKeyId": keyring.key_ids().first(),
                    "next": "Set AGENT_WORKSPACE_SECRETS_KEY_PATH to this path, and back the file up apart from database dumps.",
                }))?
            );
            return Ok(());
        }
        Some("secret-key-rotate") => {
            let options = parse_options(arguments)?;
            reject_unknown_options(&options, &[])?;
            let result = agent_workspace_server::secrets::rotate_master_key(&pool, &config)
                .await
                .context("rotate the secrets master key")?;
            println!("{}", serde_json::to_string_pretty(&result)?);
            return Ok(());
        }
        Some("retention-worktrees") => {
            let options = parse_options(arguments)?;
            reject_unknown_options(&options, &["apply"])?;
            let result = agent_workspace_server::hosts::builtin::worktrees::clean_worktrees(
                &pool,
                &config.data_root,
                optional_bool(&options, "apply", false)?,
                None,
            )
            .await
            .context("clean eligible retained worktrees")?;
            println!("{}", serde_json::to_string_pretty(&result)?);
            return Ok(());
        }
        Some("retention-deliveries") => {
            let options = parse_options(arguments)?;
            reject_unknown_options(&options, &["apply"])?;
            let result =
                retention::clean_deliveries(&pool, optional_bool(&options, "apply", false)?)
                    .await
                    .context("clean finished webhook deliveries")?;
            println!("{}", serde_json::to_string_pretty(&result)?);
            return Ok(());
        }
        Some("mcp-credential-create") => {
            let options = parse_options(arguments)?;
            reject_unknown_options(
                &options,
                &[
                    "project-id",
                    "actor-id",
                    "client-name",
                    "scopes",
                    "expires-days",
                ],
            )?;
            let issued = mcp::issue_credential(
                &pool,
                mcp::IssueCredentialCommand {
                    project_id: required_uuid(&options, "project-id")?,
                    actor_id: required_uuid(&options, "actor-id")?,
                    client_name: required_option(&options, "client-name")?.to_owned(),
                    scopes: parse_scopes(required_option(&options, "scopes")?)?,
                    expires_in_days: optional_u16(&options, "expires-days", 30)?,
                },
            )
            .await
            .context("issue MCP credential")?;
            println!("{}", serde_json::to_string_pretty(&issued)?);
            return Ok(());
        }
        Some("direct-agent-create") => {
            // Creates an agent in the own space of the owner's current
            // workspace and writes its token to a new owner-only file, so the
            // token is never printed.
            let options = parse_options(arguments)?;
            reject_unknown_options(
                &options,
                &["owner-login", "name", "handle", "token-file", "webhook-url"],
            )?;
            let token_file = std::path::PathBuf::from(required_option(&options, "token-file")?);
            // Host-only: the owner's workspace is found by their login, so
            // the command acts server-wide.
            let owner_login = required_option(&options, "owner-login")?;
            let (project_id, owner_actor_id) = agent_workspace_server::tenancy::system(
                "server.operator",
                Box::pin(agent_workspace_server::spaces::workspace::home_for_login(
                    &pool,
                    owner_login,
                )),
            )
            .await
            .context("find the owner's workspace space")?;
            let (name, handle) = (
                required_option(&options, "name")?,
                required_option(&options, "handle")?,
            );
            let agent = agent_workspace_server::tenancy::system(
                "server.operator",
                Box::pin(agent_workspace_server::external_agents::provision(
                    &pool,
                    project_id,
                    owner_actor_id,
                    name,
                    handle,
                )),
            )
            .await
            .context("create agent")?;
            write_private_file(&token_file, &agent.token)?;
            // With --webhook-url, the signing secret goes to "<token-file>.webhook".
            // Pushes are Standard Webhooks (docs/agent-runner.md).
            if let Some(url) = options.get("webhook-url") {
                let secret = agent_workspace_server::tenancy::system(
                    "server.operator",
                    Box::pin(
                        agent_workspace_server::external_agents::set_webhook_for_host(
                            &pool,
                            &config,
                            agent.connection_id,
                            url,
                            &config.webhook_trusted_origins,
                        ),
                    ),
                )
                .await
                .context("set wakeup webhook")?;
                let mut secret_file = token_file.clone().into_os_string();
                secret_file.push(".webhook");
                write_private_file(std::path::Path::new(&secret_file), &secret)?;
            }
            println!(
                "{}",
                serde_json::to_string_pretty(&serde_json::json!({
                    "projectId": project_id,
                    "actorId": agent.actor_id,
                    "connectionId": agent.connection_id,
                    "tokenFile": token_file,
                    "expiresAt": agent.expires_at,
                }))?
            );
            return Ok(());
        }
        Some("mcp-credential-list") => {
            let options = parse_options(arguments)?;
            reject_unknown_options(&options, &["project-id"])?;
            let project = required_uuid(&options, "project-id")?;
            let credentials = agent_workspace_server::tenancy::system(
                "server.operator",
                mcp::list_credentials(&pool, project),
            )
            .await
            .context("list MCP credentials")?;
            println!("{}", serde_json::to_string_pretty(&credentials)?);
            return Ok(());
        }
        Some("mcp-credential-revoke") => {
            let options = parse_options(arguments)?;
            reject_unknown_options(&options, &["credential-id", "expected-version"])?;
            let credential = mcp::revoke_credential(
                &pool,
                required_uuid(&options, "credential-id")?,
                required_i64(&options, "expected-version")?,
            )
            .await
            .context("revoke MCP credential")?;
            println!("{}", serde_json::to_string_pretty(&credential)?);
            return Ok(());
        }
        Some("mcp-credential-replace") => {
            let options = parse_options(arguments)?;
            reject_unknown_options(
                &options,
                &["credential-id", "expected-version", "expires-days"],
            )?;
            let issued = mcp::replace_credential(
                &pool,
                required_uuid(&options, "credential-id")?,
                required_i64(&options, "expected-version")?,
                optional_u16(&options, "expires-days", 30)?,
            )
            .await
            .context("replace MCP credential")?;
            println!("{}", serde_json::to_string_pretty(&issued)?);
            return Ok(());
        }
        Some("setup-code") => {
            // H1.14: a fresh first-run code in this process's data root,
            // for when the first one is on a process that's gone.
            reject_unknown_options(&parse_options(arguments)?, &[])?;
            let path = agent_workspace_server::setup::issue_here(&pool, &config)
                .await
                .context("issue a setup code")?;
            println!(
                "{}",
                serde_json::to_string_pretty(&serde_json::json!({ "setupCodeFile": path }))?
            );
            return Ok(());
        }
        Some("enrol-builtin-host") => {
            // A1.17: a one-time code for the built-in host's own program,
            // written to a file it reads on its first start. Earlier codes
            // and the token before stop working.
            let options = parse_options(arguments)?;
            reject_unknown_options(&options, &["code-file"])?;
            let path = std::path::PathBuf::from(required_option(&options, "code-file")?);
            // The file is made first: a path that can't be written fails
            // before the running host's token is revoked.
            let mut file = {
                use std::os::unix::fs::OpenOptionsExt as _;
                std::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .mode(0o600)
                    .open(&path)
                    .with_context(|| format!("create {}", path.display()))?
            };
            let code = match agent_workspace_server::hosts::builtin::install::new_code(&pool).await
            {
                Ok(code) => code,
                Err(error) => {
                    let _ = std::fs::remove_file(&path);
                    return Err(error).context("write a code for the built-in host");
                }
            };
            {
                use std::io::Write as _;
                file.write_all(code.as_bytes())?;
                file.sync_all()?;
            }
            println!(
                "{}",
                serde_json::to_string_pretty(&serde_json::json!({ "codeFile": path }))?
            );
            return Ok(());
        }
        Some("migrate") => return Ok(()),
        Some(_) => bail!("unknown command"),
        None => {}
    }

    // A keyring path that names no file yet gets a new keyring on first
    // start, so a container needs no separate setup step.
    if let Some(created) = agent_workspace_server::secrets::ensure_keyring(&config)
        .context("create the secrets keyring")?
    {
        tracing::warn!(
            path = %created.display(),
            "created a new secrets keyring; back this file up apart from database dumps"
        );
    }

    // New workspaces start on the free plan when hosted, else on the
    // self-hosted plan, which limits nothing (H1.25).
    if config.roles.work {
        agent_workspace_server::metering::set_default_plan(
            &pool,
            config.profile == agent_workspace_server::config::Profile::Hosted,
        )
        .await
        .context("set the default plan")?;
    }
    // First run in the browser (H1.14): while nobody has an account, a
    // setup code waits in the data root. Only its file's path is logged.
    if config.roles.work {
        match agent_workspace_server::setup::prepare(&pool, &config)
            .await
            .context("prepare first-run setup")?
        {
            agent_workspace_server::setup::Prepared::Waiting(path) => tracing::warn!(
                path = %path.display(),
                "nobody has an account yet: `agent-workspace-server setup-link` prints the link \
                 that sets this server up (in a container: docker compose exec app \
                 agent-workspace-server setup-link); the code alone is in the file at `path`"
            ),
            agent_workspace_server::setup::Prepared::Elsewhere => tracing::warn!(
                "nobody has an account yet, and another server process holds the setup code; \
                 run `agent-workspace-server setup-code` here for a new one"
            ),
            agent_workspace_server::setup::Prepared::Done
            | agent_workspace_server::setup::Prepared::Claimed => {}
        }
    }

    // The built-in host as its own program (A1.17): until it has enrolled,
    // a one-time code waits where it reads it. Only the file's path is
    // logged.
    if config.roles.work && !config.builtin_host {
        use agent_workspace_server::hosts::builtin::install;
        match install::prepare(&pool, &install::code_path(&config))
            .await
            .context("prepare the built-in host's enrolment")?
        {
            install::Prepared::Written(path) | install::Prepared::Waiting(path) => {
                tracing::warn!(
                    path = %path.display(),
                    "the built-in host program hasn't enrolled yet: start agent-workspace-host \
                     with this data folder (or AGENT_WORKSPACE_HOST_CODE_PATH) and it reads its \
                     code from this file"
                );
            }
            install::Prepared::Enrolled => {}
        }
    }

    let server = while_starting(&mut starting, Server::build(Arc::clone(&config), pool)).await?;
    let roles = config.roles;

    let listener = match starting {
        Some(Starting {
            listener,
            done,
            answerer,
            ..
        }) => {
            let _ = done.send(true);
            if let Some(answerer) = answerer
                && let Err(error) = answerer.await
            {
                tracing::warn!(%error, "the startup answerer stopped with an error");
            }
            TcpListener::from_std(listener).context("listen on the application address")?
        }
        None => TcpListener::bind(address)
            .await
            .with_context(|| format!("bind application server to {address}"))?,
    };
    let webhook_listener = if roles.api {
        Some(
            TcpListener::bind(config.webhook_addr)
                .await
                .with_context(|| {
                    format!("bind GitHub webhook server to {}", config.webhook_addr)
                })?,
        )
    } else {
        None
    };

    tracing::info!(
        %address,
        environment = %config.environment,
        roles = ?roles.names(),
        builtin_host = roles.work && config.builtin_host,
        open_files,
        "Agent Workspace server listening"
    );
    if roles.api {
        tracing::info!(
            address = %config.webhook_addr,
            github_configured = config.github.is_some(),
            "GitHub webhook server listening"
        );
    }

    let running = server.spawn(listener, webhook_listener);
    let shutdown = running.shutdown();
    let drainer = running.drainer();
    let supervisors = running.state().supervisors.clone();
    let wait = running.wait();
    tokio::pin!(wait);
    tokio::select! {
        result = &mut wait => result,
        () = shutdown_signal() => {
            // Not ready, sockets moved off, then stop (K5.7).
            drainer.drain().await;
            supervisors.request_shutdown();
            let _ = shutdown.send(true);
            wait.await
        }
    }
}

/// `setup-link`: where to open the app for first-run setup, with the code
/// in the address's fragment (which a browser never sends to a server, so
/// no proxy or access log sees it).
fn setup_link_command(config: &AppConfig) -> anyhow::Result<()> {
    let origin = config
        .public_origin
        .clone()
        .unwrap_or_else(|| format!("http://{}", config.server_addr));
    match agent_workspace_server::setup::link_here(config, &origin) {
        Some(link) => {
            println!("{link}");
            Ok(())
        }
        None => {
            eprintln!(
                "There is no setup code in this server's data folder. Either setup is done \
                 (sign in at {origin}), or another server process holds the code: \
                 `agent-workspace-server setup-code` writes a new one here."
            );
            std::process::exit(1);
        }
    }
}

/// `backup create|schedule|key`.
async fn backup_command(config: &AppConfig) -> anyhow::Result<()> {
    use agent_workspace_server::backup;
    const USAGE: &str = "usage: backup create --to DIR [--recipient-file PATH] [--data-paths a,b] \
        | backup schedule --to DIR --at HH:MM [--keep-days N] [--recipient-file PATH] [--data-paths a,b] \
        | backup key --to DIR --recipient-file PATH [--database-recipient-file PATH] \
        (recipients must be post-quantum, from age-keygen -pq, unless --classical-recipients allow)";
    let mut arguments = std::env::args().skip(2);
    let action = arguments.next().context(USAGE)?;
    let options = parse_options(arguments)?;
    let classical_recipients = match options.get("classical-recipients").map(String::as_str) {
        None | Some("refuse") => false,
        Some("allow") => true,
        Some(_) => bail!("--classical-recipients must be allow or refuse"),
    };
    let create_options =
        |options: &BTreeMap<String, String>| -> anyhow::Result<backup::CreateOptions> {
            Ok(backup::CreateOptions {
                to: required_option(options, "to")?.into(),
                recipients: options.get("recipient-file").map(Into::into),
                classical_recipients,
                data_paths: options.get("data-paths").map_or_else(
                    || {
                        backup::DEFAULT_DATA_PATHS
                            .iter()
                            .map(|path| (*path).to_owned())
                            .collect()
                    },
                    |paths| {
                        paths
                            .split(',')
                            .map(str::trim)
                            .filter(|path| !path.is_empty())
                            .map(ToOwned::to_owned)
                            .collect()
                    },
                ),
            })
        };
    match action.as_str() {
        "create" => {
            reject_unknown_options(
                &options,
                &["to", "recipient-file", "data-paths", "classical-recipients"],
            )?;
            let set = backup::create(config, &create_options(&options)?).await?;
            println!("{}", serde_json::to_string_pretty(&set)?);
        }
        "schedule" => {
            reject_unknown_options(
                &options,
                &[
                    "to",
                    "at",
                    "keep-days",
                    "recipient-file",
                    "data-paths",
                    "classical-recipients",
                ],
            )?;
            let at = chrono::NaiveTime::parse_from_str(required_option(&options, "at")?, "%H:%M")
                .context("--at must be HH:MM (UTC)")?;
            let keep_days = options.get("keep-days").map_or(Ok(14), |value| {
                value.parse::<u32>().context("invalid --keep-days")
            })?;
            backup::schedule(config, &create_options(&options)?, at, keep_days).await?;
        }
        "key" => {
            reject_unknown_options(
                &options,
                &[
                    "to",
                    "recipient-file",
                    "database-recipient-file",
                    "classical-recipients",
                ],
            )?;
            let path = backup::key(
                config,
                std::path::Path::new(required_option(&options, "to")?),
                std::path::Path::new(required_option(&options, "recipient-file")?),
                options
                    .get("database-recipient-file")
                    .map(std::path::Path::new),
                classical_recipients,
            )?;
            println!("{}", path.display());
        }
        _ => bail!(USAGE),
    }
    Ok(())
}

/// `restore` and `restore drill`. The target database comes from a file
/// (`--database-url-file`), so its password never shows in a process list.
async fn restore_command() -> anyhow::Result<()> {
    use agent_workspace_server::backup;
    const USAGE: &str = "usage: restore --from SET --database-url-file PATH --data-root DIR [--identity-file PATH] \
        | restore drill --from SET --database-url-file PATH [--identity-file PATH] [--keyring PATH]";
    let mut arguments = std::env::args().skip(2).peekable();
    let drill = arguments.peek().is_some_and(|argument| argument == "drill");
    if drill {
        arguments.next();
    }
    let options = parse_options(arguments).context(USAGE)?;
    let database_url = std::fs::read_to_string(required_option(&options, "database-url-file")?)
        .context("read --database-url-file")?;
    let database_url = database_url.trim();
    let from = std::path::Path::new(required_option(&options, "from")?);
    let identity = options.get("identity-file").map(std::path::Path::new);
    let report = if drill {
        reject_unknown_options(
            &options,
            &["from", "database-url-file", "identity-file", "keyring"],
        )?;
        let keyring_path = options
            .get("keyring")
            .map(std::path::PathBuf::from)
            .or_else(|| {
                AppConfig::load()
                    .ok()
                    .and_then(|config| config.secrets_key_path.clone())
            });
        let keyring = keyring_path
            .map(|path| agent_workspace_server::secrets::read_keyring(&path))
            .transpose()
            .map_err(|_| anyhow::anyhow!("the keyring can't be read"))?;
        backup::drill(from, database_url, identity, keyring.as_ref()).await?
    } else {
        reject_unknown_options(
            &options,
            &["from", "database-url-file", "data-root", "identity-file"],
        )?;
        backup::restore(
            from,
            database_url,
            std::path::Path::new(required_option(&options, "data-root")?),
            identity,
        )
        .await?
    };
    println!("{}", serde_json::to_string_pretty(&report)?);
    Ok(())
}

fn parse_options(
    arguments: impl Iterator<Item = String>,
) -> anyhow::Result<BTreeMap<String, String>> {
    let mut options = BTreeMap::new();
    let mut arguments = arguments;
    while let Some(flag) = arguments.next() {
        let Some(name) = flag.strip_prefix("--") else {
            bail!("expected --name value arguments");
        };
        if name.is_empty() || options.contains_key(name) {
            bail!("invalid or duplicate option --{name}");
        }
        let value = arguments
            .next()
            .with_context(|| format!("missing value for --{name}"))?;
        options.insert(name.to_owned(), value);
    }
    Ok(options)
}

fn required_option<'a>(
    options: &'a BTreeMap<String, String>,
    name: &str,
) -> anyhow::Result<&'a str> {
    options
        .get(name)
        .map(String::as_str)
        .with_context(|| format!("missing --{name}"))
}

fn reject_unknown_options(
    options: &BTreeMap<String, String>,
    allowed: &[&str],
) -> anyhow::Result<()> {
    if let Some(name) = options
        .keys()
        .find(|name| !allowed.contains(&name.as_str()))
    {
        bail!("unknown option --{name}");
    }
    Ok(())
}

fn required_uuid(options: &BTreeMap<String, String>, name: &str) -> anyhow::Result<Uuid> {
    required_option(options, name)?
        .parse()
        .with_context(|| format!("invalid --{name}"))
}

fn required_i64(options: &BTreeMap<String, String>, name: &str) -> anyhow::Result<i64> {
    let value = required_option(options, name)?
        .parse::<i64>()
        .with_context(|| format!("invalid --{name}"))?;
    if value < 1 {
        bail!("--{name} must be positive");
    }
    Ok(value)
}

fn optional_u16(
    options: &BTreeMap<String, String>,
    name: &str,
    default: u16,
) -> anyhow::Result<u16> {
    options.get(name).map_or(Ok(default), |value| {
        value
            .parse::<u16>()
            .with_context(|| format!("invalid --{name}"))
    })
}

fn optional_bool(
    options: &BTreeMap<String, String>,
    name: &str,
    default: bool,
) -> anyhow::Result<bool> {
    options
        .get(name)
        .map_or(Ok(default), |value| match value.as_str() {
            "true" => Ok(true),
            "false" => Ok(false),
            _ => bail!("invalid --{name}; expected true or false"),
        })
}

fn parse_scopes(value: &str) -> anyhow::Result<Vec<String>> {
    let mut scopes = value
        .split(',')
        .map(str::trim)
        .map(ToOwned::to_owned)
        .collect::<Vec<_>>();
    scopes.sort();
    scopes.dedup();
    if scopes.is_empty() || scopes.iter().any(String::is_empty) {
        bail!("--scopes must be a comma-separated list");
    }
    Ok(scopes)
}

/// What answers on the server's address while it starts (H1.13).
type Answerer = std::pin::Pin<Box<dyn std::future::Future<Output = std::io::Result<()>> + Send>>;

struct Starting {
    listener: std::net::TcpListener,
    step: watch::Sender<&'static str>,
    done: watch::Sender<bool>,
    answerer: Option<Answerer>,
}

/// Runs `work` while the startup answerer keeps answering on the same task
/// (no task of its own: rule 5).
async fn while_starting<T>(
    starting: &mut Option<Starting>,
    work: impl std::future::Future<Output = T>,
) -> T {
    let Some(answerer) = starting
        .as_mut()
        .and_then(|starting| starting.answerer.as_mut())
    else {
        return work.await;
    };
    tokio::pin!(work);
    tokio::select! {
        value = &mut work => value,
        result = answerer => {
            if let Err(error) = result {
                tracing::warn!(%error, "the startup answerer stopped with an error");
            }
            if let Some(starting) = starting.as_mut() {
                starting.answerer = None;
            }
            work.await
        }
    }
}

/// `agent-workspace-server health`: exits 0 when the server on
/// `AGENT_WORKSPACE_SERVER_ADDR` (on this machine) answers `/health/ready`
/// with 200. A plain request on loopback, for container health checks.
/// `tls-check HOST[:PORT]…`: connects to each (port 443 unless given),
/// finishes the TLS handshake the server's own clients would, and prints
/// the version and key exchange it settled on. Sends no request. Fails if
/// any address can't be reached, or under `AGENT_WORKSPACE_TLS_POST_QUANTUM=
/// require` if any settled on a classical key exchange.
async fn tls_check_command() -> anyhow::Result<()> {
    let addresses = std::env::args().skip(2).collect::<Vec<_>>();
    if addresses.is_empty() {
        bail!("usage: tls-check HOST[:PORT]...");
    }
    let mut failed = false;
    for address in &addresses {
        let (host, port) = match address.rsplit_once(':') {
            Some((host, port)) => (host, port.parse::<u16>().context("invalid port")?),
            None => (address.as_str(), 443),
        };
        match agent_workspace_tls::probe(
            host,
            port,
            agent_workspace_tls::client_config(),
            std::time::Duration::from_secs(10),
        )
        .await
        {
            Ok(negotiated) => println!(
                "{host}:{port}  {:?}  {}  {}",
                negotiated.version,
                negotiated.key_exchange_name(),
                if negotiated.post_quantum() {
                    "post-quantum"
                } else {
                    "CLASSICAL"
                }
            ),
            Err(error) => {
                failed = true;
                println!("{host}:{port}  failed: {error}");
            }
        }
    }
    if failed {
        bail!("some addresses couldn't be checked");
    }
    Ok(())
}

async fn health_command() -> anyhow::Result<()> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let configured = std::env::var("AGENT_WORKSPACE_SERVER_ADDR")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| "127.0.0.1:3100".to_owned());
    let mut address: std::net::SocketAddr = configured
        .trim()
        .parse()
        .context("AGENT_WORKSPACE_SERVER_ADDR is not an address")?;
    if address.ip().is_unspecified() {
        address.set_ip(std::net::Ipv4Addr::LOCALHOST.into());
    }
    let check = async {
        let mut stream = tokio::net::TcpStream::connect(address).await?;
        stream
            .write_all(
                b"GET /health/ready HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
            )
            .await?;
        let mut head = [0_u8; 12];
        stream.read_exact(&mut head).await?;
        Ok::<_, std::io::Error>(head)
    };
    let head = tokio::time::timeout(std::time::Duration::from_secs(5), check)
        .await
        .context("the server didn't answer in time")?
        .context("couldn't reach the server")?;
    if head.starts_with(b"HTTP/1.1 200") {
        Ok(())
    } else {
        bail!(
            "the server isn't ready: {}",
            String::from_utf8_lossy(&head).trim()
        )
    }
}

async fn wait_for_shutdown(mut shutdown: watch::Receiver<bool>) {
    if *shutdown.borrow() {
        return;
    }
    while shutdown.changed().await.is_ok() {
        if *shutdown.borrow() {
            return;
        }
    }
}

/// Write a secret to a new owner-only file; refuses to overwrite.
fn write_private_file(path: &std::path::Path, contents: &str) -> anyhow::Result<()> {
    use std::io::Write as _;
    use std::os::unix::fs::OpenOptionsExt as _;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .with_context(|| format!("create {}", path.display()))?;
    file.write_all(contents.as_bytes())?;
    file.sync_all()?;
    Ok(())
}

/// `secrets-verify-export --rows PATH`: read a keyring from stdin (so the
/// drill never writes it to disk) and report how many rows, exported with
/// the query `secrets-verify-export --print-query` prints, open with it.
/// Exits nonzero unless every row opens. Prints no values.
fn verify_secret_export() -> anyhow::Result<()> {
    use std::io::Read as _;
    const USAGE: &str = "usage: secrets-verify-export --print-query | --rows PATH";
    let arguments = std::env::args().skip(2).collect::<Vec<_>>();
    let rows_path = match arguments.as_slice() {
        [flag] if flag == "--print-query" => {
            println!("{}", agent_workspace_server::secrets::EXPORT_ROWS_SQL);
            return Ok(());
        }
        [flag, path] if flag == "--rows" => path,
        _ => bail!(USAGE),
    };
    let mut keyring = zeroize::Zeroizing::new(String::new());
    std::io::stdin()
        .read_to_string(&mut keyring)
        .context("read the keyring from stdin")?;
    let keyring = agent_workspace_server::secrets::FileKeyring::parse(&keyring)
        .map_err(|_| anyhow::anyhow!("the keyring on stdin is unreadable"))?;
    let rows = std::fs::read_to_string(rows_path)
        .with_context(|| format!("read exported rows from {rows_path}"))?;
    let report = agent_workspace_server::secrets::verify_exported_rows(&keyring, &rows)
        .map_err(|_| anyhow::anyhow!("exported rows are malformed"))?;
    println!("{}", serde_json::to_string(&report)?);
    if report.failed > 0 {
        bail!(
            "{} of {} secrets did not open",
            report.failed,
            report.checked
        );
    }
    Ok(())
}
