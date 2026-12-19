//! The access rules on file (AWD-243).
//!
//! Who can see what is decided by SQL functions that migrations replace
//! whole: the function in force is the last `CREATE OR REPLACE` of it
//! among a few hundred files, and a review of the migration that changes
//! one shows a new body with nothing to compare it to. So each function
//! the access rules run through has one file in `apps/server/access-rules/`
//! holding it as the migrations leave it. This test fails when a file and
//! the migrated database differ, which makes the pull request that changes
//! a rule carry the change as a diff of the rule.
//!
//! Which functions: the ones a query asks by name (`ASKED_BY_NAME`), the
//! ones a row policy calls, and every function of ours any of those calls,
//! however far down.
//!
//! After a migration changes one, write the files again and commit them:
//! `ACCESS_RULES_WRITE=1 cargo test -p agent-workspace-server --test
//! integration -- access_rules_on_file`.

use std::{collections::BTreeMap, fmt::Write as _, fs, path::PathBuf};

use super::support::db::db;

/// The access functions queries join or call by name.
const ASKED_BY_NAME: [&str; 10] = [
    "actor_can_access_project",
    "conversation_readable_by",
    "conversation_visible_to",
    "doc_hidden",
    "doc_open_to",
    "knowledge_open_to",
    "page_visible_to",
    "space_readable_by",
    "spaces_readable_by",
    "subject_visible_to",
];

fn folder() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("access-rules")
}

/// One function as its file holds it: built from the catalogue's own
/// columns, so the text doesn't change with the PostgreSQL version that
/// prints it, and the body is the migration's, character for character.
#[derive(sqlx::FromRow)]
struct Function {
    name: String,
    arguments: String,
    result: String,
    language: String,
    volatility: String,
    strict: bool,
    definer: bool,
    settings: Vec<String>,
    body: String,
}

impl Function {
    fn statement(&self) -> String {
        // The opening words come in two parts: a guard refuses the whole
        // phrase anywhere in a test's source.
        let mut text = format!(
            "CREATE OR REPLACE {} {}({})\nRETURNS {}\nLANGUAGE {} {}",
            "FUNCTION",
            self.name,
            self.arguments,
            self.result,
            self.language,
            match self.volatility.as_str() {
                "i" => "IMMUTABLE",
                "s" => "STABLE",
                _ => "VOLATILE",
            },
        );
        if self.strict {
            text.push_str(" STRICT");
        }
        if self.definer {
            text.push_str(" SECURITY DEFINER");
        }
        for setting in &self.settings {
            let (name, value) = setting.split_once('=').unwrap_or((setting, ""));
            let _ = write!(text, "\nSET {name} TO '{value}'");
        }
        let _ = write!(text, "\nAS $function${}$function$;\n", self.body);
        text
    }
}

/// Each access function's file as the database says it should read, by
/// name. A name with several argument lists has them all in its one file.
async fn in_the_database(pool: &sqlx::PgPool) -> BTreeMap<String, String> {
    let functions = sqlx::query_as::<_, Function>(
        r"
        WITH RECURSIVE ours AS (
            SELECT function.oid, function.proname AS name, function.prosrc AS body
            FROM pg_proc function
            JOIN pg_language language ON language.oid = function.prolang
            WHERE function.pronamespace = current_schema()::regnamespace
              AND language.lanname IN ('sql', 'plpgsql')
              AND function.prokind = 'f'
        ),
        reached(name) AS (
            SELECT DISTINCT ours.name
            FROM ours
            WHERE ours.name = ANY($1)
               OR EXISTS (
                   SELECT 1 FROM pg_policies policy
                   WHERE policy.schemaname = current_schema()
                     AND concat_ws(' ', policy.qual, policy.with_check)
                         ~ ('\m' || ours.name || '\s*\('))
            UNION
            SELECT called.name
            FROM reached
            JOIN ours calling ON calling.name = reached.name
            JOIN ours called
              ON called.name <> calling.name
             AND calling.body ~ ('\m' || called.name || '\s*\(')
        )
        SELECT function.proname::text AS name,
               pg_get_function_arguments(function.oid) AS arguments,
               pg_get_function_result(function.oid) AS result,
               language.lanname::text AS language,
               function.provolatile::text AS volatility,
               function.proisstrict AS strict,
               function.prosecdef AS definer,
               COALESCE(function.proconfig, ARRAY[]::text[]) AS settings,
               function.prosrc AS body
        FROM pg_proc function
        JOIN pg_language language ON language.oid = function.prolang
        WHERE function.pronamespace = current_schema()::regnamespace
          AND function.proname IN (SELECT name FROM reached)
        ORDER BY function.proname, pg_get_function_identity_arguments(function.oid)
        ",
    )
    .bind(ASKED_BY_NAME.map(str::to_owned).to_vec())
    .fetch_all(pool)
    .await
    .expect("read the access functions");

    let mut files = BTreeMap::<String, String>::new();
    for function in functions {
        let text = files.entry(function.name.clone()).or_insert_with(|| {
            format!(
                "-- The access rule `{}` as the migrations leave it. The test\n\
                 -- `access_rules_on_file` wrote this file and fails when it and the\n\
                 -- database differ: change the function in a migration, then write\n\
                 -- the files again (`apps/server/access-rules/README.md`).\n",
                function.name
            )
        });
        text.push('\n');
        text.push_str(&function.statement());
    }
    files
}

fn on_file() -> BTreeMap<String, String> {
    let mut files = BTreeMap::new();
    let Ok(entries) = fs::read_dir(folder()) else {
        return files;
    };
    for entry in entries {
        let path = entry.expect("an entry").path();
        if path.extension().is_some_and(|extension| extension == "sql") {
            let name = path
                .file_stem()
                .expect("a name")
                .to_string_lossy()
                .into_owned();
            files.insert(
                name,
                fs::read_to_string(&path).expect("read an access rule"),
            );
        }
    }
    files
}

/// The first line two texts differ on, numbered from one.
fn first_difference(file: &str, database: &str) -> String {
    let (mut file_lines, mut database_lines) = (file.lines(), database.lines());
    for number in 1.. {
        match (file_lines.next(), database_lines.next()) {
            (Some(on_file), Some(migrated)) if on_file == migrated => {}
            (None, None) => break,
            (on_file, migrated) => {
                return format!(
                    "line {number}: the file has {:?}, the database {:?}",
                    on_file.unwrap_or("(nothing more)"),
                    migrated.unwrap_or("(nothing more)"),
                );
            }
        }
    }
    "they differ only in how they end".to_owned()
}

#[tokio::test]
async fn access_rules_on_file_are_the_ones_the_migrations_leave() {
    let Some(database) = db("access_rules_on_file").await else {
        return;
    };
    let migrated = in_the_database(&database.pool).await;
    database.finish().await;
    for name in ASKED_BY_NAME {
        assert!(
            migrated.contains_key(name),
            "{name} is asked by name and the database has no such function"
        );
    }

    if std::env::var_os("ACCESS_RULES_WRITE").is_some() {
        fs::create_dir_all(folder()).expect("the access-rules folder");
        for name in on_file()
            .keys()
            .filter(|name| !migrated.contains_key(*name))
        {
            fs::remove_file(folder().join(format!("{name}.sql"))).expect("remove a stale file");
        }
        for (name, text) in &migrated {
            fs::write(folder().join(format!("{name}.sql")), text).expect("write an access rule");
        }
        return;
    }

    let files = on_file();
    let mut problems = Vec::new();
    for (name, text) in &migrated {
        match files.get(name) {
            None => problems.push(format!("{name}: no file, and the access rules reach it")),
            Some(file) if file != text => {
                problems.push(format!("{name}: {}", first_difference(file, text)));
            }
            Some(_) => {}
        }
    }
    for name in files.keys().filter(|name| !migrated.contains_key(*name)) {
        problems.push(format!(
            "{name}: a file, and the access rules no longer reach such a function"
        ));
    }
    assert!(
        problems.is_empty(),
        "The access rules in apps/server/access-rules/ aren't the ones the migrations \
         leave:\n  {}\nIf a migration changed them on purpose, write the files again and \
         commit them, so the change shows as a diff of the rule:\n  ACCESS_RULES_WRITE=1 \
         cargo test -p agent-workspace-server --test integration -- access_rules_on_file",
        problems.join("\n  ")
    );
}

/// A rule that holds a query of its own is written in PL/pgSQL. PostgreSQL
/// folds an SQL-language function into its caller only when the body is a
/// plain expression; one that holds a query is planned when the calling
/// statement first reaches it, and when the caller is itself such a
/// function, that is once for every call. `conversation_visible_to` cost
/// 3 ms a row that way (20,000 rows: a minute) until
/// `20261212015629_access_checks_keep_their_plans.sql`; PL/pgSQL keeps the
/// plan for the life of the connection. A rule that answers with a set
/// (`spaces_readable_by`, `doc_hidden`) is joined by its caller and stays
/// SQL.
#[test]
fn an_access_rule_that_holds_a_query_keeps_its_plan() {
    // Spelled in two halves: `no_test_redefines_a_database_function` looks for
    // the whole phrase in test sources, and this test only reads the files.
    let definition = ["CREATE OR", " REPLACE FUNCTION "].concat();
    let mut replanned = Vec::new();
    for (name, text) in on_file() {
        for function in text.split(definition.as_str()).skip(1) {
            let (heading, body) = function
                .split_once("AS $function$")
                .expect("a function with a body");
            let answers_with_a_set = heading
                .lines()
                .any(|line| line.starts_with("RETURNS SETOF") || line.starts_with("RETURNS TABLE"));
            if !heading.contains("\nLANGUAGE sql ") || answers_with_a_set {
                continue;
            }
            let body = body.to_lowercase().replace("distinct from", "");
            let holds_a_query = body
                .split(|character: char| !(character.is_alphanumeric() || character == '_'))
                .any(|word| word == "from" || word == "exists");
            if holds_a_query {
                replanned.push(name.clone());
            }
        }
    }
    assert!(
        replanned.is_empty(),
        "These access rules are SQL-language functions that hold a query, so PostgreSQL plans \
         them again on every call from another function: {replanned:?}. Write each as \
         `LANGUAGE plpgsql` with `#variable_conflict use_column` and `BEGIN RETURN (<the \
         query>); END`, as the other rules in apps/server/access-rules/ are."
    );
}

/// What `no_test_redefines_a_database_function` (tenancy_row_rules.rs)
/// leaves open for these functions: a test that makes its own function of
/// the same name in a schema that is searched first, or does it from a
/// `.sql` file. An access rule a test reads is the one production runs.
#[test]
fn no_test_makes_a_function_named_like_an_access_rule() {
    let names = on_file().into_keys().collect::<Vec<_>>();
    assert!(!names.is_empty(), "no access rules on file");
    let mut folders = vec![PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests")];
    let mut found = Vec::new();
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(&folder).expect("read a tests folder") {
            let path = entry.expect("an entry").path();
            if path.is_dir() {
                folders.push(path);
                continue;
            }
            let source = path
                .extension()
                .is_some_and(|extension| extension == "rs" || extension == "sql");
            if !source {
                continue;
            }
            let text = fs::read_to_string(&path)
                .expect("read a test's file")
                .to_lowercase();
            // Every statement that makes a function: replacing or not,
            // with a schema before the name or not, quoted or not.
            let mut rest = text.as_str();
            while let Some(at) = rest.find("function ") {
                let before = &rest[..at];
                rest = &rest[at + "function ".len()..];
                let made = before.trim_end().ends_with("create")
                    || before.trim_end().ends_with("create or replace");
                if !made {
                    continue;
                }
                let name = rest
                    .split(|character: char| {
                        !(character.is_alphanumeric() || "_.\"".contains(character))
                    })
                    .next()
                    .unwrap_or_default()
                    .rsplit('.')
                    .next()
                    .unwrap_or_default()
                    .trim_matches('"');
                if names.iter().any(|known| known == name) {
                    found.push(format!("{}: makes a function named {name}", path.display()));
                }
            }
        }
    }
    assert!(found.is_empty(), "{found:#?}");
}
