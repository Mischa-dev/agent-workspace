//! Summaries of a block of a sheet (AWD-340): its rows grouped by one
//! column, and across a second when one is named, with a count, sum,
//! average, least or most of a third in each group. It is what a pivot
//! table shows. A chart keeps the summary's definition beside its source
//! and works the figures out when it is read, so the summary always shows
//! the cells as they are; nothing is written to the sheet.

use std::cmp::Ordering;

use rmcp::schemars::{self, JsonSchema};
use serde::{Deserialize, Serialize};
use serde_json::{Value as Json, json};

use super::{address, engine::Value, text_of};

/// The most groups down a summary, and across it.
pub const MAX_GROUPS: usize = 200;
pub const MAX_ACROSS: usize = 24;

/// What a summary works out for each group.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, JsonSchema, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SummaryMeasure {
    /// Adds the value column up.
    #[default]
    Sum,
    /// Counts the rows (the filled cells of the value column, when one is
    /// named).
    Count,
    Average,
    Min,
    Max,
}

impl SummaryMeasure {
    fn word(self) -> &'static str {
        match self {
            Self::Sum => "sum",
            Self::Count => "count",
            Self::Average => "average",
            Self::Min => "min",
            Self::Max => "max",
        }
    }
}

/// How a block is summarized. Columns are named by their header (the
/// block's first row) or by their letter on the sheet.
#[derive(Clone, Debug, Deserialize, Eq, JsonSchema, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ChartSummary {
    /// The column whose values name the groups, one row of the summary
    /// each: a header such as "Region", or a letter such as "B".
    pub by: String,
    /// A second column to split each group across, one column of the
    /// summary for each of its values. Leave out for one figure a group.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub across: Option<String>,
    /// sum (the default), count, average, min or max.
    #[serde(default)]
    pub measure: SummaryMeasure,
    /// The column measured. Count needs none: it then counts rows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
}

/// A summary worked out.
#[derive(Clone, Debug, PartialEq)]
pub struct Table {
    /// The grouping column's header, then one heading for each value
    /// across and "Total", or the measure when nothing is split across.
    pub columns: Vec<String>,
    /// One row a group: its name, then its figures (null where a group has
    /// none). The last row is the total of every group.
    pub rows: Vec<Vec<Json>>,
    /// Each group's name, its figure over the whole row, and its rows.
    pub groups: Vec<(String, Option<f64>, i64)>,
    /// The figure over every row.
    pub total: Option<f64>,
    /// Rows of the block that were counted.
    pub counted: i64,
    /// Such as "sum of Cost".
    pub measure: String,
    /// More groups than a summary shows: the rest are in the totals only.
    pub truncated: bool,
}

#[derive(Clone, Copy, Default)]
struct Tally {
    rows: i64,
    filled: i64,
    numbers: i64,
    sum: f64,
    least: Option<f64>,
    most: Option<f64>,
}

impl Tally {
    fn add(&mut self, value: Option<&Value>) {
        self.rows += 1;
        match value {
            Some(Value::Number(number)) => {
                self.filled += 1;
                self.numbers += 1;
                self.sum += number;
                self.least = Some(self.least.map_or(*number, |least| least.min(*number)));
                self.most = Some(self.most.map_or(*number, |most| most.max(*number)));
            }
            Some(Value::Empty) | None => {}
            Some(_) => self.filled += 1,
        }
    }

    fn figure(&self, measure: SummaryMeasure, valued: bool) -> Option<f64> {
        if self.rows == 0 {
            return None;
        }
        match measure {
            SummaryMeasure::Count => Some(if valued { self.filled } else { self.rows } as f64),
            SummaryMeasure::Sum => Some(self.sum),
            SummaryMeasure::Average => (self.numbers > 0).then(|| self.sum / self.numbers as f64),
            SummaryMeasure::Min => self.least,
            SummaryMeasure::Max => self.most,
        }
    }
}

/// A group's key: numbers in order before text in order, empty last.
#[derive(Clone, Debug, PartialEq)]
enum Key {
    Number(f64),
    Text(String),
    Empty,
}

impl Key {
    fn of(value: Option<&Value>) -> Self {
        match value {
            Some(Value::Number(number)) => Self::Number(*number),
            Some(Value::Empty) | None => Self::Empty,
            Some(other) => {
                let text = text_of(other);
                let text = text.trim();
                if text.is_empty() {
                    Self::Empty
                } else {
                    Self::Text(text.to_owned())
                }
            }
        }
    }

    fn name(&self) -> String {
        match self {
            Self::Number(number) => text_of(&Value::Number(*number)),
            Self::Text(text) => text.clone(),
            Self::Empty => "(empty)".to_owned(),
        }
    }

    /// Text keys are one group whatever their case.
    fn same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Number(a), Self::Number(b)) => a == b,
            (Self::Text(a), Self::Text(b)) => a.to_lowercase() == b.to_lowercase(),
            (Self::Empty, Self::Empty) => true,
            _ => false,
        }
    }

    fn order(&self, other: &Self) -> Ordering {
        let rank = |key: &Self| match key {
            Self::Number(_) => 0,
            Self::Text(_) => 1,
            Self::Empty => 2,
        };
        match (self, other) {
            (Self::Number(a), Self::Number(b)) => a.partial_cmp(b).unwrap_or(Ordering::Equal),
            (Self::Text(a), Self::Text(b)) => a
                .to_lowercase()
                .cmp(&b.to_lowercase())
                .then_with(|| a.cmp(b)),
            _ => rank(self).cmp(&rank(other)),
        }
    }
}

/// Where a column a summary names is in the block: by its header (case
/// and outer spaces aside), else by its letter on the sheet.
fn column_at(headers: &[Value], first_column: i32, name: &str) -> Result<usize, String> {
    let wanted = name.trim();
    if let Some(at) = headers.iter().position(|header| {
        text_of(header).trim().eq_ignore_ascii_case(wanted) && !wanted.is_empty()
    }) {
        return Ok(at);
    }
    if let Some(column) = address::column_number(wanted)
        && let Ok(at) = usize::try_from(column - first_column)
        && at < headers.len()
    {
        return Ok(at);
    }
    Err(format!(
        "The cells have no column \"{}\": name one by its header in their first row, or by its letter.",
        wanted.chars().take(60).collect::<String>()
    ))
}

fn header_name(headers: &[Value], at: usize, first_column: i32) -> String {
    let text = headers.get(at).map(text_of).unwrap_or_default();
    let text = text.trim();
    if text.is_empty() {
        format!(
            "Column {}",
            address::column_name(first_column + i32::try_from(at).unwrap_or(0))
        )
    } else {
        text.to_owned()
    }
}

/// Works a summary out from a block's values (`block[0]` is its header
/// row; `first_column` is the block's first column on the sheet). Rows
/// with nothing in them are skipped, so a block with room to grow reads as
/// the rows it has. The error says which column the summary names isn't
/// there.
pub fn summarize(
    block: &[Vec<Value>],
    first_column: i32,
    summary: &ChartSummary,
) -> Result<Table, String> {
    let Some(headers) = block.first() else {
        return Err(
            "Those cells are empty: a summary reads a header row and the rows under it.".to_owned(),
        );
    };
    let by = column_at(headers, first_column, &summary.by)?;
    let across = summary
        .across
        .as_deref()
        .filter(|name| !name.trim().is_empty())
        .map(|name| column_at(headers, first_column, name))
        .transpose()?;
    let value = summary
        .value
        .as_deref()
        .filter(|name| !name.trim().is_empty())
        .map(|name| column_at(headers, first_column, name))
        .transpose()?;
    if value.is_none() && summary.measure != SummaryMeasure::Count {
        return Err(format!(
            "Say which column to take the {} of.",
            summary.measure.word()
        ));
    }
    let valued = value.is_some();
    let mut down: Vec<Key> = Vec::new();
    let mut over: Vec<Key> = Vec::new();
    // Every group and split seen, with its tally; the ones past the caps
    // still count toward the totals.
    let mut cells: Vec<(usize, usize, Tally)> = Vec::new();
    let mut row_totals: Vec<Tally> = Vec::new();
    let mut column_totals: Vec<Tally> = Vec::new();
    let mut grand = Tally::default();
    let mut truncated = false;
    for row in block.iter().skip(1) {
        if row.iter().all(|cell| matches!(cell, Value::Empty)) {
            continue;
        }
        let measured = value.and_then(|at| row.get(at));
        grand.add(measured);
        let key = Key::of(row.get(by));
        let down_at = match down.iter().position(|seen| seen.same(&key)) {
            Some(at) => Some(at),
            None if down.len() < MAX_GROUPS => {
                down.push(key);
                row_totals.push(Tally::default());
                Some(down.len() - 1)
            }
            None => None,
        };
        let over_at = match across {
            None => Some(0),
            Some(at) => {
                let key = Key::of(row.get(at));
                match over.iter().position(|seen| seen.same(&key)) {
                    Some(at) => Some(at),
                    None if over.len() < MAX_ACROSS => {
                        over.push(key);
                        column_totals.push(Tally::default());
                        Some(over.len() - 1)
                    }
                    None => None,
                }
            }
        };
        if let Some(at) = down_at {
            row_totals[at].add(measured);
        }
        if across.is_some()
            && let Some(at) = over_at
        {
            column_totals[at].add(measured);
        }
        match (down_at, over_at) {
            (Some(down_at), Some(over_at)) => {
                match cells
                    .iter_mut()
                    .find(|(row, column, _)| *row == down_at && *column == over_at)
                {
                    Some((_, _, tally)) => tally.add(measured),
                    None => {
                        let mut tally = Tally::default();
                        tally.add(measured);
                        cells.push((down_at, over_at, tally));
                    }
                }
            }
            _ => truncated = true,
        }
    }
    let figure = |tally: &Tally| tally.figure(summary.measure, valued);
    let shown = |tally: Option<&Tally>| {
        tally
            .and_then(figure)
            .map_or(Json::Null, |number| json!(number))
    };
    let mut down_order = (0..down.len()).collect::<Vec<_>>();
    down_order.sort_by(|a, b| down[*a].order(&down[*b]));
    let mut over_order = (0..over.len()).collect::<Vec<_>>();
    over_order.sort_by(|a, b| over[*a].order(&over[*b]));
    let measure = match value {
        Some(at) => format!(
            "{} of {}",
            summary.measure.word(),
            header_name(headers, at, first_column)
        ),
        None => "count".to_owned(),
    };
    let mut columns = vec![header_name(headers, by, first_column)];
    if across.is_some() {
        columns.extend(over_order.iter().map(|at| over[*at].name()));
        columns.push("Total".to_owned());
    } else {
        columns.push(measure.clone());
    }
    let cell = |row: usize, column: usize| {
        cells
            .iter()
            .find(|(seen_row, seen_column, _)| *seen_row == row && *seen_column == column)
            .map(|(_, _, tally)| tally)
    };
    let mut rows = Vec::with_capacity(down.len() + 1);
    let mut groups = Vec::with_capacity(down.len());
    for at in &down_order {
        let mut line = vec![json!(down[*at].name())];
        if across.is_some() {
            line.extend(over_order.iter().map(|column| shown(cell(*at, *column))));
        }
        line.push(shown(Some(&row_totals[*at])));
        rows.push(line);
        groups.push((
            down[*at].name(),
            figure(&row_totals[*at]),
            row_totals[*at].rows,
        ));
    }
    let mut totals = vec![json!("Total")];
    if across.is_some() {
        totals.extend(
            over_order
                .iter()
                .map(|column| shown(Some(&column_totals[*column]))),
        );
    }
    totals.push(shown(Some(&grand)));
    rows.push(totals);
    Ok(Table {
        columns,
        rows,
        groups,
        total: figure(&grand),
        counted: grand.rows,
        measure,
        truncated,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(value: &str) -> Value {
        Value::Text(value.to_owned())
    }

    fn sales() -> Vec<Vec<Value>> {
        let row = |region: &str, quarter: &str, amount: f64| {
            vec![text(region), text(quarter), Value::Number(amount)]
        };
        vec![
            vec![text("Region"), text("Quarter"), text("Amount")],
            row("North", "Q1", 100.0),
            row("South", "Q1", 40.0),
            row("north", "Q2", 60.0),
            // A row with nothing in it is not a group.
            vec![Value::Empty, Value::Empty, Value::Empty],
            row("South", "Q2", 10.0),
            vec![text("South"), text("Q2"), text("pending")],
        ]
    }

    fn summary(
        by: &str,
        across: Option<&str>,
        measure: SummaryMeasure,
        value: Option<&str>,
    ) -> ChartSummary {
        ChartSummary {
            by: by.to_owned(),
            across: across.map(str::to_owned),
            measure,
            value: value.map(str::to_owned),
        }
    }

    #[test]
    fn groups_add_up_whatever_their_case_and_in_order() {
        let table = summarize(
            &sales(),
            1,
            &summary("Region", None, SummaryMeasure::Sum, Some("Amount")),
        )
        .expect("a summary");
        assert_eq!(table.columns, vec!["Region", "sum of Amount"]);
        assert_eq!(
            table.rows,
            vec![
                vec![json!("North"), json!(160.0)],
                vec![json!("South"), json!(50.0)],
                vec![json!("Total"), json!(210.0)],
            ]
        );
        assert_eq!(table.total, Some(210.0));
        assert_eq!(table.counted, 5);
        assert_eq!(table.groups[1], ("South".to_owned(), Some(50.0), 3));
        assert!(!table.truncated);
    }

    #[test]
    fn a_second_column_splits_each_group_across() {
        let table = summarize(
            &sales(),
            1,
            &summary("region", Some("B"), SummaryMeasure::Sum, Some("C")),
        )
        .expect("a summary");
        assert_eq!(table.columns, vec!["Region", "Q1", "Q2", "Total"]);
        assert_eq!(
            table.rows,
            vec![
                vec![json!("North"), json!(100.0), json!(60.0), json!(160.0)],
                vec![json!("South"), json!(40.0), json!(10.0), json!(50.0)],
                vec![json!("Total"), json!(140.0), json!(70.0), json!(210.0)],
            ]
        );
    }

    #[test]
    fn each_measure_reads_the_value_column_its_own_way() {
        let of = |measure, value| {
            summarize(&sales(), 1, &summary("Region", None, measure, value))
                .expect("a summary")
                .rows
        };
        // Count without a column counts rows; with one, its filled cells
        // (text among them); an average is of the numbers only.
        assert_eq!(
            of(SummaryMeasure::Count, None)[1],
            vec![json!("South"), json!(3.0)]
        );
        assert_eq!(
            of(SummaryMeasure::Count, Some("Amount"))[1],
            vec![json!("South"), json!(3.0)]
        );
        assert_eq!(
            of(SummaryMeasure::Average, Some("Amount"))[1],
            vec![json!("South"), json!(25.0)]
        );
        assert_eq!(
            of(SummaryMeasure::Min, Some("Amount"))[0],
            vec![json!("North"), json!(60.0)]
        );
        assert_eq!(
            of(SummaryMeasure::Max, Some("Amount"))[2],
            vec![json!("Total"), json!(100.0)]
        );
    }

    #[test]
    fn numbers_group_in_number_order_and_empty_comes_last() {
        let block = vec![
            vec![text("Year"), text("Cost")],
            vec![Value::Number(2027.0), Value::Number(5.0)],
            vec![Value::Empty, Value::Number(1.0)],
            vec![Value::Number(300.0), Value::Number(2.0)],
        ];
        let table = summarize(
            &block,
            4,
            &summary("D", None, SummaryMeasure::Sum, Some("E")),
        )
        .expect("ok");
        let names = table
            .rows
            .iter()
            .map(|row| row[0].as_str().unwrap_or_default().to_owned())
            .collect::<Vec<_>>();
        assert_eq!(names, vec!["300", "2027", "(empty)", "Total"]);
    }

    #[test]
    fn a_column_that_is_not_there_is_named() {
        let refused = summarize(
            &sales(),
            1,
            &summary("Area", None, SummaryMeasure::Count, None),
        );
        assert!(refused.is_err_and(|message| message.contains("\"Area\"")));
        // Column F is past the block.
        assert!(
            summarize(
                &sales(),
                1,
                &summary("F", None, SummaryMeasure::Count, None)
            )
            .is_err()
        );
        assert!(
            summarize(
                &sales(),
                1,
                &summary("Region", None, SummaryMeasure::Sum, None)
            )
            .is_err()
        );
        assert!(
            summarize(
                &[],
                1,
                &summary("Region", None, SummaryMeasure::Count, None)
            )
            .is_err()
        );
    }

    #[test]
    fn groups_past_the_cap_stay_in_the_total() {
        let mut block = vec![vec![text("Id"), text("N")]];
        for id in 0..(MAX_GROUPS + 5) {
            block.push(vec![Value::Number(id as f64), Value::Number(1.0)]);
        }
        let table = summarize(
            &block,
            1,
            &summary("Id", None, SummaryMeasure::Sum, Some("N")),
        )
        .expect("ok");
        assert!(table.truncated);
        assert_eq!(table.rows.len(), MAX_GROUPS + 1);
        assert_eq!(table.total, Some((MAX_GROUPS + 5) as f64));
    }
}
