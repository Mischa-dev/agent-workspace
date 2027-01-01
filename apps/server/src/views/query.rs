//! Finding a collection's records on the server, a page at a time (AWD-90).
//!
//! As task lists do (`work_items::list`), a page is found in two steps: the
//! records' IDs in order (filters, keyset and sort only), then the records
//! themselves (`records::by_ids`). A cursor is a keyset over the whole
//! order, group included, and remembers a fingerprint of what it was made
//! for, so paging never uses OFFSET, never reads the whole collection, and
//! a cursor made for other filters is refused. Group counts are one
//! GROUP BY over the same filters.

use std::collections::{HashMap, HashSet};

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::{Acquire, FromRow, PgConnection, Postgres, QueryBuilder};
use uuid::Uuid;

use super::{
    definition::{Direction, Measure, MeasureOp, SortBy, ViewConfig},
    filter::Filter,
    source::RecordSource,
};
use crate::{
    error::AppError,
    fields::{self, DateBucket, FieldClause, FieldDefinition, FieldOp, FieldType, GroupSql},
};

pub const DEFAULT_LIMIT: i64 = 50;
pub const MAX_LIMIT: i64 = 200;
/// Words one search takes; each must match.
pub const MAX_SEARCH_WORDS: usize = 8;
pub const MAX_SEARCH_CHARACTERS: usize = 200;
/// Records one query names by number or ID.
pub const MAX_NAMED_RECORDS: usize = 100;
/// Room for the longest cursor a query can make: a person grouping and three
/// text sorts, each cut to `fields::SORT_PREFIX_CHARACTERS`, at the most
/// bytes a character can take (see the test `the_longest_cursor_fits`).
const MAX_CURSOR_LENGTH: usize = 8_192;

/// Which records a query sees.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Archived {
    /// Only records that aren't archived.
    #[default]
    Exclude,
    Include,
    Only,
}

impl Archived {
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "" | "exclude" | "false" | "no" => Some(Self::Exclude),
            "include" | "all" | "true" | "yes" => Some(Self::Include),
            "only" => Some(Self::Only),
            _ => None,
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Exclude => "exclude",
            Self::Include => "include",
            Self::Only => "only",
        }
    }
}

/// One sort key, its field filled in for a field sort.
#[derive(Clone, Debug, PartialEq)]
pub struct Sort {
    pub by: SortBy,
    pub desc: bool,
    pub field: Option<FieldDefinition>,
}

/// What to find, already checked against the collection's fields.
#[derive(Clone, Debug)]
pub struct Spec {
    /// Field filters with stored values ("me" already the reader).
    pub filter: Filter,
    /// Words that must each appear in the title, a text or web address
    /// value or a chosen option's name, or be the record's number.
    pub words: Vec<String>,
    pub sorts: Vec<Sort>,
    /// A field whose type can group.
    pub group: Option<FieldDefinition>,
    /// How a date `group` puts records together.
    pub bucket: DateBucket,
    pub archived: Archived,
    /// Only these records.
    pub only: Option<Vec<Uuid>>,
    /// Only records in this group of `group` (a key `group_counts` gives,
    /// such as an option's ID or "none"): one column of a board.
    pub in_group: Option<String>,
    /// Who reads: "me" in filters is them, and the source's access filter
    /// is theirs.
    pub reader: Uuid,
    /// The day `within` filters read from.
    pub today: NaiveDate,
    /// What each group adds up beside its count (a chart's measure): an
    /// aggregate and the number it reads. None counts records only.
    pub measure: Option<(MeasureOp, String)>,
    /// The fields filters, sorts and groups name, for where each value is
    /// read (`FieldDefinition::accessor`).
    definitions: Vec<FieldDefinition>,
    /// The collection's text, web address and choice fields, for `words`.
    search_fields: SearchFields,
}

impl Default for Spec {
    fn default() -> Self {
        Self {
            filter: Filter::default(),
            words: Vec::new(),
            sorts: Vec::new(),
            group: None,
            bucket: DateBucket::default(),
            archived: Archived::default(),
            only: None,
            in_group: None,
            reader: Uuid::nil(),
            today: fields::today(),
            measure: None,
            definitions: Vec::new(),
            search_fields: SearchFields::default(),
        }
    }
}

#[derive(Clone, Debug, Default)]
struct SearchFields {
    text: Vec<String>,
    /// The stored choice fields' IDs, read in `record.field_values`.
    choices: Vec<String>,
    /// Every choice field's options: (field, option ID, lowercased name).
    options: Vec<(Uuid, String, String)>,
    /// Choice fields a source reads elsewhere (a task's status, priority,
    /// labels...), matched through their accessor.
    accessed: Vec<Uuid>,
}

impl Spec {
    /// A spec from a view's settings (or one a screen is trying out),
    /// checked with `views::check` first. "me" in a person filter becomes
    /// `reader`; a field archived since is left out.
    pub fn from_config(config: &ViewConfig, definitions: &[FieldDefinition], reader: Uuid) -> Self {
        let config = config.active(definitions);
        let mut filter = config.filters.clone();
        fields::resolve_me_in(filter.clauses_mut(), definitions, reader);
        let sorts = config
            .sort
            .iter()
            .filter_map(|rule| {
                let by = SortBy::parse(&rule.field)?;
                let field = match by {
                    SortBy::Field(id) => Some(definitions.iter().find(|field| field.id == id)?),
                    _ => None,
                };
                Some(Sort {
                    by,
                    desc: rule.direction == Direction::Desc,
                    field: field.cloned(),
                })
            })
            .collect();
        let group = config.group_by.and_then(|id| {
            definitions
                .iter()
                .find(|field| field.id == id && field.can_group())
                .cloned()
        });
        Self {
            filter,
            sorts,
            group,
            bucket: config.group_bucket.unwrap_or_default(),
            reader,
            definitions: definitions.to_vec(),
            ..Self::default()
        }
        .searching(
            config
                .search
                .as_deref()
                .and_then(search_words)
                .unwrap_or_default(),
            definitions,
        )
        .measuring(config.chart.map(|chart| chart.measure).unwrap_or_default())
    }

    /// Sets what each group adds up (T1.31): a count reads nothing; a sum,
    /// average, least or most reads a number field (checked by
    /// `views::check`; a field that isn't one counts instead).
    pub fn measuring(mut self, measure: Measure) -> Self {
        self.measure = match (measure.op, measure.field) {
            (MeasureOp::Count, _) | (_, None) => None,
            (op, Some(id)) => self
                .definition(id)
                .filter(|field| !field.archived)
                .and_then(|field| fields::number_sql(field, "record.field_values"))
                .map(|number| (op, number)),
        };
        self
    }

    /// Narrows what it finds by more clauses, such as a calendar's range.
    pub fn narrow(&mut self, clauses: Vec<FieldClause>) {
        self.filter = std::mem::take(&mut self.filter).and(clauses);
    }

    /// Narrows to records that also meet `more`.
    pub fn narrow_to(&mut self, more: Filter) {
        self.filter = match std::mem::take(&mut self.filter) {
            Filter::And(mut items) => {
                items.push(more);
                Filter::And(items)
            }
            other => Filter::And(vec![other, more]),
        };
    }

    fn definition(&self, id: Uuid) -> Option<&FieldDefinition> {
        self.definitions.iter().find(|field| field.id == id)
    }

    /// Adds words to search for (to the view's own), read against
    /// `definitions`. A record holds every word.
    pub fn searching(mut self, words: Vec<String>, definitions: &[FieldDefinition]) -> Self {
        let active = definitions.iter().filter(|field| !field.archived);
        let mut search = SearchFields::default();
        for field in active {
            match field.field_type {
                FieldType::Text
                | FieldType::LongText
                | FieldType::Url
                | FieldType::Email
                | FieldType::Phone => search.text.push(field.id.to_string()),
                FieldType::SingleChoice | FieldType::MultipleChoice | FieldType::Status => {
                    if field.accessor == fields::Accessor::Stored {
                        search.choices.push(field.id.to_string());
                    } else {
                        search.accessed.push(field.id);
                    }
                    for option in &field.config.options {
                        search.options.push((
                            field.id,
                            option.id.to_string(),
                            option.name.to_lowercase(),
                        ));
                    }
                }
                _ => {}
            }
        }
        for word in words {
            if !self
                .words
                .iter()
                .any(|kept| kept.to_lowercase() == word.to_lowercase())
            {
                self.words.push(word);
            }
        }
        self.search_fields = search;
        if self.definitions.is_empty() {
            self.definitions = definitions.to_vec();
        }
        self
    }

    fn group_sql(&self, source: &dyn RecordSource) -> Option<GroupSql> {
        let field = self.group.as_ref()?;
        source.group_sql(field).or_else(|| {
            fields::group_sql(
                field,
                "record.field_values",
                "record.project_id",
                self.bucket,
            )
        })
    }

    fn keys(&self, source: &dyn RecordSource) -> Vec<Key> {
        let mut keys = self
            .group_sql(source)
            .map(|group| {
                group
                    .order
                    .into_iter()
                    .map(|key| Key {
                        expr: key.expr,
                        ty: key.ty,
                        desc: false,
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let sorts = if self.sorts.is_empty() {
            vec![Sort {
                by: SortBy::Number,
                desc: false,
                field: None,
            }]
        } else {
            self.sorts.clone()
        };
        for sort in &sorts {
            match (sort.by, &sort.field) {
                (SortBy::Title, _) => keys.push(Key::new(
                    &format!(
                        "left(lower(record.title), {})",
                        fields::SORT_PREFIX_CHARACTERS
                    ),
                    "text",
                    sort.desc,
                )),
                (SortBy::Number, _) => keys.push(Key::new("record.number", "bigint", sort.desc)),
                (SortBy::Rank, _) => keys.extend(
                    source
                        .extra_sort(&by_key(SortBy::Rank))
                        .unwrap_or_default()
                        .into_iter()
                        .map(|key| Key {
                            expr: key.expr,
                            ty: key.ty,
                            desc: sort.desc && key.follows_direction,
                        }),
                ),
                (SortBy::Updated, _) => {
                    keys.push(Key::new(source.updated_at(), "timestamptz", sort.desc));
                }
                (SortBy::Field(_), Some(field)) => {
                    keys.extend(
                        fields::sort_keys(field, "record.field_values", "record.project_id")
                            .into_iter()
                            .map(|key| Key {
                                expr: key.expr,
                                ty: key.ty,
                                desc: sort.desc && key.follows_direction,
                            }),
                    );
                }
                (SortBy::Field(_), None) => {}
            }
        }
        keys.push(Key::new("record.id", "uuid", false));
        keys
    }

    /// Changes whenever anything that decides the rows or their order does.
    fn fingerprint(&self, source: &dyn RecordSource) -> String {
        let mut hasher = Sha256::new();
        hasher.update(source.identity());
        hasher.update(serde_json::to_string(&self.filter).unwrap_or_default());
        if self
            .filter
            .clauses()
            .iter()
            .any(|clause| clause.op == FieldOp::Within)
        {
            // "this week" is another set of records next week.
            hasher.update(self.today.to_string());
        }
        hasher.update(format!("{:?}", self.words));
        for sort in &self.sorts {
            hasher.update(format!("{}:{}", sort.by.key(), sort.desc));
            if let Some(field) = &sort.field {
                hasher.update(format!("{:?}", field.config));
            }
        }
        if let Some(group) = &self.group {
            hasher.update(group.id.as_bytes());
            hasher.update(format!("{:?}", group.config));
            hasher.update(self.bucket.as_str());
        }
        hasher.update(self.archived.as_str());
        if let Some(key) = &self.in_group {
            hasher.update(b"in-group:");
            hasher.update(key.as_bytes());
        }
        if let Some(only) = &self.only {
            for id in only {
                hasher.update(id.as_bytes());
            }
        }
        hex::encode(&hasher.finalize()[..12])
    }

    /// The FROM clause: the source's records, and the group's join when
    /// grouped (each record joins at most one row of it).
    fn tables(&self, source: &dyn RecordSource) -> String {
        match self.group_sql(source) {
            Some(group) => format!("{} {}", source.tables(), group.join),
            None => source.tables(),
        }
    }

    fn push_where(&self, builder: &mut QueryBuilder<'_, Postgres>, source: &dyn RecordSource) {
        source.scope(builder);
        source.access(builder, self.reader);
        builder.push(match self.archived {
            Archived::Exclude => " AND record.archived_at IS NULL",
            Archived::Include => "",
            Archived::Only => " AND record.archived_at IS NOT NULL",
        });
        if let Some(only) = &self.only {
            builder.push(" AND record.id = ANY(");
            builder.push_bind(only.clone());
            builder.push(")");
        }
        let today = self.today;
        self.filter.push_sql(builder, &mut |builder, clause| {
            fields::push_condition(
                builder,
                "record.field_values",
                self.definition(clause.field),
                clause,
                today,
            );
        });
        if let (Some(key), Some(group)) = (&self.in_group, self.group_sql(source)) {
            builder.push(format!(" AND ({}) = ", group.key));
            builder.push_bind(key.clone());
        }
        for word in &self.words {
            let escaped = word
                .replace('\\', "\\\\")
                .replace('%', "\\%")
                .replace('_', "\\_");
            let pattern = format!("%{escaped}%");
            builder.push(" AND (record.title ILIKE ");
            builder.push_bind(pattern.clone());
            for text in source.searched_text() {
                builder.push(format!(" OR {text} ILIKE "));
                builder.push_bind(pattern.clone());
            }
            if !self.search_fields.text.is_empty() {
                builder.push(
                    " OR EXISTS (SELECT 1 FROM jsonb_each_text(record.field_values) \
                     AS search_value(key, value) WHERE search_value.key = ANY(",
                );
                builder.push_bind(self.search_fields.text.clone());
                builder.push(") AND search_value.value ILIKE ");
                builder.push_bind(pattern);
                builder.push(")");
            }
            let lower = word.to_lowercase();
            let named = |field: Uuid| {
                self.search_fields
                    .options
                    .iter()
                    .filter(|(of, _, name)| *of == field && name.contains(&lower))
                    .map(|(_, id, _)| id.clone())
                    .collect::<Vec<_>>()
            };
            let options = self
                .search_fields
                .options
                .iter()
                .filter(|(field, _, name)| {
                    !self.search_fields.accessed.contains(field) && name.contains(&lower)
                })
                .map(|(_, id, _)| id.clone())
                .collect::<Vec<_>>();
            // A choice the source reads elsewhere matches as a filter on
            // it would: through the field's accessor.
            for field in &self.search_fields.accessed {
                let values = named(*field);
                if values.is_empty() {
                    continue;
                }
                builder.push(" OR (");
                fields::push_condition(
                    builder,
                    "record.field_values",
                    self.definition(*field),
                    &FieldClause {
                        field: *field,
                        op: FieldOp::Is,
                        values,
                    },
                    today,
                );
                builder.push(")");
            }
            if !options.is_empty() {
                // A single choice stores the option's ID, a multiple choice
                // a list of them; `?|` reads both.
                builder.push(
                    " OR EXISTS (SELECT 1 FROM jsonb_each(record.field_values) \
                     AS search_choice(key, value) WHERE search_choice.key = ANY(",
                );
                builder.push_bind(self.search_fields.choices.clone());
                builder.push(") AND search_choice.value ?| ");
                builder.push_bind(options);
                builder.push("::text[])");
            }
            // "42", "#42" or a key such as "AW-42" (the project's own key).
            let digits = word.trim_start_matches('#');
            let (key, digits) = match digits.rsplit_once('-') {
                Some((key, number)) if !key.is_empty() => (Some(key), number),
                _ => (None, digits),
            };
            if let Some(number) = digits
                .parse::<i64>()
                .ok()
                .filter(|number| *number > 0 && digits.chars().all(|c| c.is_ascii_digit()))
            {
                builder.push(" OR (record.number = ");
                builder.push_bind(number);
                if let Some(key) = key {
                    builder.push(
                        " AND EXISTS (SELECT 1 FROM projects search_project \
                         WHERE search_project.id = record.project_id \
                           AND lower(search_project.project_key) = ",
                    );
                    builder.push_bind(key.to_lowercase());
                    builder.push(")");
                }
                builder.push(")");
            }
            builder.push(")");
        }
    }
}

/// The words of a search, at most `MAX_SEARCH_WORDS`. None when the search
/// is too long.
pub fn search_words(value: &str) -> Option<Vec<String>> {
    if value.chars().count() > MAX_SEARCH_CHARACTERS || value.chars().any(char::is_control) {
        return None;
    }
    let mut seen = HashSet::new();
    let words = value
        .split_whitespace()
        .filter(|word| seen.insert(word.to_lowercase()))
        .map(str::to_owned)
        .collect::<Vec<_>>();
    (words.len() <= MAX_SEARCH_WORDS).then_some(words)
}

/// The longest group key a query takes: an option's or person's ID, or
/// "none" or "true".
pub const MAX_GROUP_KEY_LENGTH: usize = 64;

/// The days of a calendar's range at most: six weeks and a bit.
pub const MAX_RANGE_DAYS: i64 = 62;

/// The filters for records whose `field` (an active date field) is from
/// `from` up to, not including, `to`, both YYYY-MM-DD.
pub fn date_range(
    definitions: &[FieldDefinition],
    field: Uuid,
    from: &str,
    to: &str,
) -> Result<Vec<FieldClause>, String> {
    let Some(definition) = definitions
        .iter()
        .find(|definition| definition.id == field && !definition.archived)
    else {
        return Err("The date field names a field this collection doesn't have.".to_owned());
    };
    if definition.field_type != FieldType::Date {
        return Err(format!("\"{}\" isn't a date field.", definition.name));
    }
    let parse = |value: &str| NaiveDate::parse_from_str(value.trim(), "%Y-%m-%d").ok();
    let (Some(start), Some(end)) = (parse(from), parse(to)) else {
        return Err("from and to are dates, YYYY-MM-DD.".to_owned());
    };
    let days = (end - start).num_days();
    if !(1..=MAX_RANGE_DAYS).contains(&days) {
        return Err(format!(
            "A date range runs forward, at most {MAX_RANGE_DAYS} days."
        ));
    }
    Ok(vec![
        FieldClause {
            field,
            op: FieldOp::Gte,
            values: vec![start.format("%Y-%m-%d").to_string()],
        },
        FieldClause {
            field,
            op: FieldOp::Lt,
            values: vec![end.format("%Y-%m-%d").to_string()],
        },
    ])
}

/// The days of a timeline's range at most: a year and a bit.
pub const MAX_SPAN_DAYS: i64 = 400;

/// The filter for records whose bar, from `start` to `end` (both active
/// date fields; no end date is a one-day bar), touches the days from
/// `from` up to, not including, `to`: it starts before `to` and ends on or
/// after `from`. A record without a start date has no bar.
pub fn span_range(
    definitions: &[FieldDefinition],
    start: Uuid,
    end: Uuid,
    from: &str,
    to: &str,
) -> Result<Filter, String> {
    for field in [start, end] {
        let Some(definition) = definitions
            .iter()
            .find(|definition| definition.id == field && !definition.archived)
        else {
            return Err("The date field names a field this collection doesn't have.".to_owned());
        };
        if definition.field_type != FieldType::Date {
            return Err(format!("\"{}\" isn't a date field.", definition.name));
        }
    }
    if start == end {
        return Err("A timeline's bars start and end on two different date fields.".to_owned());
    }
    let parse = |value: &str| NaiveDate::parse_from_str(value.trim(), "%Y-%m-%d").ok();
    let (Some(first), Some(last)) = (parse(from), parse(to)) else {
        return Err("from and to are dates, YYYY-MM-DD.".to_owned());
    };
    let days = (last - first).num_days();
    if !(1..=MAX_SPAN_DAYS).contains(&days) {
        return Err(format!(
            "A timeline's range runs forward, at most {MAX_SPAN_DAYS} days."
        ));
    }
    let (first, last) = (
        first.format("%Y-%m-%d").to_string(),
        last.format("%Y-%m-%d").to_string(),
    );
    let clause = |field, op, values: Vec<String>| Filter::Clause(FieldClause { field, op, values });
    Ok(Filter::And(vec![
        clause(start, FieldOp::Lt, vec![last]),
        Filter::Or(vec![
            clause(end, FieldOp::Gte, vec![first.clone()]),
            Filter::And(vec![
                clause(end, FieldOp::Empty, Vec::new()),
                clause(start, FieldOp::Gte, vec![first]),
            ]),
        ]),
    ]))
}

fn by_key(by: SortBy) -> String {
    by.key()
}

/// One sort key: a non-null SQL expression, the type its cursor value is
/// cast back to, and the direction.
#[derive(Clone, Debug)]
struct Key {
    expr: String,
    ty: &'static str,
    desc: bool,
}

impl Key {
    fn new(expr: &str, ty: &'static str, desc: bool) -> Self {
        Self {
            expr: expr.to_owned(),
            ty,
            desc,
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct CursorBody {
    f: String,
    k: Vec<String>,
}

fn encode_cursor(fingerprint: String, keys: Vec<String>) -> Result<String, AppError> {
    let body = serde_json::to_vec(&CursorBody {
        f: fingerprint,
        k: keys,
    })
    .map_err(|_| AppError::Internal("encode record cursor"))?;
    Ok(URL_SAFE_NO_PAD.encode(body))
}

/// The cursor's keys, or None when it isn't one made for this query (the
/// caller starts over).
fn decode_cursor(value: &str, fingerprint: &str, key_count: usize) -> Option<Vec<String>> {
    if value.len() > MAX_CURSOR_LENGTH {
        return None;
    }
    let body: CursorBody = URL_SAFE_NO_PAD
        .decode(value)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())?;
    (body.f == fingerprint && body.k.len() == key_count).then_some(body.k)
}

/// Rows strictly after `after` in the order of `keys`: the lexicographic
/// comparison spelt out, since the directions can differ.
fn push_after(builder: &mut QueryBuilder<'_, Postgres>, keys: &[Key], after: Vec<String>) {
    builder.push(" AND (");
    for index in 0..keys.len() {
        if index > 0 {
            builder.push(" OR ");
        }
        builder.push("(");
        for (equal, value) in keys.iter().zip(&after).take(index) {
            builder.push(format!("({}) = CAST(", equal.expr));
            builder.push_bind(value.clone());
            builder.push(format!(" AS {}) AND ", equal.ty));
        }
        let key = &keys[index];
        builder.push(format!(
            "({}) {} CAST(",
            key.expr,
            if key.desc { "<" } else { ">" }
        ));
        builder.push_bind(after[index].clone());
        builder.push(format!(" AS {}))", key.ty));
    }
    builder.push(")");
}

/// The group a record is in.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GroupRef {
    pub key: String,
    pub label: String,
}

#[derive(Debug, FromRow)]
struct PageRow {
    id: Uuid,
    group_key: Option<String>,
    group_label: Option<String>,
    keys: Vec<String>,
}

/// One page of record IDs in order, each with its group when grouped.
#[derive(Clone, Debug, Default)]
pub struct Page {
    pub rows: Vec<(Uuid, Option<GroupRef>)>,
    pub next_cursor: Option<String>,
}

/// Refused cursors, for the caller's message.
pub const CURSOR_MESSAGE: &str = "That cursor was made for another query. Start again without it.";

/// One page of the records `spec` finds. Err(()) when the cursor isn't one
/// made for this query.
pub async fn page(
    connection: &mut PgConnection,
    source: &dyn RecordSource,
    spec: &Spec,
    cursor: Option<&str>,
    limit: i64,
) -> Result<Result<Page, ()>, AppError> {
    let limit = limit.clamp(1, MAX_LIMIT);
    let keys = spec.keys(source);
    let fingerprint = spec.fingerprint(source);
    let after = match cursor {
        Some(value) => match decode_cursor(value, &fingerprint, keys.len()) {
            Some(after) => Some(after),
            None => return Ok(Err(())),
        },
        None => None,
    };
    let group = spec.group_sql(source);
    let mut builder = QueryBuilder::<Postgres>::new(format!(
        "SELECT {} FROM {}",
        page_columns(group.as_ref(), &keys),
        spec.tables(source),
    ));
    spec.push_where(&mut builder, source);
    if let Some(after) = after {
        push_after(&mut builder, &keys, after);
    }
    builder.push(format!(" ORDER BY {}", page_order(&keys)));
    builder.push(" LIMIT ");
    builder.push_bind(limit + 1);
    let mut transaction = without_jit(connection).await?;
    let rows = builder
        .build_query_as::<PageRow>()
        .fetch_all(&mut *transaction)
        .await?;
    transaction.commit().await?;
    Ok(Ok(finish_page(rows, limit, fingerprint)?))
}

fn page_columns(group: Option<&GroupSql>, keys: &[Key]) -> String {
    let (group_key, group_label) = match group {
        Some(group) => (group.key.as_str(), group.label.as_str()),
        None => ("NULL::text", "NULL::text"),
    };
    let key_array = keys
        .iter()
        .map(|key| format!("({})::text", key.expr))
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "record.id, {group_key} AS group_key, {group_label} AS group_label, \
         ARRAY[{key_array}] AS keys"
    )
}

fn page_order(keys: &[Key]) -> String {
    keys.iter()
        .map(|key| format!("{} {}", key.expr, if key.desc { "DESC" } else { "ASC" }))
        .collect::<Vec<_>>()
        .join(", ")
}

fn finish_page(mut rows: Vec<PageRow>, limit: i64, fingerprint: String) -> Result<Page, AppError> {
    let has_more = rows.len() > limit as usize;
    rows.truncate(limit as usize);
    let next_cursor = match (has_more, rows.last()) {
        (true, Some(last)) => Some(encode_cursor(fingerprint, last.keys.clone())?),
        _ => None,
    };
    Ok(Page {
        rows: rows
            .into_iter()
            .map(|row| {
                let group = row
                    .group_key
                    .zip(row.group_label)
                    .map(|(key, label)| GroupRef { key, label });
                (row.id, group)
            })
            .collect(),
        next_cursor,
    })
}

#[derive(FromRow)]
struct BoardRow {
    #[sqlx(flatten)]
    row: PageRow,
    total: i64,
    label: String,
    color: Option<String>,
}

/// A board needs the first page of each group and its total. Use a single
/// window over the same scoped, filtered records as a list. The full frame
/// counts even the cards beyond the cursor, but only the first limit + 1
/// IDs per group cross the database boundary.
pub(crate) async fn first_group_pages(
    connection: &mut PgConnection,
    source: &dyn RecordSource,
    spec: &Spec,
    limit: i64,
) -> Result<(Vec<GroupCount>, HashMap<String, Page>), AppError> {
    let group = spec
        .group_sql(source)
        .ok_or(AppError::Internal("board grouping"))?;
    let limit = limit.clamp(1, MAX_LIMIT);
    let keys = spec.keys(source);
    let mut builder = QueryBuilder::<Postgres>::new(format!(
        "SELECT id, group_key, group_label, keys, total, label, color FROM (SELECT {}, \
         row_number() OVER members AS position_in_group, count(*) OVER members AS total, \
         min({}) OVER members AS label, min({}) OVER members AS color FROM {}",
        page_columns(Some(&group), &keys),
        group.label,
        group.color,
        spec.tables(source)
    ));
    spec.push_where(&mut builder, source);
    builder.push(format!(
        " WINDOW members AS (PARTITION BY {} ORDER BY {} \
          ROWS BETWEEN UNBOUNDED PRECEDING AND UNBOUNDED FOLLOWING) \
          ) ranked WHERE position_in_group <= ",
        group.key,
        page_order(&keys)
    ));
    builder.push_bind(limit + 1);
    builder.push(" ORDER BY group_key, position_in_group");
    let mut transaction = without_jit(connection).await?;
    let rows = builder
        .build_query_as::<BoardRow>()
        .fetch_all(&mut *transaction)
        .await?;
    transaction.commit().await?;

    let mut counts = Vec::new();
    let mut grouped = HashMap::<String, Vec<PageRow>>::new();
    for BoardRow {
        row,
        total,
        label,
        color,
    } in rows
    {
        let key = row
            .group_key
            .clone()
            .ok_or(AppError::Internal("board group key"))?;
        grouped
            .entry(key.clone())
            .or_insert_with(|| {
                counts.push(GroupCount {
                    key,
                    label,
                    color,
                    count: total,
                    value: None,
                });
                Vec::new()
            })
            .push(row);
    }
    let mut column = spec.clone();
    let mut pages = HashMap::with_capacity(grouped.len());
    for (key, rows) in grouped {
        // The next page is read through the ordinary single-column filter.
        column.in_group = Some(key.clone());
        pages.insert(key, finish_page(rows, limit, column.fingerprint(source))?);
    }
    Ok((counts, pages))
}

/// A transaction (a savepoint, inside one) for a list query, with JIT
/// compilation off. A list sorted or grouped by a value looked up per
/// record (whether a task is blocked, its labels) is estimated dear enough
/// to be compiled, which took two seconds for a query that runs in
/// milliseconds. `SET LOCAL`, so it ends with the transaction and is safe
/// behind a pooler (AGENTS.md rule 14).
async fn without_jit(
    connection: &mut PgConnection,
) -> Result<sqlx::Transaction<'_, Postgres>, AppError> {
    let mut transaction = connection.begin().await?;
    sqlx::query("SET LOCAL jit = off")
        .execute(&mut *transaction)
        .await?;
    Ok(transaction)
}

/// The plan PostgreSQL makes for the first page `spec` finds, as
/// `EXPLAIN (FORMAT JSON)` gives it: for the guard that lists over large
/// sources stay on index paths (T1.7, `t1_views_at_scale`).
pub async fn explain_first_page(
    executor: impl sqlx::PgExecutor<'_>,
    source: &dyn RecordSource,
    spec: &Spec,
    limit: i64,
) -> Result<serde_json::Value, AppError> {
    let keys = spec.keys(source);
    let mut builder = QueryBuilder::<Postgres>::new(format!(
        "EXPLAIN (FORMAT JSON) SELECT record.id FROM {}",
        spec.tables(source)
    ));
    spec.push_where(&mut builder, source);
    builder.push(" ORDER BY ");
    for (index, key) in keys.iter().enumerate() {
        if index > 0 {
            builder.push(", ");
        }
        builder.push(format!(
            "{} {}",
            key.expr,
            if key.desc { "DESC" } else { "ASC" }
        ));
    }
    builder.push(" LIMIT ");
    builder.push_bind(limit.clamp(1, MAX_LIMIT) + 1);
    Ok(builder
        .build_query_scalar::<serde_json::Value>()
        .fetch_one(executor)
        .await?)
}

/// How many records `spec` finds, across every page.
pub async fn total(
    connection: &mut PgConnection,
    source: &dyn RecordSource,
    spec: &Spec,
) -> Result<i64, AppError> {
    // A record can be in more than one group (a task's labels): it counts
    // once.
    let count = if spec.group.is_some() {
        "count(DISTINCT record.id)"
    } else {
        "count(*)"
    };
    let mut builder =
        QueryBuilder::<Postgres>::new(format!("SELECT {count} FROM {}", spec.tables(source)));
    spec.push_where(&mut builder, source);
    let mut transaction = without_jit(connection).await?;
    let total = builder
        .build_query_scalar::<i64>()
        .fetch_one(&mut *transaction)
        .await?;
    transaction.commit().await?;
    Ok(total)
}

/// The spec's measure over every record it finds, each once (a chart's
/// single number); none when it only counts or no record has a value.
pub async fn measure_total(
    connection: &mut PgConnection,
    source: &dyn RecordSource,
    spec: &Spec,
) -> Result<Option<f64>, AppError> {
    let Some((op, number)) = &spec.measure else {
        return Ok(None);
    };
    // Grouped by a many-valued field, a record is a row in each of its
    // groups: it is read once.
    let mut builder = QueryBuilder::<Postgres>::new(format!(
        "SELECT ({op}(measured.value))::double precision FROM \
         (SELECT DISTINCT ON (record.id) {number} AS value FROM {from}",
        op = op.sql(),
        from = spec.tables(source),
    ));
    spec.push_where(&mut builder, source);
    builder.push(") measured");
    let mut transaction = without_jit(connection).await?;
    let value = builder
        .build_query_scalar::<Option<f64>>()
        .fetch_one(&mut *transaction)
        .await?;
    transaction.commit().await?;
    Ok(value)
}

/// A group with records under the filters, and how many.
#[derive(Clone, Debug, FromRow, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GroupCount {
    pub key: String,
    pub label: String,
    pub count: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// The spec's measure over the group's records (none when it only
    /// counts, or no record has a value).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<f64>,
}

/// Every group with records under `spec`'s filters, in the list's order.
/// Empty when it doesn't group.
pub async fn group_counts(
    connection: &mut PgConnection,
    source: &dyn RecordSource,
    spec: &Spec,
) -> Result<Vec<GroupCount>, AppError> {
    let Some(group) = spec.group_sql(source) else {
        return Ok(Vec::new());
    };
    let order = group
        .order
        .iter()
        .map(|key| format!("min({})", key.expr))
        .collect::<Vec<_>>()
        .join(", ");
    let value = match &spec.measure {
        Some((op, number)) => format!("({}({number}))::double precision", op.sql()),
        None => "NULL::double precision".to_owned(),
    };
    let mut builder = QueryBuilder::<Postgres>::new(format!(
        "SELECT {key} AS key, min({label}) AS label, count(*) AS count, min({color}) AS color, \
         {value} AS value FROM {from}",
        from = spec.tables(source),
        key = group.key,
        label = group.label,
        color = group.color,
    ));
    spec.push_where(&mut builder, source);
    builder.push(format!(
        " GROUP BY {} ORDER BY {order}, {}",
        group.key, group.key
    ));
    let mut transaction = without_jit(connection).await?;
    let groups = builder
        .build_query_as::<GroupCount>()
        .fetch_all(&mut *transaction)
        .await?;
    transaction.commit().await?;
    Ok(groups)
}

#[cfg(test)]
mod tests {
    use uuid::Uuid;

    use super::{Archived, MAX_CURSOR_LENGTH, Spec, decode_cursor, encode_cursor, search_words};
    use crate::{
        fields::{FieldConfig, FieldDefinition, FieldType, SORT_PREFIX_CHARACTERS},
        views::{
            definition::{Direction, SortRule, ViewConfig},
            source::CollectionSource,
        },
    };

    const SOURCE: CollectionSource = CollectionSource {
        project_id: Uuid::nil(),
        collection_id: Uuid::from_u128(1),
    };

    fn field(name: &str, field_type: FieldType) -> FieldDefinition {
        FieldDefinition {
            id: Uuid::now_v7(),
            name: name.to_owned(),
            description: String::new(),
            field_type,
            config: FieldConfig::default(),
            position: 0,
            archived: false,
            version: 1,
            accessor: crate::fields::Accessor::Stored,
        }
    }

    /// The most keys a query can sort by, each at its longest: text cut to
    /// SORT_PREFIX_CHARACTERS of the character JSON spends most bytes on, and
    /// anything else (numbers, times, IDs) at 40 characters. Its cursor
    /// still reads back, so paging never stops on a record with long values.
    #[test]
    fn the_longest_cursor_fits() {
        let owner = field("Owner", FieldType::Person);
        let texts = ["Notes", "Steps", "Link"].map(|name| field(name, FieldType::Text));
        let mut definitions = vec![owner.clone()];
        definitions.extend(texts.iter().cloned());
        let config = ViewConfig {
            sort: texts
                .iter()
                .map(|text| SortRule {
                    field: text.id.to_string(),
                    direction: Direction::Asc,
                })
                .collect(),
            group_by: Some(owner.id),
            ..ViewConfig::default()
        };
        let spec = Spec::from_config(&config, &definitions, Uuid::now_v7());
        let keys = spec.keys(&SOURCE);
        // The person group's three, two for each text sort, then the ID.
        assert_eq!(keys.len(), 10);
        let longest = keys
            .iter()
            .map(|key| {
                if key.ty == "text" {
                    "\u{1}".repeat(SORT_PREFIX_CHARACTERS)
                } else {
                    "9".repeat(40)
                }
            })
            .collect::<Vec<_>>();
        let fingerprint = spec.fingerprint(&SOURCE);
        let cursor = encode_cursor(fingerprint.clone(), longest.clone()).expect("cursor");
        assert!(
            cursor.len() <= MAX_CURSOR_LENGTH,
            "{} characters",
            cursor.len()
        );
        assert_eq!(
            decode_cursor(&cursor, &fingerprint, keys.len()),
            Some(longest)
        );
        // A title sort is cut the same way.
        let by_title = Spec::from_config(
            &ViewConfig {
                sort: vec![SortRule {
                    field: "title".to_owned(),
                    direction: Direction::Desc,
                }],
                ..ViewConfig::default()
            },
            &definitions,
            Uuid::now_v7(),
        );
        assert!(
            by_title.keys(&SOURCE)[0]
                .expr
                .contains(&format!(", {SORT_PREFIX_CHARACTERS})")),
            "{:?}",
            by_title.keys(&SOURCE)
        );
    }

    #[test]
    fn searches_are_a_few_words() {
        assert_eq!(
            search_words("  crash  level ").expect("two words"),
            vec!["crash".to_owned(), "level".to_owned()]
        );
        assert_eq!(
            search_words("a A a").expect("one word"),
            vec!["a".to_owned()]
        );
        let nine = (1..=9).map(|n| format!("w{n}")).collect::<Vec<_>>();
        assert!(search_words(&nine.join(" ")).is_none());
        assert_eq!(
            search_words(&nine[..8].join(" "))
                .expect("eight words")
                .len(),
            8
        );
        assert!(search_words(&"x".repeat(201)).is_none());
    }

    #[test]
    fn a_cursor_only_reads_back_for_its_own_query() {
        let field = FieldDefinition {
            id: Uuid::now_v7(),
            name: "Score".to_owned(),
            description: String::new(),
            field_type: FieldType::Number,
            config: FieldConfig::default(),
            position: 0,
            archived: false,
            version: 1,
            accessor: crate::fields::Accessor::Stored,
        };
        let definitions = vec![field.clone()];
        let config = ViewConfig {
            sort: vec![SortRule {
                field: field.id.to_string(),
                direction: Direction::Desc,
            }],
            ..ViewConfig::default()
        };
        let spec = Spec::from_config(&config, &definitions, Uuid::now_v7());
        // A field sort: records without a value last, the value, then ID.
        assert_eq!(spec.keys(&SOURCE).len(), 3);
        let fingerprint = spec.fingerprint(&SOURCE);
        let cursor = encode_cursor(
            fingerprint.clone(),
            vec!["0".into(), "3".into(), "x".into()],
        )
        .expect("cursor");
        assert!(decode_cursor(&cursor, &fingerprint, 3).is_some());
        let archived = Spec {
            archived: Archived::Include,
            ..spec.clone()
        };
        assert_ne!(archived.fingerprint(&SOURCE), fingerprint);
        let other = CollectionSource {
            project_id: SOURCE.project_id,
            collection_id: Uuid::now_v7(),
        };
        assert_ne!(spec.fingerprint(&other), fingerprint);
        assert!(decode_cursor(&cursor, &fingerprint, 2).is_none());
        assert!(decode_cursor("not a cursor", &fingerprint, 3).is_none());
    }
}
