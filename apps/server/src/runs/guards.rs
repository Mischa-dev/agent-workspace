//! A1.2: guard rails for the run service (A1 section 6).
//!
//! - G1: SQL that reads or writes the run tables lives in `src/runs/`, and
//!   in the built-in host for its own detail rows. A query elsewhere that
//!   needs a run beside its own rows takes the piece from `runs::sql`.
//! - G4: lists of active run states are written once, in `runs/state.rs`
//!   (`RunState::is_active`), and for the built-in host's states by
//!   `runs::sql::builtin_active_states`.
//! - G5: no account-kind checks in the run service: a person running a
//!   script reports exactly as an agent does.

use std::{collections::BTreeMap, path::Path};

const RUN_TABLES: &[&str] = &[
    "runs",
    "run_activities",
    "run_usage",
    "usage_reports",
    "agent_runs",
];
const SQL_VERBS: &[&str] = &["FROM", "JOIN", "INTO", "UPDATE"];
const STATES: &[&str] = &[
    "created",
    "queued",
    "starting",
    "working",
    "blocked",
    "recovering",
];

/// Every `.rs` file under `src/`, by its path from there.
fn sources() -> BTreeMap<String, String> {
    fn walk(root: &Path, folder: &Path, found: &mut BTreeMap<String, String>) {
        for entry in std::fs::read_dir(folder).expect("read source folder") {
            let path = entry.expect("source entry").path();
            if path.is_dir() {
                walk(root, &path, found);
            } else if path.extension().is_some_and(|extension| extension == "rs") {
                let name = path
                    .strip_prefix(root)
                    .expect("under src")
                    .to_string_lossy()
                    .replace('\\', "/");
                found.insert(
                    name,
                    std::fs::read_to_string(&path).expect("read source file"),
                );
            }
        }
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut found = BTreeMap::new();
    walk(&root, &root, &mut found);
    assert!(
        found.contains_key("runs/mod.rs") && found.len() > 100,
        "the walk must find the server's sources"
    );
    found
}

fn words(source: &str) -> Vec<&str> {
    source
        .split(|character: char| !(character.is_ascii_alphanumeric() || character == '_'))
        .filter(|word| !word.is_empty())
        .collect()
}

fn touches_run_tables(source: &str) -> bool {
    words(source)
        .windows(2)
        .any(|pair| SQL_VERBS.contains(&pair[0]) && RUN_TABLES.contains(&pair[1]))
}

/// A list of two or more built-in states: `'queued', 'starting'` or
/// `'created','queued'`.
fn lists_states(source: &str) -> bool {
    let quoted = |text: &str| {
        STATES
            .iter()
            .find(|state| text.starts_with(&format!("'{state}'")))
            .map(|state| state.len() + 2)
    };
    source.char_indices().any(|(index, _)| {
        let rest = &source[index..];
        quoted(rest).is_some_and(|length| {
            let after = rest[length..].trim_start();
            after
                .strip_prefix(',')
                .is_some_and(|after| quoted(after.trim_start()).is_some())
        })
    })
}

fn check(guard: &str, exempt: impl Fn(&str) -> bool, offends: impl Fn(&str) -> bool, fix: &str) {
    let failures = sources()
        .iter()
        .filter(|(name, source)| !exempt(name) && offends(source))
        .map(|(name, _)| format!("{name}: {fix}"))
        .collect::<Vec<_>>();
    assert!(failures.is_empty(), "{guard}:\n{}", failures.join("\n"));
}

#[test]
fn g1_run_sql_lives_in_the_run_service() {
    check(
        "G1",
        // structure_guards.rs names the tables as the patterns it counts;
        // the built-in host keeps its detail rows until it leaves (A1.17).
        |name| {
            name.starts_with("runs/")
                || name.starts_with("hosts/builtin/")
                || name == "structure_guards.rs"
        },
        touches_run_tables,
        "take the piece from runs::sql, or add a function to the run service (src/runs/)",
    );
}

#[test]
fn g4_active_states_are_listed_once() {
    check(
        "G4",
        |name| {
            name == "runs/state.rs"
                || name == "runs/guards.rs"
                || name == "structure_guards.rs"
                || name.starts_with("hosts/builtin/")
        },
        lists_states,
        "use runs::ACTIVE_RUN_STATES or runs::sql::builtin_active_states",
    );
}

#[test]
fn g5_the_run_service_never_asks_what_kind_of_account_reports() {
    for (name, source) in sources() {
        if !(name.starts_with("runs/") || name.starts_with("requests/"))
            || name == "runs/guards.rs"
            || name == "runs/mod.rs"
        {
            continue;
        }
        for forbidden in [
            "ActorKind::",
            "actor.kind =",
            "kind = 'human'",          // kind-check: mechanical (G5's own pattern)
            "kind = 'external_agent'", // kind-check: mechanical (G5's own pattern)
        ] {
            assert!(
                !source.contains(forbidden),
                "{name} checks an account's kind ({forbidden}); the run service treats every account alike"
            );
        }
    }
}

#[test]
fn the_guards_see_what_they_look_for() {
    assert!(touches_run_tables("SELECT 1 FROM agent_runs run"));
    assert!(touches_run_tables("UPDATE runs SET"));
    assert!(!touches_run_tables("FROM runs_view"));
    assert!(!touches_run_tables("from runs"));
    assert!(lists_states("state IN ('created', 'queued')"));
    assert!(lists_states("('starting','working')"));
    assert!(!lists_states("state = 'queued'"));
}
