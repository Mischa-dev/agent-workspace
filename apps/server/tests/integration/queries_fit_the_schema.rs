//! Every query written out in the server's source is held up to the
//! migrated database (AWD-276).
//!
//! The server's SQL is checked when it runs, not when it compiles, so a
//! query nobody's test happens to run can be wrong for months. Two ways it
//! goes wrong are silent until the row that triggers them turns up:
//!
//! 1. **It names something a migration took away** (a column, a table, a
//!    function). The query fails the first time it runs.
//! 2. **It reads a column that can be empty as one that never is.** A
//!    migration makes a column optional (DMs left their spaces, so every
//!    `project_id` beside a conversation became optional) and a reader that
//!    still decodes it as required works for every old row and fails on the
//!    first new one. In a background sweep that takes the oldest rows first,
//!    that one row stops the sweep for good: the reply sweep failed every
//!    three seconds for five days on one DM (AWD-276).
//!
//! So this test asks PostgreSQL to prepare each literal query (it executes
//! nothing) and compares what it says about the result's columns with the
//! Rust type the source decodes them into.
//!
//! When it fails on a column that can't be empty in the rows the query
//! reads, say why in the query itself, on a line of its own:
//!
//! ```sql
//! -- not null: project_id: a channel is always in a space
//! -- not null: avatar, avatar_type: only accounts with an avatar are read
//! ```
//!
//! Otherwise read it as an `Option`, or give it a value in SQL
//! (`COALESCE(project_id, direct_scope_id())`). A query that isn't meant
//! for the migrated schema (it reads a temporary table it made, or runs
//! before the migrations do) says so with `-- outside the schema: <why>`.
//!
//! A query kept in a string constant, or put together by `format!` from
//! nothing but string constants, is read the same way. What it can't see:
//! SQL built from anything else at run time, rows decoded by hand with
//! `row.get`, and the unit tests at the foot of a file.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
};

use sqlx::{Column, Executor, PgConnection, postgres::PgColumn};

use super::support::db::db;

/// What a query's rows are decoded into.
enum Shape {
    /// `query_scalar::<_, T>`.
    Scalar(String),
    /// `query_as::<_, (A, B)>`, by position.
    Tuple(Vec<String>),
    /// `query_as::<_, Row>`, by column name.
    Named(String),
    /// `sqlx::query(...)`: nothing to compare, but it must still prepare.
    Untyped,
}

struct Site {
    file: String,
    line: usize,
    shape: Shape,
    sql: String,
}

#[tokio::test]
async fn queries_fit_the_schema() {
    let Some(db) = db("queries_fit_the_schema").await else {
        return;
    };
    let mut connection = db.pool.acquire().await.expect("connection");
    views_as_tables(&mut connection).await;

    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    rust_files(&root, &mut files);
    files.sort();
    let sources: Vec<(String, String)> = files
        .iter()
        .map(|path| {
            let name = path
                .strip_prefix(&root)
                .expect("under src")
                .display()
                .to_string();
            let source = fs::read_to_string(path).expect("source");
            // A file's unit tests hold SQL as sample text for the guards.
            let code = source
                .find("\n#[cfg(test)]\nmod ")
                .map_or(source.as_str(), |tests| &source[..tests])
                .to_owned();
            (name, code)
        })
        .collect();
    let rows = RowTypes::read(&sources);
    let constants = Constants::read(&sources);
    let sites: Vec<Site> = sources
        .iter()
        .flat_map(|(file, source)| sites(file, source, &constants))
        .collect();
    assert!(
        sites.len() > 1000,
        "found only {} queries: the scan no longer matches how the source writes them",
        sites.len()
    );

    let mut problems = Vec::new();
    let mut compared = 0;
    for site in &sites {
        if annotation(&site.sql, "outside the schema").is_some() {
            continue;
        }
        let described = match (&mut *connection).describe(site.sql.as_str()).await {
            Ok(described) => described,
            Err(error) => {
                if let Some(missing) = missing_thing(&error) {
                    problems.push(format!(
                        "{}:{} names something the schema doesn't have: {missing}",
                        site.file, site.line
                    ));
                }
                // Anything else is PostgreSQL wanting the parameter types
                // the server sends when it runs the query.
                continue;
            }
        };
        let columns = described.columns();
        let nullable = |index: usize| described.nullable(index) == Some(true);
        let mut read_as: Vec<(&PgColumn, String)> = Vec::new();
        match &site.shape {
            Shape::Untyped => continue,
            Shape::Scalar(ty) => {
                if let Some(column) = columns.first().filter(|_| nullable(0)) {
                    read_as.push((column, ty.clone()));
                }
            }
            Shape::Tuple(types) => {
                // A tuple of the wrong length fails every time it runs, so
                // some test has met it; only the lengths that agree say
                // which type reads which column.
                if types.len() == columns.len() {
                    for (index, ty) in types.iter().enumerate() {
                        if nullable(index) {
                            read_as.push((&columns[index], ty.clone()));
                        }
                    }
                }
            }
            Shape::Named(row) => {
                let Some(fields) = rows.fields(&site.file, row) else {
                    continue;
                };
                for (index, column) in columns.iter().enumerate() {
                    if let Some(ty) = fields.get(column.name()).filter(|_| nullable(index)) {
                        read_as.push((column, ty.clone()));
                    }
                }
            }
        }
        compared += 1;
        for (column, ty) in read_as {
            if takes_null(&ty)
                || annotated_not_null(&site.sql, column.name())
                || null_ruled_out(&site.sql, column.name())
            {
                continue;
            }
            problems.push(format!(
                "{}:{} reads `{}`, which can be NULL, as {ty}",
                site.file,
                site.line,
                column.name()
            ));
        }
    }
    drop(connection);
    db.finish().await;
    assert!(
        compared > 1000,
        "compared only {compared} queries with their types"
    );
    assert!(
        problems.is_empty(),
        "{} queries don't fit the schema:\n  {}\n\nA column that can be NULL is read as an \
         Option, given a value in SQL (COALESCE), or, where the rows the query reads never \
         have it empty, the query says why on a line of its own: \
         `-- not null: <column>: <why>`. See the top of {}.",
        problems.len(),
        problems.join("\n  "),
        file!()
    );
}

/// The Rust types that read a NULL: an `Option`, or a JSON value (SQL
/// NULL isn't JSON null, but `Json<Option<T>>` and `Option<Json<T>>` both
/// name an Option, which is what the author thought about).
fn takes_null(ty: &str) -> bool {
    ty.trim_start().starts_with("Option<") || ty.contains("<Option<")
}

/// `-- <tag>: <rest>` on a line of the query, as `rest`.
fn annotation<'a>(sql: &'a str, tag: &str) -> Option<&'a str> {
    sql.lines().find_map(|line| {
        let (_, comment) = line.split_once("--")?;
        comment.trim_start().strip_prefix(tag)?.strip_prefix(':')
    })
}

/// `-- not null: <column>: <why>` (or `<column>, <column>: <why>`), with a
/// reason.
fn annotated_not_null(sql: &str, column: &str) -> bool {
    sql.lines().any(|line| {
        line.split_once("--")
            .and_then(|(_, comment)| comment.trim_start().strip_prefix("not null:"))
            .and_then(|rest| rest.split_once(':'))
            .is_some_and(|(columns, why)| {
                columns.split(',').any(|named| named.trim() == column) && why.trim().len() >= 10
            })
    })
}

/// Whether the query itself keeps rows with the column empty out: it
/// compares the column with something (`= $1`, `< now()`, `IN (...)`,
/// `IS NOT NULL`), which no NULL passes. The comparison must be on the
/// column the query reads out: with `a.project_id` selected, a comparison
/// on `b.project_id` says nothing. Where the output doesn't name the
/// column (it is renamed, or comes through `*`), the comparison is
/// trusted only when the query has one column of that name.
fn null_ruled_out(sql: &str, column: &str) -> bool {
    let code = without_comments(sql);
    let output_ends = find_word(&code, "FROM").unwrap_or(code.len());
    let returning = find_word(&code, "RETURNING").unwrap_or(code.len());
    let mut all = BTreeSet::new();
    let mut selected = BTreeSet::new();
    let mut compared = BTreeSet::new();
    for (start, _) in code.match_indices(column) {
        let before = &code[..start];
        let after = &code[start + column.len()..];
        if before.ends_with(is_word) || after.starts_with(is_word) {
            continue;
        }
        let qualifier = before
            .strip_suffix('.')
            .map(|rest| {
                let from = rest.rfind(|c: char| !is_word(c)).map_or(0, |at| at + 1);
                &rest[from..]
            })
            .unwrap_or("")
            .to_owned();
        all.insert(qualifier.clone());
        if start < output_ends || start > returning {
            selected.insert(qualifier.clone());
        }
        let after = after.trim_start();
        let before = before
            .strip_suffix('.')
            .map_or(before, |rest| rest.trim_end_matches(is_word))
            .trim_end();
        if ["=", "<", ">", "IS NOT NULL", "IN ", "IN(", "BETWEEN "]
            .iter()
            .any(|operator| starts_with_ignoring_case(after, operator))
            || before.ends_with('=')
            || before.ends_with('<')
            || before.ends_with('>')
        {
            compared.insert(qualifier);
        }
    }
    if selected.is_empty() {
        !compared.is_empty() && all.len() == 1
    } else {
        selected.is_subset(&compared)
    }
}

/// Where the SQL keyword `word` first stands on its own.
fn find_word(code: &str, word: &str) -> Option<usize> {
    code.match_indices(word)
        .map(|(at, _)| at)
        .find(|&at| !code[..at].ends_with(is_word) && !code[at + word.len()..].starts_with(is_word))
}

fn is_word(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

fn starts_with_ignoring_case(text: &str, prefix: &str) -> bool {
    text.len() >= prefix.len() && text[..prefix.len()].eq_ignore_ascii_case(prefix)
}

fn without_comments(sql: &str) -> String {
    sql.lines()
        .map(|line| line.split_once("--").map_or(line, |(code, _)| code))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The column, table or function a failed prepare says is missing.
fn missing_thing(error: &sqlx::Error) -> Option<String> {
    let database = error.as_database_error()?;
    matches!(
        database.code().as_deref(),
        // undefined_column, undefined_table, undefined_function
        Some("42703" | "42P01" | "42883")
    )
    .then(|| database.message().to_owned())
}

/// PostgreSQL doesn't say whether a view's columns can be NULL, and most
/// task reads go through one (`task_rows`). Each view is replaced, in this
/// test's own database, by an empty table with its columns, nullable
/// where its definition reads a column that is (or outer-joins one): then
/// a query on the view is judged like one on its tables.
async fn views_as_tables(connection: &mut PgConnection) {
    let mut pending = sqlx::query_as::<_, (String, String)>(
        "SELECT view.relname::text, pg_get_viewdef(view.oid) \
         FROM pg_class view JOIN pg_namespace schema ON schema.oid = view.relnamespace \
         WHERE view.relkind = 'v' AND schema.nspname = current_schema()",
    )
    .fetch_all(&mut *connection)
    .await
    .expect("views");
    // (a view, a view it reads)
    let reads = sqlx::query_as::<_, (String, String)>(
        "SELECT DISTINCT reader.relname::text, read.relname::text \
         FROM pg_depend depend \
         JOIN pg_rewrite rule ON rule.oid = depend.objid \
         JOIN pg_class reader ON reader.oid = rule.ev_class \
         JOIN pg_class read ON read.oid = depend.refobjid \
         JOIN pg_namespace schema ON schema.oid = read.relnamespace \
         WHERE read.relkind = 'v' AND reader.oid <> read.oid \
           AND schema.nspname = current_schema()",
    )
    .fetch_all(&mut *connection)
    .await
    .expect("view dependencies");
    let mut done = HashSet::new();
    while !pending.is_empty() {
        let before = pending.len();
        let mut later = Vec::new();
        for (name, definition) in pending {
            if reads
                .iter()
                .any(|(reader, read)| reader == &name && !done.contains(read))
            {
                later.push((name, definition));
                continue;
            }
            let definition = definition.trim().trim_end_matches(';').to_owned();
            let described = (&mut *connection)
                .describe(definition.as_str())
                .await
                .unwrap_or_else(|error| panic!("describe the view {name}: {error}"));
            let required: Vec<String> = described
                .columns()
                .iter()
                .enumerate()
                .filter(|(index, _)| described.nullable(*index) != Some(true))
                .map(|(_, column)| column.name().to_owned())
                .collect();
            for statement in [
                format!("DROP VIEW IF EXISTS \"{name}\" CASCADE"),
                format!("CREATE TABLE \"{name}\" AS {definition} WITH NO DATA"),
            ]
            .into_iter()
            .chain(required.iter().map(|column| {
                format!("ALTER TABLE \"{name}\" ALTER COLUMN \"{column}\" SET NOT NULL")
            })) {
                sqlx::query(&statement)
                    .execute(&mut *connection)
                    .await
                    .unwrap_or_else(|error| panic!("{statement}: {error}"));
            }
            done.insert(name);
        }
        pending = later;
        assert!(pending.len() < before, "views that read each other");
    }
}

fn rust_files(folder: &Path, found: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(folder).expect("source folder").flatten() {
        let path = entry.path();
        if path.is_dir() {
            rust_files(&path, found);
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            found.push(path);
        }
    }
}

/// The queries of one file whose SQL is a string literal.
fn sites(file: &str, source: &str, constants: &Constants) -> Vec<Site> {
    let mut found = Vec::new();
    for (opening, typed) in [
        ("query_as::<_, ", true),
        ("query_scalar::<_, ", true),
        ("sqlx::query(", false),
    ] {
        let mut from = 0;
        while let Some(at) = source[from..].find(opening) {
            let start = from + at + opening.len();
            from = start;
            let line = source[..start].matches('\n').count() + 1;
            let (shape, argument) = if typed {
                let Some(end) = closing(source, start, '<', '>') else {
                    continue;
                };
                let ty = source[start..end].trim();
                let after = &source[end + 1..];
                if !after.starts_with('(') {
                    continue;
                }
                let shape = if opening.starts_with("query_scalar") {
                    Shape::Scalar(ty.to_owned())
                } else if let Some(inner) = ty.strip_prefix('(').and_then(|ty| ty.strip_suffix(')'))
                {
                    Shape::Tuple(split_types(inner))
                } else {
                    Shape::Named(ty.rsplit("::").next().unwrap_or(ty).to_owned())
                };
                (shape, end + 2)
            } else {
                (Shape::Untyped, start)
            };
            if let Some(sql) = query_text(&source[argument..], file, constants) {
                found.push(Site {
                    file: file.to_owned(),
                    line,
                    shape,
                    sql,
                });
            }
        }
    }
    found
}

/// Where the bracket opened just before `start` closes.
fn closing(source: &str, start: usize, open: char, close: char) -> Option<usize> {
    let mut depth = 1;
    for (offset, c) in source[start..].char_indices() {
        if c == open {
            depth += 1;
        } else if c == close {
            depth -= 1;
            if depth == 0 {
                return Some(start + offset);
            }
        }
    }
    None
}

/// `A, Option<(B, C)>, D` as its three types.
fn split_types(types: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut depth = 0;
    let mut current = String::new();
    for c in types.chars() {
        match c {
            '<' | '(' | '[' => depth += 1,
            '>' | ')' | ']' => depth -= 1,
            ',' if depth == 0 => {
                found.push(current.trim().to_owned());
                current.clear();
                continue;
            }
            _ => {}
        }
        current.push(c);
    }
    if !current.trim().is_empty() {
        found.push(current.trim().to_owned());
    }
    found
}

/// The SQL a query call is given, when the source spells it out: a string
/// literal, a string constant, or a `format!` that only puts string
/// constants into a literal (`format!("{RULE_SELECT} WHERE rule.id = $1")`).
/// None for anything built at run time.
fn query_text(argument: &str, file: &str, constants: &Constants) -> Option<String> {
    let argument = argument.trim_start();
    if let Some(literal) = string_literal(argument) {
        return Some(literal);
    }
    let argument = argument.strip_prefix('&').unwrap_or(argument).trim_start();
    if let Some(formatted) = argument.strip_prefix("format!(") {
        let template = string_literal(formatted)?;
        return filled(&template, file, constants);
    }
    let name: String = argument
        .chars()
        .take_while(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || *c == '_')
        .collect();
    let after = argument[name.len()..].trim_start();
    if name.is_empty() || !(after.starts_with(')') || after.starts_with(',')) {
        return None;
    }
    constants.value(file, &name).map(str::to_owned)
}

/// A `format!` template with each `{NAME}` replaced by that constant's
/// text. None when a hole is anything but a string constant this can find.
fn filled(template: &str, file: &str, constants: &Constants) -> Option<String> {
    let mut sql = String::new();
    let mut rest = template;
    while let Some(at) = rest.find(['{', '}']) {
        sql.push_str(&rest[..at]);
        let brace = &rest[at..];
        if brace.starts_with("{{") || brace.starts_with("}}") {
            sql.push_str(&brace[..1]);
            rest = &brace[2..];
            continue;
        }
        let end = brace.find('}')?;
        sql.push_str(constants.value(file, &brace[1..end])?);
        rest = &brace[end + 1..];
    }
    sql.push_str(rest);
    Some(sql)
}

/// The string constants of the source (`const NAME: &str = "..."`), by
/// file, and by name alone where only one file has that name.
struct Constants {
    by_file: HashMap<String, HashMap<String, String>>,
    unique: HashMap<String, Option<String>>,
}

impl Constants {
    fn read(sources: &[(String, String)]) -> Self {
        let mut by_file: HashMap<String, HashMap<String, String>> = HashMap::new();
        let mut unique: HashMap<String, Option<String>> = HashMap::new();
        for (file, source) in sources {
            let mut from = 0;
            while let Some(at) = source[from..].find("const ") {
                let start = from + at + "const ".len();
                from = start;
                let Some((name, rest)) = source[start..].split_once(':') else {
                    continue;
                };
                let rest = rest.trim_start();
                let Some(rest) = rest
                    .strip_prefix("&str")
                    .or_else(|| rest.strip_prefix("&'static str"))
                else {
                    continue;
                };
                let Some(value) = rest.trim_start().strip_prefix('=').and_then(string_literal)
                else {
                    continue;
                };
                let name = name.trim().to_owned();
                unique
                    .entry(name.clone())
                    .and_modify(|seen| *seen = None)
                    .or_insert_with(|| Some(value.clone()));
                by_file.entry(file.clone()).or_default().insert(name, value);
            }
        }
        Self { by_file, unique }
    }

    fn value(&self, file: &str, name: &str) -> Option<&str> {
        self.by_file
            .get(file)
            .and_then(|constants| constants.get(name))
            .or_else(|| self.unique.get(name).and_then(Option::as_ref))
            .map(String::as_str)
    }
}

/// The string literal `text` starts with (raw or not), as the string it
/// stands for; None when the argument is anything else.
fn string_literal(text: &str) -> Option<String> {
    let text = text.trim_start();
    if let Some(body) = text.strip_prefix("r#\"") {
        return Some(body[..body.find("\"#")?].to_owned());
    }
    if let Some(body) = text.strip_prefix("r\"") {
        return Some(body[..body.find('"')?].to_owned());
    }
    let mut characters = text.strip_prefix('"')?.chars().peekable();
    let mut literal = String::new();
    while let Some(c) = characters.next() {
        match c {
            '"' => return Some(literal),
            '\\' => match characters.next()? {
                'n' => literal.push('\n'),
                't' => literal.push('\t'),
                // A line continuation: the break and the next line's
                // indentation aren't part of the string.
                '\n' => {
                    while characters.peek().is_some_and(|c| c.is_whitespace()) {
                        characters.next();
                    }
                }
                other => literal.push(other),
            },
            c => literal.push(c),
        }
    }
    None
}

/// The row structs of the source: each one's fields and their types.
struct RowTypes {
    /// By file, then struct name.
    by_file: HashMap<String, HashMap<String, BTreeMap<String, String>>>,
    /// By struct name, where only one struct in the source has it.
    unique: HashMap<String, Option<BTreeMap<String, String>>>,
}

impl RowTypes {
    fn read(sources: &[(String, String)]) -> Self {
        let mut by_file = HashMap::new();
        let mut unique: HashMap<String, Option<BTreeMap<String, String>>> = HashMap::new();
        for (file, source) in sources {
            let structs = structs(source);
            for (name, fields) in &structs {
                unique
                    .entry(name.clone())
                    .and_modify(|seen| *seen = None)
                    .or_insert_with(|| Some(fields.clone()));
            }
            by_file.insert(file.clone(), structs);
        }
        Self { by_file, unique }
    }

    /// The struct a query in `file` decodes into: the file's own, else the
    /// only one of that name anywhere.
    fn fields(&self, file: &str, name: &str) -> Option<&BTreeMap<String, String>> {
        self.by_file
            .get(file)
            .and_then(|structs| structs.get(name))
            .or_else(|| self.unique.get(name)?.as_ref())
    }
}

/// Every `struct Name { field: Type, ... }` of a file. A field sqlx fills
/// some other way than from its own column (`default`, `flatten`,
/// `try_from`, `json`) is left out: its type doesn't say what it reads.
fn structs(source: &str) -> HashMap<String, BTreeMap<String, String>> {
    let mut found = HashMap::new();
    let mut from = 0;
    while let Some(at) = source[from..].find("struct ") {
        let start = from + at + "struct ".len();
        from = start;
        let name: String = source[start..]
            .chars()
            .take_while(|c| is_word(*c))
            .collect();
        let rest = source[start + name.len()..].trim_start();
        if name.is_empty() || !rest.starts_with('{') {
            continue;
        }
        let body_start = source.len() - rest.len() + 1;
        let Some(end) = closing(source, body_start, '{', '}') else {
            continue;
        };
        let mut fields = BTreeMap::new();
        let mut attributes = String::new();
        for line in source[body_start..end].lines() {
            let line = line.trim();
            if line.starts_with("#[") {
                attributes.push_str(line);
                continue;
            }
            if line.is_empty() || line.starts_with("//") {
                continue;
            }
            let declaration = line
                .strip_prefix("pub(crate) ")
                .or_else(|| line.strip_prefix("pub(super) "))
                .or_else(|| line.strip_prefix("pub "))
                .unwrap_or(line);
            if let Some((field, ty)) = declaration.split_once(':')
                && field.chars().all(is_word)
                && !["default", "flatten", "try_from", "json"]
                    .iter()
                    .any(|other| attributes.contains(other))
            {
                let column = attributes
                    .split_once("rename = \"")
                    .and_then(|(_, rest)| rest.split_once('"'))
                    .map_or(field, |(renamed, _)| renamed);
                fields.insert(
                    column.to_owned(),
                    ty.trim().trim_end_matches(',').trim().to_owned(),
                );
            }
            attributes.clear();
        }
        found.insert(name, fields);
    }
    found
}

#[test]
fn a_comparison_rules_null_out_only_when_the_column_is_unambiguous() {
    assert!(null_ruled_out(
        "SELECT project_id FROM conversations WHERE project_id = $1",
        "project_id"
    ));
    assert!(null_ruled_out(
        "SELECT secret_id FROM links WHERE secret_id IS NOT NULL",
        "secret_id"
    ));
    assert!(null_ruled_out(
        "SELECT next_run_at FROM recurring WHERE next_run_at <= now()",
        "next_run_at"
    ));
    // Nothing compares it.
    assert!(!null_ruled_out(
        "SELECT project_id FROM conversations WHERE id = $1",
        "project_id"
    ));
    // Compared, but on another table's column.
    assert!(!null_ruled_out(
        "SELECT c.project_id FROM conversations c JOIN members m ON m.id = c.id \
         WHERE m.project_id = $1",
        "project_id"
    ));
    // Compared on the one read out, whatever else has the name.
    assert!(null_ruled_out(
        "SELECT c.project_id FROM conversations c JOIN members m ON m.project_id = c.project_id",
        "project_id"
    ));
    assert!(null_ruled_out(
        "UPDATE links SET seen = now() WHERE secret_id IS NOT NULL RETURNING secret_id",
        "secret_id"
    ));
    // A longer name that ends the same isn't the column.
    assert!(!null_ruled_out(
        "SELECT project_id FROM t WHERE other_project_id = $1",
        "project_id"
    ));
    // A comment doesn't count.
    assert!(!null_ruled_out(
        "SELECT project_id FROM t -- project_id = $1\n WHERE id = $1",
        "project_id"
    ));
    assert!(annotated_not_null(
        "SELECT project_id FROM t\n -- not null: project_id: a channel is always in a space\n",
        "project_id"
    ));
    assert!(annotated_not_null(
        "SELECT a, b FROM t\n -- not null: a, b: both are set together\n",
        "b"
    ));
    assert!(!annotated_not_null(
        "SELECT a, ab FROM t\n -- not null: ab: set when the row is made\n",
        "a"
    ));
    // A reason is required.
    assert!(!annotated_not_null(
        "SELECT project_id FROM t\n -- not null: project_id:\n",
        "project_id"
    ));
}
