//! Which workspace every table belongs to (H1.3).
//!
//! Row rules, the workspace export, the isolation guards and the round-trip
//! test read a table's tenant column from here rather than guessing it: the
//! tables that had one keep `organization_id`, and the column H1.4 to H1.7
//! add (and that new tables are born with) is named `workspace_id` (ruling
//! R1), so both names are listed per table.
//!
//! Every table in the schema is in exactly one list:
//! - [`TENANT_TABLES`]: the table and its tenant column;
//! - [`GLOBAL_TABLES`]: server-wide, with the reason (accounts of every kind,
//!   credentials, sign-in state, hosts);
//! - [`MISSING_WORKSPACE_COLUMN`]: workspace-owned but without its column
//!   yet, with the slice that adds it. H1.4 to H1.7 (build 3R) emptied it;
//!   it stays empty.
//!
//! `tests/integration/tenancy_tables.rs` reads `information_schema` and
//! fails on a table in none of the lists, in two, or listed with a column it
//! doesn't have. A new table goes in [`TENANT_TABLES`] with a `workspace_id
//! NOT NULL` column from birth, or in [`GLOBAL_TABLES`] with its reason.

/// The tenant column a table names its workspace by.
pub const ORGANIZATION_ID: &str = "organization_id";
/// The column H1.4 to H1.7 add, and new tables are born with (R1).
pub const WORKSPACE_ID: &str = "workspace_id";

/// Workspace-owned tables and their tenant column.
pub const TENANT_TABLES: &[(&str, &str)] = &[
    ("account_claims", WORKSPACE_ID),
    ("account_group_members", WORKSPACE_ID),
    ("account_groups", WORKSPACE_ID),
    ("account_join_requests", WORKSPACE_ID),
    ("agent_profiles", ORGANIZATION_ID),
    ("agent_proposals", WORKSPACE_ID),
    ("agent_run_acknowledgements", WORKSPACE_ID),
    ("agent_schedules", WORKSPACE_ID),
    ("agent_templates", WORKSPACE_ID),
    ("agent_runs", WORKSPACE_ID),
    ("agent_sessions", ORGANIZATION_ID),
    ("agent_setup_links", WORKSPACE_ID),
    ("agent_setup_repositories", WORKSPACE_ID),
    ("ai_plan_import_items", WORKSPACE_ID),
    ("ai_plan_imports", ORGANIZATION_ID),
    ("ai_project_scans", ORGANIZATION_ID),
    ("ai_runs", ORGANIZATION_ID),
    ("ai_suggestions", ORGANIZATION_ID),
    ("ai_usage", ORGANIZATION_ID),
    ("artifact_blobs", WORKSPACE_ID),
    ("artifact_pull_requests", WORKSPACE_ID),
    ("artifact_responses", WORKSPACE_ID),
    ("artifact_revision_files", WORKSPACE_ID),
    ("artifact_revisions", WORKSPACE_ID),
    ("artifact_state", WORKSPACE_ID),
    ("artifact_view_tickets", WORKSPACE_ID),
    ("artifact_votes", WORKSPACE_ID),
    ("artifacts", WORKSPACE_ID),
    ("audit_events", ORGANIZATION_ID),
    ("automation_rule_matches", WORKSPACE_ID),
    ("automation_record_matches", WORKSPACE_ID),
    ("automation_rules", ORGANIZATION_ID),
    ("automation_runs", WORKSPACE_ID),
    ("background_jobs", ORGANIZATION_ID),
    ("bug_report_links", ORGANIZATION_ID),
    ("capacity_alert_fires", WORKSPACE_ID),
    ("capacity_alert_rules", ORGANIZATION_ID),
    ("code_live_sources", WORKSPACE_ID),
    ("code_release_tasks", WORKSPACE_ID),
    ("code_releases", WORKSPACE_ID),
    ("code_watches", WORKSPACE_ID),
    ("code_workflow_runs", WORKSPACE_ID),
    ("collection_record_history", WORKSPACE_ID),
    ("collection_records", WORKSPACE_ID),
    ("collection_view_defaults", WORKSPACE_ID),
    ("collection_view_pins", WORKSPACE_ID),
    ("collection_views", WORKSPACE_ID),
    ("collections", WORKSPACE_ID),
    ("forms", WORKSPACE_ID),
    ("record_templates", WORKSPACE_ID),
    ("recurring_records", WORKSPACE_ID),
    ("connected_app_agents", WORKSPACE_ID),
    ("conversation_agent_settings", WORKSPACE_ID),
    ("conversation_app_consents", WORKSPACE_ID),
    ("conversation_entries", WORKSPACE_ID),
    ("conversation_members", WORKSPACE_ID),
    ("conversation_notification_levels", WORKSPACE_ID),
    ("conversation_pins", WORKSPACE_ID),
    ("conversation_read_states", WORKSPACE_ID),
    ("conversation_tabs", WORKSPACE_ID),
    ("conversations", WORKSPACE_ID),
    ("custom_emojis", WORKSPACE_ID),
    ("cycle_settings", WORKSPACE_ID),
    ("cycle_snapshots", WORKSPACE_ID),
    ("cycles", WORKSPACE_ID),
    ("dashboards", WORKSPACE_ID),
    ("data_connections", WORKSPACE_ID),
    ("data_queries", WORKSPACE_ID),
    ("data_query_results", WORKSPACE_ID),
    ("custom_harnesses", ORGANIZATION_ID),
    ("deliveries", WORKSPACE_ID),
    ("event_archives", WORKSPACE_ID),
    ("doc_folders", WORKSPACE_ID),
    ("doc_places", WORKSPACE_ID),
    ("doc_settings", WORKSPACE_ID),
    ("doc_upkeep", WORKSPACE_ID),
    ("document_change_sets", WORKSPACE_ID),
    ("event_staging", WORKSPACE_ID),
    ("events", WORKSPACE_ID),
    ("events_default", WORKSPACE_ID),
    ("events_p0", WORKSPACE_ID),
    ("execution_profiles", WORKSPACE_ID),
    ("execution_workers", WORKSPACE_ID),
    ("external_agent_connections", WORKSPACE_ID),
    ("external_execution_requests", WORKSPACE_ID),
    ("field_definitions", WORKSPACE_ID),
    ("file_objects_pending", WORKSPACE_ID),
    ("file_uploads", WORKSPACE_ID),
    ("files", ORGANIZATION_ID),
    ("follows", WORKSPACE_ID),
    ("git_worktrees", WORKSPACE_ID),
    ("github_connect_attempts", ORGANIZATION_ID),
    ("github_installation_claims", ORGANIZATION_ID),
    ("github_installation_repositories", WORKSPACE_ID),
    ("github_installations", WORKSPACE_ID),
    ("github_jobs", WORKSPACE_ID),
    ("github_pull_request_automation_results", WORKSPACE_ID),
    ("github_pull_request_check_runs", WORKSPACE_ID),
    ("github_pull_request_conversation_links", WORKSPACE_ID),
    ("github_pull_request_dismissed_links", WORKSPACE_ID),
    ("github_pull_request_requests", WORKSPACE_ID),
    ("github_pull_request_reviews", WORKSPACE_ID),
    ("github_pull_request_work_item_links", WORKSPACE_ID),
    ("github_pull_request_workspace_links", WORKSPACE_ID),
    ("github_pull_requests", WORKSPACE_ID),
    ("github_webhook_deliveries", WORKSPACE_ID),
    ("guard_holds", WORKSPACE_ID),
    ("guards", WORKSPACE_ID),
    ("harness_catalog_refreshes", ORGANIZATION_ID),
    ("harness_models", ORGANIZATION_ID),
    ("host_a2a_tasks", WORKSPACE_ID),
    ("host_command_secrets", WORKSPACE_ID),
    ("host_commands", WORKSPACE_ID),
    ("incoming_hook_deliveries", WORKSPACE_ID),
    ("incoming_hooks", WORKSPACE_ID),
    ("invite_tokens", WORKSPACE_ID),
    ("launches", ORGANIZATION_ID),
    ("layout_presets", ORGANIZATION_ID),
    ("link_attachments", WORKSPACE_ID),
    ("link_previews", ORGANIZATION_ID),
    ("links", WORKSPACE_ID),
    ("mcp_oauth_access_tokens", WORKSPACE_ID),
    ("mcp_oauth_authorization_codes", WORKSPACE_ID),
    ("mcp_oauth_grants", WORKSPACE_ID),
    ("mcp_oauth_refresh_tokens", WORKSPACE_ID),
    ("message_drafts", WORKSPACE_ID),
    ("message_forward_copies", WORKSPACE_ID),
    ("message_link_previews", WORKSPACE_ID),
    ("message_mentions", WORKSPACE_ID),
    ("message_reactions", WORKSPACE_ID),
    ("message_revisions", WORKSPACE_ID),
    ("message_work_item_references", WORKSPACE_ID),
    ("messages", WORKSPACE_ID),
    ("module_apps", WORKSPACE_ID),
    ("module_event_receipts", WORKSPACE_ID),
    ("module_frame_launches", WORKSPACE_ID),
    ("module_kinds", WORKSPACE_ID),
    ("module_things", WORKSPACE_ID),
    ("module_installs", WORKSPACE_ID),
    ("module_nav", WORKSPACE_ID),
    ("module_parts", WORKSPACE_ID),
    ("modules", WORKSPACE_ID),
    ("notification_action_tokens", ORGANIZATION_ID),
    ("notification_keywords", WORKSPACE_ID),
    ("notification_channel_preferences", ORGANIZATION_ID),
    ("notification_email_digests", ORGANIZATION_ID),
    ("notification_occurrences", WORKSPACE_ID),
    ("notification_project_mutes", WORKSPACE_ID),
    ("notifications", WORKSPACE_ID),
    ("onboarding_progress", ORGANIZATION_ID),
    ("operation_tasks", WORKSPACE_ID),
    ("organization_actor_profiles", ORGANIZATION_ID),
    ("organization_memberships", ORGANIZATION_ID),
    ("package_installs", WORKSPACE_ID),
    ("package_objects", WORKSPACE_ID),
    ("packages", WORKSPACE_ID),
    ("project_counters", WORKSPACE_ID),
    ("project_decisions", WORKSPACE_ID),
    ("project_environments", ORGANIZATION_ID),
    ("project_github_automation_settings", WORKSPACE_ID),
    ("project_instructions", WORKSPACE_ID),
    ("project_invitations", ORGANIZATION_ID),
    ("project_labels", WORKSPACE_ID),
    ("project_layout_rules", ORGANIZATION_ID),
    ("project_memberships", WORKSPACE_ID),
    ("project_milestones", WORKSPACE_ID),
    ("project_navigation_states", WORKSPACE_ID),
    ("project_page_documents", WORKSPACE_ID),
    ("project_page_revisions", WORKSPACE_ID),
    ("history_archives", WORKSPACE_ID),
    ("workspace_transfers", WORKSPACE_ID),
    ("workspace_import_ids", WORKSPACE_ID),
    ("workspace_plans", WORKSPACE_ID),
    ("usage_events", WORKSPACE_ID),
    ("usage_counters", WORKSPACE_ID),
    ("spend_limits", WORKSPACE_ID),
    ("limit_notices", WORKSPACE_ID),
    ("billing_events", WORKSPACE_ID),
    ("project_pages", WORKSPACE_ID),
    ("project_task_settings", WORKSPACE_ID),
    ("project_templates", ORGANIZATION_ID),
    ("projects", ORGANIZATION_ID),
    ("proposals", WORKSPACE_ID),
    ("provider_accounts", ORGANIZATION_ID),
    ("provider_login_ceremonies", WORKSPACE_ID),
    ("provider_connections", WORKSPACE_ID),
    ("provider_sessions", WORKSPACE_ID),
    ("push_deliveries", WORKSPACE_ID),
    ("push_receipts", WORKSPACE_ID),
    ("push_subscriptions", ORGANIZATION_ID),
    ("record_recalculations", WORKSPACE_ID),
    ("recurring_task_occurrences", WORKSPACE_ID),
    ("recurring_tasks", WORKSPACE_ID),
    ("reply_drafts", WORKSPACE_ID),
    ("reply_requests", WORKSPACE_ID),
    ("reply_work", WORKSPACE_ID),
    ("repositories", WORKSPACE_ID),
    ("repository_workspaces", WORKSPACE_ID),
    ("requests", WORKSPACE_ID),
    ("role_grants", WORKSPACE_ID),
    ("run_activities", WORKSPACE_ID),
    ("run_changes", WORKSPACE_ID),
    ("access_tokens", WORKSPACE_ID),
    ("run_usage", WORKSPACE_ID),
    ("runs", WORKSPACE_ID),
    ("saved_items", ORGANIZATION_ID),
    ("saved_searches", WORKSPACE_ID),
    ("inbox_views", WORKSPACE_ID),
    ("scheduled_messages", ORGANIZATION_ID),
    ("secrets", ORGANIZATION_ID),
    ("settings", ORGANIZATION_ID),
    ("sheet_charts", WORKSPACE_ID),
    ("sheet_cells", WORKSPACE_ID),
    ("sheet_cleared_cells", WORKSPACE_ID),
    ("sheet_named_ranges", WORKSPACE_ID),
    ("sheet_revisions", WORKSPACE_ID),
    ("sheet_snapshots", WORKSPACE_ID),
    ("sheet_views", WORKSPACE_ID),
    ("sheet_tabs", WORKSPACE_ID),
    ("sheets", WORKSPACE_ID),
    ("sidebar_items", WORKSPACE_ID),
    ("sidebar_sections", WORKSPACE_ID),
    ("space_statuses", WORKSPACE_ID),
    ("space_update_offers", WORKSPACE_ID),
    ("task_import_links", WORKSPACE_ID),
    ("task_imports", WORKSPACE_ID),
    ("task_templates", WORKSPACE_ID),
    ("usual_members", WORKSPACE_ID),
    ("themes", WORKSPACE_ID),
    ("thing_grants", WORKSPACE_ID),
    ("things", WORKSPACE_ID),
    ("triage_rules", WORKSPACE_ID),
    ("usage_accounts", ORGANIZATION_ID),
    ("usage_reports", WORKSPACE_ID),
    ("usage_schedules", ORGANIZATION_ID),
    ("usage_window_cycles", ORGANIZATION_ID),
    ("usage_window_samples", ORGANIZATION_ID),
    ("usage_windows", ORGANIZATION_ID),
    ("wake_receipts", WORKSPACE_ID),
    ("whiteboard_elements", WORKSPACE_ID),
    ("whiteboard_files", WORKSPACE_ID),
    ("whiteboard_revisions", WORKSPACE_ID),
    ("whiteboard_timers", WORKSPACE_ID),
    ("whiteboard_votes", WORKSPACE_ID),
    ("whiteboard_votings", WORKSPACE_ID),
    ("whiteboards", ORGANIZATION_ID),
    ("work_item_acceptance_criteria", WORKSPACE_ID),
    ("work_item_activity", WORKSPACE_ID),
    ("work_item_claims", WORKSPACE_ID),
    ("work_item_handoffs", WORKSPACE_ID),
    ("work_item_key_aliases", ORGANIZATION_ID),
    ("work_item_labels", WORKSPACE_ID),
    ("work_item_move_receipts", ORGANIZATION_ID),
    ("work_item_repository_links", WORKSPACE_ID),
    ("work_item_status_transitions", WORKSPACE_ID),
    ("work_item_statuses", WORKSPACE_ID),
    ("work_item_timeline_entries", WORKSPACE_ID),
    ("work_item_types", WORKSPACE_ID),
    ("work_item_worker_invocations", WORKSPACE_ID),
    ("work_items", WORKSPACE_ID),
    ("workos_agent_bindings", ORGANIZATION_ID),
    ("workos_organizations", ORGANIZATION_ID),
    ("workspace_invitations", ORGANIZATION_ID),
    ("workspace_mail_settings", ORGANIZATION_ID),
    ("workspace_roles", ORGANIZATION_ID),
    ("workspace_slugs", WORKSPACE_ID),
    ("workspace_stores", WORKSPACE_ID),
    ("workspace_template_uses", ORGANIZATION_ID),
    ("workspace_templates", ORGANIZATION_ID),
];

/// Server-wide tables, each with the reason it belongs to no workspace.
pub const GLOBAL_TABLES: &[(&str, &str)] = &[
    ("_sqlx_migrations", "the schema's migration ledger"),
    (
        "account_askers",
        "whom an account's managers chose to ask it: about the account, server-wide like it (R19)",
    ),
    (
        "account_blocks",
        "whom an account blocked: accounts are server-wide (R19), and a block holds in every workspace",
    ),
    (
        "account_managers",
        "who manages an agent or app account: accounts and their naming are server-wide (R19)",
    ),
    (
        "account_statuses",
        "an account's status: accounts are server-wide (R19); a row naming a workspace shows only there",
    ),
    (
        "account_profiles",
        "an account's profile and avatar: accounts are server-wide (R19), shown only to people who share a workspace with it",
    ),
    (
        "actors",
        "every account, of any kind: accounts are server-wide (R19), each with its owner",
    ),
    (
        "agent_hellos",
        "whether an account was asked to say hello and has answered anyone: about the account, server-wide like it (R19); ids and times only",
    ),
    (
        "agent_outside_refs",
        "which agent elsewhere an agent account is: accounts are server-wide (R19), so the reference is too",
    ),
    (
        "agent_connections",
        "how an account is reached and told: server-wide like the account (R19), reaching every workspace it is in",
    ),
    (
        "connection_signing_secrets",
        "a connection's webhook signing secrets, by reference: server-wide with the connection",
    ),
    (
        "deleted_workspaces",
        "the one line a deleted workspace leaves, for billing and staff: its workspace is gone (H1.24)",
    ),
    (
        "directory_entries",
        "what the package directory offers, read from its sources: a server-wide source's entries belong to no workspace; a workspace's own list's entries carry its workspace_id",
    ),
    (
        "directory_sources",
        "where the package directory reads from: the operator's folder and lists are server-wide; a workspace's own URL list carries its workspace_id",
    ),
    (
        "dm_requests",
        "a message request between two accounts in a DM: DMs belong to their participants, not a workspace (R20)",
    ),
    (
        "event_consumer_failures",
        "events a consumer of the server's log could not handle yet, by log position",
    ),
    (
        "event_consumers",
        "how far each of the server's log consumers has read (K3.3)",
    ),
    (
        "event_position_counter",
        "the one row that numbers the server's event log (K3.3)",
    ),
    (
        "event_subscriptions",
        "what a connection hears beyond what is addressed to it: server-wide with the connection",
    ),
    (
        "host_agents",
        "which accounts a host runs: hosts are server-wide (A1 3.9)",
    ),
    (
        "host_enrolments",
        "one-time codes that enrol a host, kept as digests: hosts are server-wide",
    ),
    (
        "builtin_host_harnesses",
        "the harnesses the built-in host runs, as it describes them: one host for the whole install serves every workspace (R24)",
    ),
    (
        "builtin_host_installs",
        "the built-in host program's one enrolment for the whole install: it serves every workspace's built-in host (R24)",
    ),
    (
        "host_notices",
        "what a host is told about its agents: hosts are server-wide",
    ),
    (
        "hosts",
        "machines that run agents, owned by an account or a workspace (A1 3.9)",
    ),
    (
        "idempotency_keys",
        "an account's retry keys: keyed by the account (accounts are server-wide, R19), short-lived, and looked up before the request's workspace is known",
    ),
    (
        "leases",
        "which server instance holds each single-holder piece of server work (K5.2)",
    ),
    (
        "login_challenges",
        "two-factor sign-in challenges, before any workspace is known",
    ),
    (
        "maintenance_leases",
        "leases on the server's own maintenance (backups, key rotation)",
    ),
    (
        "mcp_oauth_clients",
        "dynamic client registration happens before anyone signs in",
    ),
    (
        "organizations",
        "the workspaces themselves: a row is its own tenant (its id)",
    ),
    ("password_reset_tokens", "account mail tokens, server-wide"),
    (
        "permission_catalogue",
        "the permissions the server knows, the same for every workspace (K1.3)",
    ),
    (
        "rate_limit_counters",
        "short-lived request budgets keyed by digests; sign-in budgets count before any workspace is known, and a per-workspace bucket carries workspace_id (K5.6)",
    ),
    (
        "realtime_connections",
        "an account's open live connections, by instance, for presence: accounts are server-wide (R19) and a connection lasts minutes (K5.10)",
    ),
    (
        "secret_master_keys_retired",
        "the server's own key history, not any workspace's",
    ),
    (
        "mcp_ended_sessions",
        "digests of MCP session ids their clients ended; a session belongs to a connection, not a workspace (K5.7)",
    ),
    (
        "server_instances",
        "the server processes sharing this database and their heartbeats (K5.2)",
    ),
    (
        "plans",
        "the plans a workspace can be on, with their limits: the server's offer, not a workspace's (H1.25)",
    ),
    (
        "server_setup",
        "the server's first-run setup code, before any account or workspace exists (H1.14)",
    ),
    (
        "server_release_checks",
        "the newest release the operator's release feed names, for the Server page (H1.15)",
    ),
    (
        "oidc_login_attempts",
        "an OpenID Connect sign-in on its way through the issuer, before there is an account (H1.18)",
    ),
    (
        "sign_in_identities",
        "a sign-in provider's identity linked to an account, and accounts are server-wide (AWD-336)",
    ),
    (
        "sign_in_link_offers",
        "an operator's offer to link an account's next sign-in by its verified email: accounts are server-wide (AWD-336)",
    ),
    (
        "server_change_notes",
        "what a change to the app means, in plain words, for the people who run the server: the server's own code, never a workspace's content (AWD-393)",
    ),
    (
        "server_first_look",
        "who looks at a problem with the server before its operators are told: the server's, above every workspace (AWD-301)",
    ),
    (
        "server_problems",
        "what is wrong with the server itself, for its operators: above every workspace, and never anyone's content (AWD-301)",
    ),
    (
        "server_update_changes",
        "the changes in a build offered to this server: the server's, above every workspace (AWD-393)",
    ),
    (
        "server_updater",
        "when the host's updater was last heard from: the server's, above every workspace (AWD-393)",
    ),
    (
        "server_updates",
        "builds offered to this server and who said yes to each: the server's, above every workspace (AWD-393)",
    ),
    (
        "server_roles",
        "who runs the server itself (its operators): above every workspace (K1.30)",
    ),
    (
        "sessions",
        "browser sign-in sessions, before any workspace is chosen",
    ),
    (
        "thing_kinds",
        "the kinds of thing the server knows: a kind is the server's, not a workspace's (K3.10)",
    ),
    (
        "user_email_addresses",
        "a person's own addresses, server-wide",
    ),
    (
        "user_password_credentials",
        "a credential: server-wide and never exported",
    ),
    (
        "user_recovery_codes",
        "a credential: server-wide and never exported",
    ),
    (
        "user_totp_factors",
        "a credential: server-wide and never exported",
    ),
    ("users", "a person's sign-in account, server-wide"),
    (
        "workos_login_attempts",
        "sign-in ceremonies, before any account is known",
    ),
    (
        "account_credentials",
        "an account's credentials belong to the account (R19); workspace_id only narrows one",
    ),
];

/// Tables that must stay global whenever they exist: accounts, their
/// credentials, sign-in state and hosts (R19, A1 3.9). Listing one of them
/// as a tenant table fails the guard. Names not created yet are checked once
/// they are.
pub const MUST_BE_GLOBAL: &[&str] = &[
    "actors",
    "users",
    "sessions",
    "login_challenges",
    "password_reset_tokens",
    "user_email_addresses",
    "user_password_credentials",
    "user_recovery_codes",
    "user_totp_factors",
    "sign_in_identities",
    "sign_in_link_offers",
    "workos_login_attempts",
    "mcp_oauth_clients",
    "account_credentials",
    "account_managers",
    "account_askers",
    "agent_outside_refs",
    "server_roles",
    "server_first_look",
    "server_problems",
    "server_change_notes",
    "server_update_changes",
    "server_updater",
    "server_updates",
    "agent_connections",
    "connection_signing_secrets",
    "hosts",
    "host_agents",
    "host_enrolments",
    "host_notices",
];

/// Workspace-owned tables still without a workspace column, and the slice
/// that adds it. Empty since H1.4 to H1.7 gave every one its `workspace_id`
/// (filled on insert by `<table>_fill_workspace`); a new table is born with
/// the column instead.
pub const MISSING_WORKSPACE_COLUMN: &[(&str, &str)] = &[];

/// Tables that may hold rows of the direct scope (DMs and groups, R20):
/// conversations and what hangs off them. Each carries a second row rule,
/// `direct_participants`: a row in the direct scope is there only for an
/// account in its conversation. No membership or role row may name the
/// direct scope.
pub const DIRECT_SCOPE_TABLES: &[&str] = &[
    "conversations",
    "conversation_members",
    "conversation_agent_settings",
    "conversation_app_consents",
    "conversation_read_states",
    "conversation_notification_levels",
    "conversation_entries",
    "conversation_pins",
    "conversation_tabs",
    "messages",
    "message_drafts",
    "message_forward_copies",
    "message_mentions",
    "message_reactions",
    "message_revisions",
    "message_link_previews",
    "message_work_item_references",
    "reply_drafts",
    "reply_requests",
    "reply_work",
    "requests",
    "sidebar_items",
    "files",
    "link_attachments",
];

/// A table's tenant column, if it has one yet.
pub fn tenant_column(table: &str) -> Option<&'static str> {
    TENANT_TABLES
        .iter()
        .find(|(name, _)| *name == table)
        .map(|(_, column)| *column)
}

/// Whether a table is server-wide.
pub fn is_global(table: &str) -> bool {
    GLOBAL_TABLES.iter().any(|(name, _)| *name == table)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_table_is_listed_once_and_every_global_table_says_why() {
        let mut seen = std::collections::BTreeSet::new();
        for table in TENANT_TABLES
            .iter()
            .map(|(table, _)| *table)
            .chain(GLOBAL_TABLES.iter().map(|(table, _)| *table))
            .chain(MISSING_WORKSPACE_COLUMN.iter().map(|(table, _)| *table))
        {
            assert!(seen.insert(table), "{table} is listed twice");
        }
        for (table, reason) in GLOBAL_TABLES {
            assert!(reason.len() > 10, "{table}: say why it is global");
        }
        for (table, column) in TENANT_TABLES {
            assert!(
                [ORGANIZATION_ID, WORKSPACE_ID].contains(column),
                "{table}: {column}"
            );
            assert!(!MUST_BE_GLOBAL.contains(table), "{table} must be global");
        }
        for (table, slice) in MISSING_WORKSPACE_COLUMN {
            assert!(
                ["H1.4", "H1.5", "H1.6", "H1.7"].contains(slice),
                "{table}: {slice}"
            );
        }
        assert_eq!(tenant_column("projects"), Some(ORGANIZATION_ID));
        assert!(is_global("actors"));
    }
}
