//! Structure guards (P0.0, P0.26): rules from `AGENTS.md` ("Rules while the
//! foundations are rebuilt") checked over the server's source, with a
//! per-file allowance for today's code in `structure_guards/allowances.json`.
//!
//! A rule fails when the whole tree has more offenders than its allowances
//! add up to, or when they add up to more than its ceiling. Moving code
//! between files needs no change here; fewer offenders print a hint.
//!
//! Every guard id here is listed in `docs/plans/master/guards.md`.

use std::collections::BTreeMap;

use crate::test_support::source::{
    code_lines, contains_word, normalise, rust_files, server_src, string_literals, strip_tests,
};

/// One rule: its guard id, the `AGENTS.md` rule it enforces, the most its
/// allowances may add up to, and how to count offences in one file.
pub(crate) struct Rule {
    pub(crate) id: &'static str,
    pub(crate) agents_rule: &'static str,
    pub(crate) ceiling: usize,
    pub(crate) count: fn(&str) -> usize,
}

pub(crate) const RULES: &[Rule] = &[
    Rule {
        id: "raw_role_checks",
        agents_rule: "rule 1, \"Access is decided in one place\"",
        ceiling: RAW_ROLE_CHECKS_CEILING,
        count: raw_role_checks,
    },
    Rule {
        id: "custom_role_allows",
        agents_rule: "rule 1, \"Access is decided in one place\"",
        ceiling: CUSTOM_ROLE_ALLOWS_CEILING,
        count: custom_role_allows,
    },
    Rule {
        id: "workspace_role_enum",
        agents_rule: "rule 1, \"Access is decided in one place\"",
        ceiling: WORKSPACE_ROLE_ENUM_CEILING,
        count: workspace_role_enum,
    },
    Rule {
        id: "account_kind_checks",
        agents_rule: "rule 2, \"No permission depends on the kind of account\"",
        ceiling: ACCOUNT_KIND_CHECKS_CEILING,
        count: account_kind_checks,
    },
    Rule {
        id: "rust_role_checks",
        agents_rule: "rule 1, \"Access is decided in one place\"",
        ceiling: RUST_ROLE_CHECKS_CEILING,
        count: rust_role_checks,
    },
    Rule {
        id: "access_bypasses",
        agents_rule: "rule 1, \"Access is decided in one place\"",
        ceiling: ACCESS_BYPASSES_CEILING,
        count: access_bypasses,
    },
    Rule {
        id: "account_kind_strings",
        agents_rule: "rule 2, \"No permission depends on the kind of account\"",
        ceiling: ACCOUNT_KIND_STRINGS_CEILING,
        count: account_kind_strings,
    },
    Rule {
        id: "agent_runs_sql",
        agents_rule: "rule 3, \"Runs are read and written through runs.rs\"",
        ceiling: AGENT_RUNS_SQL_CEILING,
        count: agent_runs_sql,
    },
    Rule {
        id: "active_run_states_literal",
        agents_rule: "rule 3, \"Runs are read and written through runs.rs\"",
        ceiling: ACTIVE_RUN_STATES_LITERAL_CEILING,
        count: active_run_states_literal,
    },
    Rule {
        id: "conversation_inserts",
        agents_rule: "rule 4, \"One edge per operation\"",
        ceiling: CONVERSATION_INSERTS_CEILING,
        count: conversation_inserts,
    },
    Rule {
        id: "message_inserts",
        agents_rule: "rule 4, \"One edge per operation\"",
        ceiling: MESSAGE_INSERTS_CEILING,
        count: message_inserts,
    },
    Rule {
        id: "task_core_updates",
        agents_rule: "rule 4, \"One edge per operation\"",
        ceiling: TASK_CORE_UPDATES_CEILING,
        count: task_core_updates,
    },
    Rule {
        id: "direct_tool_calls",
        agents_rule: "rule 4, \"One edge per operation\"",
        ceiling: DIRECT_TOOL_CALLS_CEILING,
        count: direct_tool_calls,
    },
    Rule {
        id: "process_state",
        agents_rule: "rule 5, \"State lives in PostgreSQL, work runs on the job queue\"",
        ceiling: PROCESS_STATE_CEILING,
        count: process_state,
    },
    Rule {
        id: "background_spawns",
        agents_rule: "rule 5, \"State lives in PostgreSQL, work runs on the job queue\"",
        ceiling: BACKGROUND_SPAWNS_CEILING,
        count: background_spawns,
    },
    Rule {
        id: "conversation_listings",
        agents_rule: "rule 7, \"Every conversation read goes through conversation_visible_to\"",
        ceiling: CONVERSATION_LISTINGS_CEILING,
        count: conversation_listings,
    },
    Rule {
        id: "notification_detail_text",
        agents_rule: "rule 10, \"Content stays in its record\"",
        ceiling: NOTIFICATION_DETAIL_TEXT_CEILING,
        count: notification_detail_text,
    },
    Rule {
        id: "audit_inserts",
        agents_rule: "rule 6, \"Links and events are shared pieces\" (a change to a thing \
                      is a fact in the log; audit rows are for what isn't)",
        ceiling: AUDIT_INSERTS_CEILING,
        count: audit_inserts,
    },
    Rule {
        id: "log_readers",
        agents_rule: "rule 6, \"Links and events are shared pieces\" (the log, links and \
                      the search index are read where the access filter is applied)",
        ceiling: LOG_READERS_CEILING,
        count: log_readers,
    },
    Rule {
        id: "hand_built_links",
        agents_rule: "rule 13, \"Addresses are built in one place\"",
        ceiling: HAND_BUILT_LINKS_CEILING,
        count: hand_built_links,
    },
    Rule {
        id: "vendor_names_core",
        agents_rule: "rule 8, \"Nobody's stack is hard-coded\"",
        ceiling: VENDOR_NAMES_CORE_CEILING,
        count: vendor_names_core,
    },
    Rule {
        id: "session_advisory_locks",
        agents_rule: "rule 14, \"Built for cheap hosting\" (take a lease)",
        ceiling: SESSION_ADVISORY_LOCKS_CEILING,
        count: session_advisory_locks,
    },
    Rule {
        id: "pooler_safe_sql",
        agents_rule: "rule 14, \"Built for cheap hosting\" (SET LOCAL only, no hand PREPARE)",
        ceiling: POOLER_SAFE_SQL_CEILING,
        count: pooler_safe_sql,
    },
    Rule {
        id: "listen_outside_wake",
        agents_rule: "rule 14, \"Built for cheap hosting\" (LISTEN only in realtime/wake.rs)",
        ceiling: LISTEN_OUTSIDE_WAKE_CEILING,
        count: listen_outside_wake,
    },
    Rule {
        id: "server_runs_agents",
        agents_rule: "A1 guard G10, \"The server does not run agents\" (the built-in host \
                      does, in `crates/builtin-host`, started from `hosts/builtin/`)",
        ceiling: SERVER_RUNS_AGENTS_CEILING,
        count: server_runs_agents,
    },
    Rule {
        id: "transactions_across_calls",
        agents_rule: "rule 14, \"Built for cheap hosting\" (no transaction held across a \
                      network call)",
        ceiling: TRANSACTIONS_ACROSS_CALLS_CEILING,
        count: transactions_across_calls,
    },
];

// The most each rule's allowances may add up to: today's total, set when
// P0.26 landed (and counted again over build 1O's operation layer, which
// merged before these rules reached main). Lower one when its allowances go
// down; never raise one.
const RAW_ROLE_CHECKS_CEILING: usize = 37;
const CUSTOM_ROLE_ALLOWS_CEILING: usize = 18;
const WORKSPACE_ROLE_ENUM_CEILING: usize = 32;
const ACCOUNT_KIND_CHECKS_CEILING: usize = 192;
// K1.1: role names compared in Rust, the old access core called by hand,
// and account kinds compared as stored strings. Set from today's counts.
const RUST_ROLE_CHECKS_CEILING: usize = 36;
const ACCESS_BYPASSES_CEILING: usize = 67;
const ACCOUNT_KIND_STRINGS_CEILING: usize = 48;
const AGENT_RUNS_SQL_CEILING: usize = 105;
const ACTIVE_RUN_STATES_LITERAL_CEILING: usize = 5;
const CONVERSATION_INSERTS_CEILING: usize = 6;
const MESSAGE_INSERTS_CEILING: usize = 4;
const TASK_CORE_UPDATES_CEILING: usize = 10;
const DIRECT_TOOL_CALLS_CEILING: usize = 4;
const PROCESS_STATE_CEILING: usize = 17;
const BACKGROUND_SPAWNS_CEILING: usize = 16;
const CONVERSATION_LISTINGS_CEILING: usize = 70;
// P0.36. The four left are system text, not anyone's words: why a scheduled
// message wasn't sent (scheduled_messages.rs), why an automation was turned
// off and which automation posted (automations.rs), and a usage alert's
// suggested batch (usage/alerts.rs).
const NOTIFICATION_DETAIL_TEXT_CEILING: usize = 4;
const VENDOR_NAMES_CORE_CEILING: usize = 10;
// K3.21 (K3 guards 5 and 7), set from today's counts.
const AUDIT_INSERTS_CEILING: usize = 54;
const LOG_READERS_CEILING: usize = 10;
// K4.18: links into the web app built by hand instead of by the address
// module. The rest move when links switch to workspace addresses (K4.19).
const HAND_BUILT_LINKS_CEILING: usize = 82;
// K5.17 (ruling R24 rule 3): what a transaction-mode pooler can't carry.
const SESSION_ADVISORY_LOCKS_CEILING: usize = 0;
const POOLER_SAFE_SQL_CEILING: usize = 0;
const LISTEN_OUTSIDE_WAKE_CEILING: usize = 0;
// Binding a WorkOS agent identity holds the connection's grant locks
// across the provider calls on purpose, so removal can't race attachment
// (auth/workos/agents.rs); its owner is A2.
const TRANSACTIONS_ACROSS_CALLS_CEILING: usize = 3;
// A1.17 and A1.18 (G10): the harness layer and git are reached only from
// the built-in host (`hosts/builtin/`), so nothing else may.
const SERVER_RUNS_AGENTS_CEILING: usize = 0;

/// The rules of `AGENTS.md` rules 1 and 2 (access and account kinds), which
/// the access module itself may break.
pub(crate) const ACCESS_RULES: &[&str] = &[
    "raw_role_checks",
    "custom_role_allows",
    "workspace_role_enum",
    "rust_role_checks",
    "access_bypasses",
    "account_kind_checks",
    "account_kind_strings",
];

/// The heading in `AGENTS.md` the rules sit under.
const AGENTS_HEADING: &str = "Rules while the foundations are rebuilt";

/// Files the guards never read: the guards themselves and the scanner, whose
/// samples would count against them.
const SKIPPED: &[&str] = &[
    "structure_guards.rs",
    "test_support/source.rs",
    "spaces/guards.rs",
];

/// The built-in roles a raw check names.
const BUILT_IN_ROLES: [&str; 5] = ["owner", "admin", "member", "viewer", "worker"];

/// SQL literals, whitespace collapsed.
fn sql(source: &str) -> impl Iterator<Item = String> {
    string_literals(source)
        .into_iter()
        .map(|literal| normalise(&literal.text))
}

/// How many times `word` appears in `text` with no identifier character
/// right after it.
fn count_word(text: &str, word: &str) -> usize {
    text.match_indices(word)
        .filter(|(index, _)| {
            !text[index + word.len()..]
                .bytes()
                .next()
                .is_some_and(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        })
        .count()
}

/// Matches in code lines (comment lines left out).
fn in_code(source: &str, matches: impl Fn(&str) -> usize) -> usize {
    code_lines(source).map(|(_, line)| matches(line)).sum()
}

/// A role checked by name in SQL: `role IN ('owner', …)`, `role = 'admin'`,
/// `role <> 'viewer'`.
pub(crate) fn raw_role_checks(source: &str) -> usize {
    sql(source)
        .map(|sql| {
            let mut found = 0;
            for role in BUILT_IN_ROLES {
                for operator in ["=", "<>", "!="] {
                    found += sql.matches(&format!("role {operator} '{role}'")).count();
                }
            }
            found + sql.matches("role IN ('").count()
        })
        .sum()
}

/// A call of the SQL helper that checks a custom role's permission list.
pub(crate) fn custom_role_allows(source: &str) -> usize {
    in_code(source, |line| line.matches("custom_role_allows(").count())
}

/// The workspace role enum or its manager check, outside `workspace.rs`
/// (counted there too; that file's allowance covers it).
pub(crate) fn workspace_role_enum(source: &str) -> usize {
    in_code(source, |line| {
        line.matches("WorkspaceRole::").count() + line.matches(".manages()").count()
    })
}

/// A decision by account kind, unless the line says it is mechanical.
pub(crate) fn account_kind_checks(source: &str) -> usize {
    in_code(source, |line| {
        if line.contains("// kind-check: mechanical") {
            return 0;
        }
        let normal = normalise(line);
        let mut found = [
            "actor_kind ==",
            "actor_kind !=",
            "== ActorKind::",
            "!= ActorKind::",
        ]
        .iter()
        .map(|pattern| normal.matches(pattern).count())
        .sum::<usize>();
        for kind in ["human", "external_agent", "execution_worker"] {
            for operator in ["=", "<>", "!="] {
                found += normal.matches(&format!("kind {operator} '{kind}'")).count();
            }
        }
        found
    })
}

/// A role compared by name in Rust: `== "owner"`, `"owner" | "admin"`,
/// `MembershipRole::Owner | MembershipRole::Admin` (K1.1).
pub(crate) fn rust_role_checks(source: &str) -> usize {
    in_code(source, |line| {
        let normal = normalise(line);
        let mut found = 0;
        for role in ["owner", "admin", "viewer"] {
            for operator in ["==", "!="] {
                found += normal.matches(&format!("{operator} \"{role}\"")).count();
            }
        }
        found
            + normal.matches("\"owner\" | \"admin\"").count()
            + normal
                .matches("MembershipRole::Owner | MembershipRole::Admin")
                .count()
    })
}

/// The old access core used by hand instead of asking `access` (K1.1):
/// a hand-built `Subject`, a direct call of `authorize`, or an agent limit
/// applied by hand. `access/` and `policy.rs` (the core itself) are left
/// out by [`exempt`].
pub(crate) fn access_bypasses(source: &str) -> usize {
    in_code(source, |line| {
        let normal = normalise(line);
        if normal.starts_with("pub fn ")
            || normal.starts_with("pub(crate) fn ")
            || normal.starts_with("fn ")
            || normal.starts_with("use ")
        {
            return 0;
        }
        let calls = normal
            .match_indices("authorize(")
            .filter(|(index, _)| {
                !normal[..*index].bytes().last().is_some_and(|byte| {
                    byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'.'
                })
            })
            .count();
        calls
            + normal.matches("Subject::new(").count()
            + normal.matches("agent_limit_hides(").count()
            + normal.matches("agent_limit_projects_allowing(").count()
    })
}

/// An account kind compared as its stored string (K1.1): `kind == "human"`,
/// `kind IN ('human'`, or a new `AccountKind` compared, unless the line says
/// it is mechanical.
pub(crate) fn account_kind_strings(source: &str) -> usize {
    in_code(source, |line| {
        if line.contains("// kind-check: mechanical") {
            return 0;
        }
        let normal = normalise(line);
        let mut found = 0;
        for kind in ["human", "external_agent", "execution_worker", "integration"] {
            for operator in ["==", "!="] {
                found += normal
                    .matches(&format!("kind {operator} \"{kind}\""))
                    .count();
            }
        }
        found
            + normal.matches("kind IN ('human'").count()
            + normal.matches("kind NOT IN ('human'").count()
            + normal.matches("== AccountKind::").count()
            + normal.matches("!= AccountKind::").count()
    })
}

/// SQL naming the run tables directly.
pub(crate) fn agent_runs_sql(source: &str) -> usize {
    sql(source)
        .map(|sql| {
            let mut found = 0;
            for table in ["agent_runs"] {
                for verb in ["FROM", "JOIN", "INTO", "UPDATE"] {
                    found += count_word(&sql, &format!("{verb} {table}"));
                }
            }
            found
        })
        .sum()
}

/// The active run states written out instead of `runs::ACTIVE_RUN_STATES`.
pub(crate) fn active_run_states_literal(source: &str) -> usize {
    in_code(source, |line| {
        let compact = line.replace(' ', "");
        compact.matches("'created','queued','starting'").count()
            + compact
                .matches("\"created\",\"queued\",\"starting\"")
                .count()
    })
}

/// A conversation inserted outside its one creation path.
pub(crate) fn conversation_inserts(source: &str) -> usize {
    sql(source)
        .map(|sql| count_word(&sql, "INSERT INTO conversations"))
        .sum()
}

/// A message inserted outside the send pipeline.
/// An audit row written by hand (K3 guard 5). A change to a thing is a fact
/// in the log, which the audit trail reads (K3.20); `audit_events` keeps
/// what isn't one: sign-ins, settings, keys and refused attempts.
pub(crate) fn audit_inserts(source: &str) -> usize {
    sql(source)
        .map(|sql| count_word(&sql, "INSERT INTO audit_events"))
        .sum()
}

/// SQL reading the log, the link store or the search index (K3 guard 7)
/// outside `events/`, `links/` and `search/`, where the access filter is
/// applied.
pub(crate) fn log_readers(source: &str) -> usize {
    sql(source)
        .map(|sql| {
            let mut found = 0;
            for table in ["events", "event_staging", "links", "search_documents"] {
                for verb in ["FROM", "JOIN"] {
                    found += count_word(&sql, &format!("{verb} {table}"));
                }
            }
            found
        })
        .sum()
}

pub(crate) fn message_inserts(source: &str) -> usize {
    sql(source)
        .map(|sql| count_word(&sql, "INSERT INTO messages"))
        .sum()
}

/// A task's core row changed outside `work_item_commands.rs` (counted there
/// too; that file's allowance covers it).
pub(crate) fn task_core_updates(source: &str) -> usize {
    sql(source)
        .map(|sql| count_word(&sql, "UPDATE work_items"))
        .sum()
}

/// A tool run from inside the server rather than through its operation.
pub(crate) fn direct_tool_calls(source: &str) -> usize {
    in_code(source, |line| {
        line.matches("call_tool_direct(").count() - line.matches("fn call_tool_direct(").count()
    })
}

/// Shared state held in the process.
pub(crate) fn process_state(source: &str) -> usize {
    in_code(source, |line| {
        let normal = normalise(line);
        let is_static = normal.starts_with("static ")
            || normal.starts_with("pub static ")
            || normal.starts_with("pub(crate) static ");
        let static_lock = is_static && (normal.contains("Mutex") || normal.contains("RwLock"));
        usize::from(static_lock || normal.contains("Mutex<HashMap"))
    })
}

/// A task spawned outside `main.rs` (counted there too; its allowance covers
/// it).
pub(crate) fn background_spawns(source: &str) -> usize {
    in_code(source, |line| line.matches("tokio::spawn(").count())
}

/// The server reaching into what runs agents (A1 guard G10): the harness
/// layer (`crate::provider`, or a `provider::` path brought in by a `use`),
/// git on the host's mirrors and worktrees (the built-in host's `git`
/// module, once `git_runtime`, or a bare `git::` path brought in by a
/// grouped `use`) or a child process (`Command::new`),
/// unless its line says it runs no agent (`// g10: not an agent (<why>)`).
/// The embedded host's spawn point (`hosts/builtin/`) and the harness layer
/// itself are left out by [`counts`].
pub(crate) fn server_runs_agents(source: &str) -> usize {
    in_code(source, |line| {
        // A tool that is no agent (an archiver, a database client), said so
        // on its line.
        if line.contains("// g10: not an agent") {
            return 0;
        }
        // A path that starts at this name: brought in by a `use`, a
        // grouped one (`{git}`) included.
        let bare_paths = |name: &str| {
            line.match_indices(name)
                .filter(|(index, _)| {
                    !line[..*index].bytes().next_back().is_some_and(|byte| {
                        byte.is_ascii_alphanumeric() || byte == b'_' || byte == b':'
                    })
                })
                .count()
        };
        line.matches("crate::provider").count()
            + bare_paths("provider::")
            + bare_paths("git::")
            + line.matches("git_runtime").count()
            + line.matches("builtin::git").count()
            + line.matches("builtin_host::git").count()
            + line.matches("Command::new(").count()
    })
}

/// Provider names in core strings. The adapters themselves (`provider/`,
/// `provider.rs`, `ai/providers/`, `harnesses.rs`) are left out by
/// [`counts`].
pub(crate) fn vendor_names_core(source: &str) -> usize {
    string_literals(source)
        .into_iter()
        .filter(|literal| {
            VENDOR_NAMES
                .iter()
                .any(|name| contains_word(&literal.text, name))
        })
        .count()
}

/// A link into the web app written out by hand: a string naming one of the
/// app's pages (`/projects/…`, `/messages/…`, `/w/…`) that isn't an API
/// path. Links come from `addresses` (rule 13), which [`exempt`] leaves out.
pub(crate) fn hand_built_links(source: &str) -> usize {
    string_literals(source)
        .into_iter()
        .filter(|literal| {
            let text = &literal.text;
            !text.contains("/api/")
                && WEB_PAGES.iter().any(|page| {
                    text.match_indices(page).any(|(at, _)| {
                        // A path segment, not part of a longer word.
                        text[..at]
                            .chars()
                            .next_back()
                            .is_none_or(|before| !before.is_ascii_alphanumeric())
                    })
                })
        })
        .count()
}

/// The web app's pages a hand-built link would name.
const WEB_PAGES: [&str; 6] = [
    "/projects/",
    "/messages/",
    "/w/",
    "/inbox",
    "/whiteboards/",
    "/pull-requests/",
];

/// The display names of today's adapters.
const VENDOR_NAMES: [&str; 4] = ["Codex", "Claude", "OpenAI", "Anthropic"];

/// SQL that reads conversations or messages without the visibility rule. A
/// literal that names `conversation_visible_to(` (or the
/// `conversation_readable_by(` wrapper) is filtered; one that carries a
/// `-- visibility: <why>` comment says why it needs no filter (a by-id
/// lookup after an access check, a worker, an insert).
pub(crate) fn conversation_listings(source: &str) -> usize {
    string_literals(source)
        .into_iter()
        .map(|literal| normalise(&literal.text))
        .filter(|sql| {
            [
                "FROM conversations",
                "JOIN conversations",
                "FROM messages",
                "JOIN messages",
            ]
            .iter()
            .any(|word| contains_word(sql, word))
        })
        .filter(|sql| {
            !sql.contains("conversation_visible_to(")
                && !sql.contains("conversation_readable_by(")
                && !sql.contains("-- visibility:")
        })
        .count()
}

/// A notification `detail` (`detail: json!({…})`, `detail = json!({…})`)
/// with a `preview`, `body`, `text` or `quote` key whose value isn't a
/// string literal or an id. A notification row holds ids; the words are read
/// live when listing, so a removal, an edit or an archive reaches the inbox.
pub(crate) fn notification_detail_text(source: &str) -> usize {
    let mut found = 0;
    let mut depth: Option<i32> = None;
    for (_, line) in code_lines(source) {
        if depth.is_none() {
            let Some(at) = line.find("json!(") else {
                continue;
            };
            let before = line[..at]
                .trim_end()
                .trim_end_matches("serde_json::")
                .trim_end();
            if !(before.ends_with("detail =") || before.ends_with("detail:")) {
                continue;
            }
            depth = Some(0);
        }
        if let Some(value) = DETAIL_TEXT_KEYS
            .iter()
            .find_map(|key| line.trim_start().strip_prefix(key))
        {
            let value = value.trim().trim_end_matches(',').trim();
            let constant = value.starts_with('"');
            let id = value
                .trim_end_matches(".to_string()")
                .rsplit(['.', '_'])
                .next()
                .is_some_and(|last| last == "id");
            if !constant && !id {
                found += 1;
            }
        }
        let open = depth.unwrap_or(0) + line.matches(['(', '{']).count() as i32
            - line.matches([')', '}']).count() as i32;
        depth = (open > 0).then_some(open);
    }
    found
}

const DETAIL_TEXT_KEYS: [&str; 4] = ["\"preview\":", "\"body\":", "\"text\":", "\"quote\":"];

/// Files a rule never reads, since they are where the thing belongs.
/// The statements of the string literals, whitespace collapsed. SQL here
/// is written in upper case, so a statement keyword is matched as written
/// (prose that starts with "Set" isn't SQL).
fn statements(source: &str) -> impl Iterator<Item = String> {
    sql(source).flat_map(|sql| {
        sql.split(';')
            .map(|statement| statement.trim().to_owned())
            .filter(|statement| !statement.is_empty())
            .collect::<Vec<_>>()
    })
}

/// A session-level advisory lock, which outlives the transaction and so
/// can't go through a transaction pooler (`pg_advisory_lock(`,
/// `pg_try_advisory_lock(`, `pg_advisory_unlock(`); the `_xact_` forms are
/// fine.
pub(crate) fn session_advisory_locks(source: &str) -> usize {
    sql(source)
        .map(|sql| {
            let sql = sql.to_ascii_lowercase();
            [
                "pg_advisory_lock(",
                "pg_try_advisory_lock(",
                "pg_advisory_unlock(",
            ]
            .iter()
            .map(|call| sql.matches(call).count())
            .sum::<usize>()
        })
        .sum()
}

/// SQL a transaction pooler can't carry between transactions: a `SET`
/// without `LOCAL` (or `TRANSACTION`/`CONSTRAINTS`, which end with the
/// transaction), `set_config(…, false)`, and `PREPARE`/`DEALLOCATE` by hand.
pub(crate) fn pooler_safe_sql(source: &str) -> usize {
    let statements = statements(source)
        .filter(|statement| {
            let session_set = statement.starts_with("SET ")
                && !["SET LOCAL ", "SET TRANSACTION ", "SET CONSTRAINTS "]
                    .iter()
                    .any(|scoped| statement.starts_with(scoped));
            session_set
                || statement.starts_with("PREPARE ")
                || statement.starts_with("DEALLOCATE")
                || statement.starts_with("RESET ")
        })
        .count();
    let session_configs = sql(source)
        .map(|sql| {
            let sql = sql.to_ascii_lowercase();
            sql.match_indices("set_config(")
                .filter(|(index, call)| {
                    let rest = &sql[index + call.len()..];
                    let mut depth = 1;
                    let close = rest.char_indices().find_map(|(at, character)| {
                        match character {
                            '(' => depth += 1,
                            ')' => depth -= 1,
                            _ => {}
                        }
                        (depth == 0).then_some(at)
                    });
                    close.is_some_and(|close| {
                        rest[..close].rsplit(',').next().map(str::trim) == Some("false")
                    })
                })
                .count()
        })
        .sum::<usize>();
    statements + session_configs
}

/// A `LISTEN` (or a listener) anywhere but the one wake listener: a pooler
/// can't hold one, so it has its own connection there.
pub(crate) fn listen_outside_wake(source: &str) -> usize {
    let statements = statements(source)
        .filter(|statement| statement.starts_with("LISTEN ") || statement.starts_with("UNLISTEN"))
        .count();
    statements + in_code(source, |line| line.matches("PgListener").count())
}

/// What counts as a call that leaves the process.
const NETWORK_CALLS: [&str; 8] = [
    "reqwest::",
    ".send().await",
    "Command::new(",
    "outbound::",
    "ProviderClient",
    "client_for(",
    "pinned_client(",
    "webhook_client(",
];

/// A call that leaves the process (an HTTP client, a provider, a child
/// process) between a transaction's `begin` and its `commit` or `rollback`
/// in the same block: the transaction holds its connection and locks for as
/// long as the other side takes. A scan by lines, so a moved call can hide
/// from it; the allowances say where today's are.
pub(crate) fn transactions_across_calls(source: &str) -> usize {
    let mut found = 0;
    let mut depth: i64 = 0;
    let mut open: Option<i64> = None;
    for (_, line) in code_lines(source) {
        let begins = line.contains(".begin()")
            || line.contains(".begin_with(")
            || line.contains("scoped_tx(");
        if open.is_none() && begins {
            open = Some(depth);
        } else if open.is_some() {
            if line.contains(".commit()") || line.contains(".rollback()") {
                open = None;
            } else {
                found += NETWORK_CALLS
                    .iter()
                    .filter(|call| line.contains(*call))
                    .count()
                    .min(1);
            }
        }
        depth += line.matches('{').count() as i64 - line.matches('}').count() as i64;
        if open.is_some_and(|start| depth < start) {
            open = None;
        }
    }
    found
}

fn exempt(rule: &str, path: &str) -> bool {
    // The access module and the account mechanics are where these belong
    // (K1 guard 1).
    if ACCESS_RULES.contains(&rule) && (path.starts_with("access/") || path == "accounts.rs") {
        return true;
    }
    match rule {
        "access_bypasses" => path == "policy.rs",
        "vendor_names_core" => {
            path.starts_with("provider/")
                || path == "provider.rs"
                || path.starts_with("ai/providers/")
                || path == "harnesses.rs"
        }
        // The run service (A1) is where run SQL belongs (rule 3), and the
        // built-in host keeps its own detail rows until it leaves (A1.17).
        "agent_runs_sql" | "active_run_states_literal" => {
            path.starts_with("runs/") || path.starts_with("hosts/builtin/")
        }
        // The log's own module, the link store and the search index read
        // themselves (K3 guard 7).
        "log_readers" => {
            path.starts_with("events/")
                || path.starts_with("links/")
                || path.starts_with("search/")
                || path == "search.rs"
        }
        // The address module is where links are built (rule 13).
        "hand_built_links" => path == "addresses.rs" || path.starts_with("addresses/"),
        // The embedded host's spawn point and the harness layer it drives
        // (A1 guard G10).
        "server_runs_agents" => {
            path.starts_with("hosts/builtin/")
                || path.starts_with("provider/")
                || path == "provider.rs"
        }
        // The one listener (K5.4); its own connection, never the pool's.
        "listen_outside_wake" => path == "realtime/wake.rs",
        _ => false,
    }
}

/// Migrations after this one are held to the table rules (`link_tables`,
/// `comment_tables`); the tables made before it are today's.
const TABLE_RULES_BASELINE: u64 = 20261114070000;

/// Which table rule a new table's name breaks, if any: another link store
/// (rule 6) or another comment store.
pub(crate) fn table_rule(table: &str) -> Option<&'static str> {
    let table = table.to_ascii_lowercase();
    if ["_links", "_references", "_relations"]
        .iter()
        .any(|suffix| table.ends_with(suffix))
    {
        return Some("link_tables");
    }
    if ["comment", "annotation", "remark", "note_thread"]
        .iter()
        .any(|word| table.contains(word))
    {
        return Some("comment_tables");
    }
    None
}

/// The tables a migration creates.
pub(crate) fn created_tables(sql: &str) -> Vec<String> {
    let normal = normalise(sql);
    let upper = normal.to_ascii_uppercase();
    upper
        .match_indices("CREATE TABLE ")
        .filter_map(|(index, found)| {
            let rest = normal[index + found.len()..].trim_start();
            let rest = rest
                .strip_prefix("IF NOT EXISTS ")
                .or_else(|| rest.strip_prefix("if not exists "))
                .unwrap_or(rest);
            let name = rest
                .split(|character: char| {
                    !(character.is_ascii_alphanumeric() || character == '_' || character == '.')
                })
                .next()?;
            (!name.is_empty()).then(|| name.rsplit('.').next().unwrap_or(name).to_owned())
        })
        .collect()
}

/// New tables, in migrations after the baseline, that break a table rule.
pub(crate) fn new_table_offences() -> Vec<String> {
    let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("migrations");
    let mut offences = Vec::new();
    for entry in std::fs::read_dir(&folder).expect("migrations folder") {
        let path = entry.expect("migration").path();
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default();
        let Some(version) = name
            .split('_')
            .next()
            .and_then(|version| version.parse::<u64>().ok())
        else {
            continue;
        };
        if version <= TABLE_RULES_BASELINE {
            continue;
        }
        let sql = std::fs::read_to_string(&path).expect("read migration");
        for table in created_tables(&sql) {
            if let Some(rule) = table_rule(&table) {
                offences.push(format!(
                    "{rule}: {name} creates {table}. AGENTS.md, \"{AGENTS_HEADING}\", rule 6, \
                     \"Links and events are shared pieces\": add a kind to the link store \
                     (`links`) instead"
                ));
            }
        }
    }
    offences
}

/// The latest migration that defines `conversation_readable_by`, and its
/// definition.
pub(crate) fn latest_readable_by() -> Option<(String, String)> {
    let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("migrations");
    let mut found: Option<(u64, String, String)> = None;
    for entry in std::fs::read_dir(&folder).expect("migrations folder") {
        let path = entry.expect("migration").path();
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default()
            .to_owned();
        let Some(version) = name
            .split('_')
            .next()
            .and_then(|version| version.parse::<u64>().ok())
        else {
            continue;
        };
        let sql = std::fs::read_to_string(&path).expect("read migration");
        if normalise(&sql).contains("FUNCTION conversation_readable_by(")
            && found
                .as_ref()
                .is_none_or(|(latest, _, _)| version > *latest)
        {
            found = Some((version, name, sql));
        }
    }
    found.map(|(_, name, sql)| (name, sql))
}

/// Why a definition of `conversation_readable_by` is more than one call to
/// `conversation_visible_to` with its own two arguments, or None when it is
/// exactly that (ruling R32).
pub(crate) fn readable_by_problem(sql: &str) -> Option<String> {
    let normal = normalise(sql);
    let start = normal.find("FUNCTION conversation_readable_by(")?
        + "FUNCTION conversation_readable_by(".len();
    let close = normal[start..].find(')')? + start;
    let arguments = normal[start..close]
        .split(',')
        .filter_map(|argument| argument.split_whitespace().next())
        .collect::<Vec<_>>();
    let [first, second] = arguments.as_slice() else {
        return Some(format!("it takes {} arguments, not two", arguments.len()));
    };
    let body_start = normal[close..].find("$$")? + close + 2;
    let body_end = normal[body_start..].find("$$")? + body_start;
    let body = normal[body_start..body_end]
        .trim()
        .trim_end_matches(';')
        .trim();
    let expected = format!("SELECT conversation_visible_to({first}, {second})");
    (body != expected).then(|| format!("its body is `{body}`, not `{expected}`"))
}

fn allowances() -> BTreeMap<String, BTreeMap<String, usize>> {
    serde_json::from_str(include_str!("structure_guards/allowances.json"))
        .expect("structure_guards/allowances.json is a map of rule to file to count")
}

/// Every rule's count per file over the server's source, test tails cut.
pub(crate) fn counts() -> BTreeMap<&'static str, BTreeMap<String, usize>> {
    let files = rust_files(&server_src());
    RULES
        .iter()
        .map(|rule| {
            let per_file = files
                .iter()
                .filter(|(path, _)| !SKIPPED.contains(&path.as_str()))
                .filter(|(path, _)| !exempt(rule.id, path))
                .filter_map(|(path, source)| {
                    let found = (rule.count)(strip_tests(source));
                    (found > 0).then(|| (path.clone(), found))
                })
                .collect();
            (rule.id, per_file)
        })
        .collect()
}

/// A rule's failures and hints for one scan. A rule holds to the sum of its
/// allowances, not file by file, so code that moves between files needs no
/// bookkeeping; a rule fails only when the tree as a whole grows an offender.
/// The per-file numbers say where today's offenders are.
pub(crate) fn judge(
    rule: &Rule,
    per_file: &BTreeMap<String, usize>,
    allowed: &BTreeMap<String, usize>,
) -> (Vec<String>, Vec<String>) {
    let mut failures = Vec::new();
    let mut hints = Vec::new();
    let allowed_total: usize = allowed.values().sum();
    if allowed_total > rule.ceiling {
        failures.push(format!(
            "{}: the allowances add up to {allowed_total}, above the ceiling of {}. Raise the \
             ceiling only with a reason in the pull request (AGENTS.md, \"{AGENTS_HEADING}\", {})",
            rule.id, rule.ceiling, rule.agents_rule
        ));
    }
    let found_total: usize = per_file.values().sum();
    if found_total > allowed_total {
        let over = per_file
            .iter()
            .filter(|(file, found)| **found > allowed.get(*file).copied().unwrap_or(0))
            .map(|(file, found)| format!("{file} has {found}"))
            .collect::<Vec<_>>()
            .join(", ");
        failures.push(format!(
            "{}: {found_total} found, {allowed_total} allowed ({over}). AGENTS.md, \
             \"{AGENTS_HEADING}\", {}",
            rule.id, rule.agents_rule
        ));
    } else if found_total < allowed_total {
        hints.push(format!(
            "{}: {found_total} found, {allowed_total} allowed; allowances.json can come down",
            rule.id
        ));
    }
    (failures, hints)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tree_keeps_within_its_allowances() {
        let allowances = allowances();
        for id in allowances.keys() {
            assert!(
                RULES.iter().any(|rule| rule.id == id),
                "allowances.json names {id}, which is no rule"
            );
        }
        let counts = counts();
        let mut failures = Vec::new();
        let mut hints = Vec::new();
        for rule in RULES {
            let per_file = counts.get(rule.id).cloned().unwrap_or_default();
            let allowed = allowances.get(rule.id).cloned().unwrap_or_default();
            let (failed, hinted) = judge(rule, &per_file, &allowed);
            failures.extend(failed);
            hints.extend(hinted);
        }
        for hint in &hints {
            eprintln!("hint: {hint}");
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    /// A1 guard G10: the built-in host never depends on the server; the
    /// server gives it what it needs through its traits and the protocol.
    #[test]
    fn the_built_in_host_does_not_depend_on_the_server() {
        let manifest = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../crates/builtin-host/Cargo.toml");
        let manifest =
            std::fs::read_to_string(manifest).expect("read the built-in host's manifest");
        assert!(
            !manifest.contains("agent-workspace-server"),
            "crates/builtin-host must not depend on the server crate"
        );
    }

    /// Every source file that uses public-key cryptography (signatures, key
    /// exchange, TLS, JWTs) has a row in `docs/operations/cryptography.md`,
    /// so the inventory a post-quantum move needs stays whole. Tests are
    /// not counted; the TLS crate itself is the inventory's first row.
    #[test]
    fn public_key_crypto_is_in_the_inventory() {
        const MARKERS: &[&str] = &[
            "aws_lc_rs::signature",
            "aws_lc_rs::agreement",
            "aws_lc_rs::kem",
            "aws_lc_rs::rsa",
            "Ed25519KeyPair",
            "EcdsaKeyPair",
            "PqdsaKeyPair",
            "ECDH_P256",
            "jsonwebtoken",
            "rustls",
            "use ring",
            "ring::signature",
            "agent_workspace_tls",
            "signing::",
        ];
        let repository = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let inventory = std::fs::read_to_string(repository.join("docs/operations/cryptography.md"))
            .expect("read docs/operations/cryptography.md");
        let mut roots = vec!["apps/server/src".to_owned()];
        for parent in ["crates", "connectors", "examples"] {
            for entry in std::fs::read_dir(repository.join(parent)).expect("read a source folder") {
                let source = entry.expect("entry").path().join("src");
                if source.is_dir() {
                    let name = source
                        .strip_prefix(&repository)
                        .expect("under the repository")
                        .to_string_lossy()
                        .replace('\\', "/");
                    roots.push(name);
                }
            }
        }
        let mut missing = Vec::new();
        for root in roots {
            for (relative, source) in rust_files(&repository.join(&root)) {
                let path = format!("{root}/{relative}");
                if path.starts_with("crates/tls/")
                    || path.starts_with("apps/server/src/test_support/")
                    || path == "apps/server/src/structure_guards.rs"
                {
                    continue;
                }
                let code = strip_tests(&source);
                if MARKERS.iter().any(|marker| code.contains(marker))
                    && !inventory.contains(&format!("`{path}`"))
                {
                    missing.push(path);
                }
            }
        }
        assert!(
            missing.is_empty(),
            "these files use public-key cryptography; give each a row in \
             docs/operations/cryptography.md: {missing:?}"
        );
    }

    /// C1.2: a thread is made only by `conversations/threads.rs` (and the
    /// development seed), so every path gets the same lock, name policy,
    /// read state, event and audit row.
    #[test]
    fn threads_are_made_in_one_place() {
        let offenders = rust_files(&server_src())
            .iter()
            .filter(|(path, _)| !SKIPPED.contains(&path.as_str()))
            .filter(|(path, _)| path != "conversations/threads.rs" && path != "seed.rs")
            .filter(|(_, source)| {
                sql(strip_tests(source)).any(|sql| {
                    sql.contains("INSERT INTO conversations") && sql.contains("'thread'")
                })
            })
            .map(|(path, _)| path.clone())
            .collect::<Vec<_>>();
        assert!(
            offenders.is_empty(),
            "threads inserted outside conversations::threads::create: {offenders:?}"
        );
    }

    /// Prints today's counts in the allowances format. Run with
    /// `cargo test -p agent-workspace-server print_structure_counts -- --ignored --nocapture`.
    #[test]
    #[ignore = "prints counts for writing allowances"]
    fn print_structure_counts() {
        println!(
            "{}",
            serde_json::to_string_pretty(&counts()).expect("serialise counts")
        );
    }

    #[test]
    fn no_new_link_or_comment_tables() {
        let offences = new_table_offences();
        assert!(offences.is_empty(), "{}", offences.join("\n"));
    }

    /// `conversation_readable_by` adds no rule of its own (ruling R32).
    #[test]
    fn conversation_readable_by_is_one_call() {
        let (name, sql) =
            latest_readable_by().expect("a migration defines conversation_readable_by");
        if let Some(problem) = readable_by_problem(&sql) {
            panic!(
                "conversation_readable_by in {name}: {problem}. It stays one call to \
                 conversation_visible_to; change the rule there (AGENTS.md, \"{AGENTS_HEADING}\", rule 7)"
            );
        }
        let wrapper = "CREATE FUNCTION conversation_readable_by(c UUID, a UUID) RETURNS BOOLEAN \
                       LANGUAGE sql STABLE AS $$ SELECT conversation_visible_to(c, a) $$;";
        assert_eq!(readable_by_problem(wrapper), None);
        let drifted = wrapper.replace(
            "conversation_visible_to(c, a)",
            "conversation_visible_to(c, a) AND actor_is_admin(a)",
        );
        assert!(readable_by_problem(&drifted).is_some());
        let swapped = wrapper.replace(
            "conversation_visible_to(c, a)",
            "conversation_visible_to(a, c)",
        );
        assert!(readable_by_problem(&swapped).is_some());
    }

    #[test]
    fn table_rules_catch_new_stores() {
        let sql = "CREATE TABLE IF NOT EXISTS task_links (id uuid);\n\
                   create table page_annotations (id uuid); CREATE TABLE settings (id uuid);";
        let tables = created_tables(sql);
        assert_eq!(tables, ["task_links", "page_annotations", "settings"]);
        assert_eq!(table_rule("task_links"), Some("link_tables"));
        assert_eq!(table_rule("record_references"), Some("link_tables"));
        assert_eq!(table_rule("page_annotations"), Some("comment_tables"));
        assert_eq!(table_rule("settings"), None);
    }

    /// K5.17: the pooler guards fail on a planted session lock, a planted
    /// plain `SET` and a planted transaction across an HTTP call, and pass
    /// their transaction-scoped neighbours.
    #[test]
    fn pooler_guards_catch_what_a_pooler_cant_carry() {
        let literal = |sql: &str| format!("let q = r#\"{sql}\"#;");
        assert_eq!(
            session_advisory_locks(&literal("SELECT pg_advisory_lock(42)")),
            1
        );
        assert_eq!(
            session_advisory_locks(&literal("SELECT pg_try_advisory_lock(1); SELECT 1")),
            1
        );
        assert_eq!(
            session_advisory_locks(&literal("SELECT pg_advisory_xact_lock(42)")),
            0
        );
        assert_eq!(pooler_safe_sql(&literal("SET search_path TO x")), 1);
        assert_eq!(pooler_safe_sql(&literal("SET statement_timeout = 0")), 1);
        assert_eq!(pooler_safe_sql(&literal("PREPARE q AS SELECT 1")), 1);
        assert_eq!(
            pooler_safe_sql(&literal("SELECT set_config('app.x', $1, false)")),
            1
        );
        assert_eq!(
            pooler_safe_sql(&literal("SET LOCAL lock_timeout = '1s'")),
            0
        );
        assert_eq!(
            pooler_safe_sql(&literal("BEGIN; SELECT set_config('app.x', 'y', true)")),
            0
        );
        assert_eq!(
            pooler_safe_sql(&literal("UPDATE things SET title = $1 WHERE id = $2")),
            0
        );
        assert_eq!(listen_outside_wake(&literal("LISTEN events")), 1);
        assert_eq!(
            listen_outside_wake("let listener = PgListener::connect(url).await?;"),
            1
        );
        let across = r#"
async fn notify(pool: &PgPool, client: &reqwest::Client) -> Result<(), Error> {
    let mut transaction = pool.begin().await?;
    lock(&mut transaction).await?;
    client.post(url).send().await?;
    transaction.commit().await?;
    Ok(())
}
"#;
        assert_eq!(transactions_across_calls(across), 1);
        let after = r#"
async fn notify(pool: &PgPool, client: &reqwest::Client) -> Result<(), Error> {
    let mut transaction = pool.begin().await?;
    lock(&mut transaction).await?;
    transaction.commit().await?;
    client.post(url).send().await?;
    Ok(())
}
"#;
        assert_eq!(transactions_across_calls(after), 0);
    }

    #[test]
    fn each_rule_matches_its_pattern_and_not_its_neighbours() {
        let literal = |sql: &str| format!("let q = r#\"{sql}\"#;");
        assert_eq!(
            raw_role_checks(&literal("WHERE m.role IN ('owner', 'admin')")),
            1
        );
        assert_eq!(
            raw_role_checks(&literal("WHERE role = 'viewer' OR role <> 'admin'")),
            2
        );
        assert_eq!(raw_role_checks(&literal("WHERE role_id = $1")), 0);
        assert_eq!(
            custom_role_allows("let x = \"custom_role_allows(m.role_id, 'tasks.view')\";"),
            1
        );
        assert_eq!(custom_role_allows("// custom_role_allows(m.role_id)"), 0);
        assert_eq!(
            workspace_role_enum("if role.manages() { WorkspaceRole::Owner }"),
            2
        );
        assert_eq!(workspace_role_enum("let role = MembershipRole::Owner;"), 0);
        assert_eq!(
            account_kind_checks("if actor.kind == ActorKind::Human {"),
            1
        );
        assert_eq!(account_kind_checks("let q = \"WHERE kind = 'human'\";"), 1);
        assert_eq!(
            account_kind_checks(
                "if actor.kind == ActorKind::Human { // kind-check: mechanical (sign-in)"
            ),
            0
        );
        assert_eq!(account_kind_checks("let kind = ActorKind::Human;"), 0);
        assert_eq!(agent_runs_sql(&literal("SELECT 1 FROM agent_runs run")), 1);
        assert_eq!(
            agent_runs_sql(&literal("SELECT 1 FROM agent_runs_archive")),
            0
        );
        assert_eq!(
            active_run_states_literal("\"state IN ('created', 'queued', 'starting')\""),
            1
        );
        assert_eq!(active_run_states_literal("runs::ACTIVE_RUN_STATES"), 0);
        assert_eq!(
            conversation_inserts(&literal("INSERT INTO conversations (id) VALUES ($1)")),
            1
        );
        assert_eq!(
            conversation_inserts(&literal("INSERT INTO conversation_members (id)")),
            0
        );
        assert_eq!(
            message_inserts(&literal("INSERT INTO messages (id) VALUES ($1)")),
            1
        );
        assert_eq!(
            message_inserts(&literal("INSERT INTO message_reactions (id)")),
            0
        );
        assert_eq!(
            task_core_updates(&literal("UPDATE work_items SET title = $2")),
            1
        );
        assert_eq!(
            task_core_updates(&literal("UPDATE work_item_labels SET kind = $2")),
            0
        );
        assert_eq!(
            direct_tool_calls("let x = call_tool_direct(state, name).await;"),
            1
        );
        assert_eq!(
            direct_tool_calls("pub(crate) async fn call_tool_direct("),
            0
        );
        assert_eq!(
            process_state("static CACHE: LazyLock<Mutex<HashMap<Uuid, u8>>> = x;"),
            1
        );
        assert_eq!(process_state("let guard = state.lock.lock();"), 0);
        assert_eq!(
            background_spawns("tokio::spawn(async move { work().await });"),
            1
        );
        assert_eq!(
            background_spawns("tokio::task::spawn_blocking(move || x);"),
            0
        );
        assert_eq!(server_runs_agents("let child = Command::new(binary);"), 1);
        assert_eq!(
            server_runs_agents("crate::hosts::builtin::git::remove_repository_data(root, id)"),
            1
        );
        assert_eq!(
            server_runs_agents("crate::hosts::builtin::repositories::remove(root, id)"),
            0
        );
        assert_eq!(
            server_runs_agents(
                "use crate::hosts::builtin::{git};\ngit::prepare_repository(root, r)"
            ),
            1
        );
        assert_eq!(
            server_runs_agents("use crate::hosts::builtin::{git::prepare_repository};"),
            1
        );
        assert_eq!(server_runs_agents("let digit::x = 1; mygit::y();"), 0);
        assert_eq!(
            server_runs_agents(
                "let tar = Command::new(\"tar\"); // g10: not an agent (backup archive)"
            ),
            0
        );
        assert_eq!(vendor_names_core("let label = \"Ask Claude\";"), 1);
        assert_eq!(vendor_names_core("let label = \"Ask the agent\";"), 0);
        assert_eq!(
            notification_detail_text(
                "notification.detail = serde_json::json!({\n    \"title\": \"New comment\",\n    \"preview\": preview,\n    \"href\": href,\n});"
            ),
            1
        );
        assert_eq!(
            notification_detail_text(
                "detail: json!({\n    \"body\": format!(\"{} said\", who),\n    \"quote\": \"fixed\",\n    \"text\": comment.id,\n}),\nlet other = json!({ \"preview\": preview });"
            ),
            1
        );
        assert_eq!(
            notification_detail_text(
                "let detail = json!({\n    \"pageCommentId\": id,\n    \"href\": href,\n});\n\"preview\": text,"
            ),
            0
        );
        assert_eq!(rust_role_checks("if role == \"owner\" {"), 1);
        assert_eq!(rust_role_checks("matches!(role, \"owner\" | \"admin\")"), 1);
        assert_eq!(
            rust_role_checks("MembershipRole::Owner | MembershipRole::Admin => true,"),
            1
        );
        assert_eq!(rust_role_checks("let role = \"owner\";"), 0);
        assert_eq!(
            access_bypasses("let decision = authorize(&subject, action, resource);"),
            1
        );
        assert_eq!(
            access_bypasses("let subject = Subject::new(actor, kind, true, None, None);"),
            1
        );
        assert_eq!(
            access_bypasses("if policy::agent_limit_hides(actor, project, permission) {"),
            1
        );
        assert_eq!(access_bypasses("pub fn authorize(subject: &Subject) {"), 0);
        assert_eq!(access_bypasses("require_authorize(&x);"), 0);
        assert_eq!(
            access_bypasses("use crate::policy::{authorize, Subject};"),
            0
        );
        assert_eq!(account_kind_strings("if kind == \"human\" {"), 1);
        assert_eq!(
            account_kind_strings("let q = \"WHERE actor.kind IN ('human', 'external_agent')\";"),
            1
        );
        assert_eq!(
            account_kind_strings("if account.kind == AccountKind::Agent {"),
            1
        );
        assert_eq!(
            account_kind_strings("if kind == \"human\" { // kind-check: mechanical (sign-in)"),
            0
        );
        assert!(exempt("access_bypasses", "policy.rs"));
        assert!(exempt("raw_role_checks", "access/holding.rs"));
        assert!(!exempt("raw_role_checks", "roles.rs"));
        assert!(exempt("vendor_names_core", "provider/codex_cloud.rs"));
        assert!(!exempt("vendor_names_core", "mcp.rs"));
    }

    /// A new offender in a file with no allowance fails, naming the rule and
    /// the AGENTS.md heading; a file under its allowance passes.
    #[test]
    fn a_new_offender_fails_and_a_lower_count_passes() {
        let rule = RULES
            .iter()
            .find(|rule| rule.id == "raw_role_checks")
            .expect("rule");
        let scratch =
            "let q = \"SELECT 1 FROM organization_memberships WHERE role IN ('owner','admin')\";";
        let allowed = BTreeMap::new();
        let found = (rule.count)(scratch);
        let failures = judge(
            rule,
            &BTreeMap::from([("scratch.rs".to_owned(), found)]),
            &allowed,
        );
        assert_eq!(failures.0.len(), 1, "{failures:?}");
        assert!(failures.0[0].contains("raw_role_checks"), "{failures:?}");
        assert!(failures.0[0].contains(AGENTS_HEADING), "{failures:?}");
        let allowed = BTreeMap::from([("scratch.rs".to_owned(), 3)]);
        let failures = judge(
            rule,
            &BTreeMap::from([("scratch.rs".to_owned(), found)]),
            &allowed,
        );
        assert!(failures.0.is_empty(), "{failures:?}");
        assert_eq!(failures.1.len(), 1, "a hint to lower it: {failures:?}");
        // Code that moves to another file takes nothing from the allowances.
        let moved = judge(
            rule,
            &BTreeMap::from([("elsewhere.rs".to_owned(), 1)]),
            &BTreeMap::from([("scratch.rs".to_owned(), 1)]),
        );
        assert!(moved.0.is_empty() && moved.1.is_empty(), "{moved:?}");
    }

    #[test]
    fn conversation_listings_counts_unfiltered_reads() {
        let unfiltered = "let x = r#\"SELECT name FROM conversations WHERE project_id = $1\"#;";
        let filtered = "let x = r#\"SELECT name FROM conversations c WHERE conversation_visible_to(c.id, $2)\"#;";
        let explained = "let x = \"SELECT 1 FROM messages -- visibility: by id after conversation_access\n WHERE id = $1\";";
        let other_table = "let x = \"SELECT 1 FROM conversation_entries WHERE id = $1\";";
        assert_eq!(conversation_listings(unfiltered), 1);
        assert_eq!(conversation_listings(filtered), 0);
        assert_eq!(conversation_listings(explained), 0);
        assert_eq!(conversation_listings(other_table), 0);
    }
}
