//! Answers with sources (C2.27): a question answered from what search finds
//! for the person asking, with each statement citing the results it came
//! from. It searches by meaning (AWD-348): the model first says what else the
//! answer could be called, knowing only the question, and each of those is an
//! ordinary search, so a page about the palette answers a question about
//! theme colours. Only what the asker can see right now goes to the model:
//! the results are read with the asker's access, kept to the workspace whose
//! model (and bill) answers. DMs and groups belong to no
//! workspace, so they stay out. Nothing is stored.

use std::collections::HashMap;

use chrono::{DateTime, Utc};
use rmcp::schemars;
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use super::{
    McpPrincipal,
    common::{ToolResult, confined_project, public_url, scope_projects},
    memory_tools::SearchResult,
};
use crate::{
    AppState,
    ai::{
        gateway::{self, AiError, Scope, Tier},
        prompts,
    },
    error::AppError,
    search::{self, SearchFilter, SearchHit},
};

/// The most results an answer reads.
const MAX_RESULTS: usize = 12;
/// The most characters of one result sent to the model.
const RESULT_CHARS: usize = 600;

#[derive(Clone, Debug, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct AnswerArguments {
    /// The question, in plain words (1 to 200 characters). Search filters
    /// such as in:#channel or kind:page narrow what it reads.
    pub question: String,
    // Read by the dispatcher, which scopes the call to this space.
    #[allow(dead_code)]
    /// Only this space.
    pub project_id: Option<String>,
}

#[derive(Clone, Debug, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AnswerValue {
    /// The answer, citing sources by number in square brackets: [1] is the
    /// first of `sources`.
    pub answer: String,
    /// The results the answer cites, in the order of their numbers.
    pub sources: Vec<SearchResult>,
    /// The other results that fit what the question means, best first, for
    /// reading further.
    pub related: Vec<SearchResult>,
    /// How many results it read.
    pub read: usize,
    pub provider: String,
    pub model: String,
}

/// Other words for what a question asks about, from the model.
#[derive(Debug, Deserialize)]
struct Searches {
    searches: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct Reply {
    answer: String,
    sources: Vec<i64>,
}

fn refusal<T>(error: AiError) -> ToolResult<T> {
    match error {
        AiError::App(error) => ToolResult::from_error(error, "search_answer"),
        error => ToolResult::conflict(error.message()),
    }
}

pub(crate) async fn answer_tool(
    state: &AppState,
    principal: &McpPrincipal,
    workspace: Uuid,
    arguments: AnswerArguments,
) -> ToolResult<AnswerValue> {
    if !principal.can_read() {
        return ToolResult::denied("This connection can't read.");
    }
    let question = arguments.question.trim().to_owned();
    if question.is_empty() || question.chars().count() > search::MAX_QUERY_CHARACTERS {
        return ToolResult::invalid("question", "Ask in 1 to 200 characters.");
    }
    let parsed = search::grammar::parse(&question);
    if !parsed.errors.is_empty() {
        return ToolResult::invalid(
            "question",
            format!("{} takes other values.", parsed.errors.join(", ")),
        );
    }
    let result = async {
        // The spaces the caller reaches, in this workspace only.
        let reachable = scope_projects(state, principal).await?;
        let projects = sqlx::query_scalar::<_, Uuid>(
            "SELECT id FROM projects WHERE id = ANY($1) AND organization_id = $2",
        )
        .bind(&reachable)
        .bind(workspace)
        .fetch_all(crate::db::scoped(&state.pool))
        .await?;
        let Some(resolved) = search::resolve(
            &state.pool,
            principal.actor_id,
            &projects,
            &parsed,
            &[],
            SearchFilter {
                // A space picked by name keeps the workspace's own boards out too.
                confined: principal.project_explicit || confined_project(principal).is_some(),
                workspace: Some(workspace),
                // Leave room for a task even when pages fill a whole
                // search for each word in isolation.
                limit_each_kind: true,
                ..SearchFilter::default()
            },
        )
        .await?
        else {
            return Ok(nothing());
        };
        if resolved.text.is_empty() {
            return Ok(ToolResult::invalid(
                "question",
                "Ask with some words, not only filters.",
            ));
        }
        let scope = Scope {
            organization_id: workspace,
            project_id: principal
                .project_explicit
                .then_some(principal.project_id)
                .filter(|project| projects.contains(project)),
            actor_id: Some(principal.actor_id),
        };
        let named = match gateway::run::<Searches>(
            state,
            scope,
            &prompts::SEARCH_WORDS,
            &json!({"question": resolved.text}),
            Tier::Quick,
        )
        .await
        {
            Ok(named) => named.value.searches,
            Err(error) => return Ok(refusal(error)),
        };
        let mut found = Vec::new();
        for words in searches(&resolved.text, named) {
            let mut hits = search::search(
                &state.pool,
                crate::addresses::Addresses::of(state),
                principal.actor_id,
                &projects,
                &words,
                &resolved.kinds,
                &resolved.filter,
                MAX_RESULTS as i64,
            )
            .await?;
            // Workspace boards live outside spaces. Keep the workspace
            // check ahead of ranking as well as the model call.
            hits.retain(|hit| hit.workspace_id == workspace);
            found.push(hits);
        }
        let hits = merged(&resolved.text, found, Utc::now());
        if hits.is_empty() {
            return Ok(nothing());
        }
        let sent = hits
            .iter()
            .enumerate()
            .map(|(index, hit)| {
                json!({
                    "n": index + 1,
                    "kind": hit.kind,
                    "title": hit.title,
                    "status": hit.status,
                    "snippet": hit.snippet.chars().take(RESULT_CHARS).collect::<String>(),
                    "author": hit.author,
                    "at": hit.at,
                })
            })
            .collect::<Vec<_>>();
        let answer = match gateway::run::<Reply>(
            state,
            scope,
            &prompts::SEARCH_ANSWER,
            &json!({"question": question, "results": sent}),
            Tier::Quick,
        )
        .await
        {
            Ok(answer) => answer,
            Err(error) => return Ok(refusal(error)),
        };
        let read = hits.len();
        let (text, cited) = renumber(&answer.value.answer, &answer.value.sources, read);
        let related = hits
            .iter()
            .enumerate()
            .filter(|(index, _)| !cited.contains(index))
            .map(|(_, hit)| result_of(state, hit))
            .collect();
        let sources = cited
            .into_iter()
            .map(|index| result_of(state, &hits[index]))
            .collect();
        Ok::<_, AppError>(ToolResult::ok(AnswerValue {
            answer: text,
            sources,
            related,
            read,
            provider: answer.provider.to_owned(),
            model: answer.model,
        }))
    }
    .await;
    result.unwrap_or_else(|error| ToolResult::from_error(error, "search_answer"))
}

/// The searches a question makes: its own words, then each of the others the
/// model named, once.
fn searches(question: &str, named: Vec<String>) -> Vec<String> {
    let mut all = vec![question.to_owned()];
    for words in named {
        // Words only: what the model writes is never read as search syntax.
        let words = words
            .split(|c: char| !(c.is_alphanumeric() || c == '\'' || c == '-' || c == '_'))
            .map(|word| word.trim_matches('-'))
            .filter(|word| !word.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        let known = all.iter().any(|have| have.eq_ignore_ascii_case(&words));
        if !words.is_empty() && words.chars().count() <= search::MAX_QUERY_CHARACTERS && !known {
            all.push(words);
        }
    }
    all
}

/// Reciprocal rank fusion. SQL ranks are comparable within one search
/// only. Give each hit a vote for its place overall and one for its place
/// within its own kind. A task behind a dozen pages can then contribute
/// when the same task also turns up under another name.
fn merged(question: &str, lists: Vec<Vec<SearchHit>>, now: DateTime<Utc>) -> Vec<SearchHit> {
    #[allow(clippy::cast_precision_loss)]
    fn vote(overall: usize, within_kind: usize) -> f32 {
        // Both start at one. Keep the original gentle fall across all
        // results, and halve the second vote for a second of the same kind.
        10.0 / (10.0 + overall as f32) + 1.0 / (1.0 + within_kind as f32)
    }

    let mut all = HashMap::new();
    for list in lists {
        let mut places = HashMap::<String, usize>::new();
        for (place, hit) in list.into_iter().enumerate() {
            let within = places.entry(hit.kind.clone()).or_default();
            let share = vote(place, *within);
            *within += 1;
            let (sum, best, _) = all.entry(hit.id).or_insert((0.0_f32, 0.0_f32, hit));
            *sum += share;
            *best = best.max(share);
        }
    }

    let question = question.to_lowercase();
    let mut ranked = Vec::with_capacity(all.len());
    for (sum, best, hit) in all.into_values() {
        // Count the strongest match twice. Several phrasings of the same
        // thing aren't independent evidence. A place alone also loses how
        // old a source is compared with hits from a different search.
        let fresh = search::changed_at(&hit).map_or(1.0, |at| search::freshness(at, now));
        let superseded = hit.kind == "decision" && hit.status.as_deref() == Some("superseded");
        // The same relative weight as a replaced decision in DECISIONS_SQL.
        let score = (best + sum) * fresh * if superseded { 0.4 } else { 1.0 };
        // An explicit key or name wins regardless of age. A message's
        // title describes its author and location, not the message.
        let (key, title) = search::task_title(&hit);
        let exact = (
            key.is_some_and(|key| key.eq_ignore_ascii_case(&question)),
            !superseded && hit.kind != "message" && title.to_lowercase() == question,
        );
        ranked.push((exact, score, hit));
    }
    ranked.sort_by(
        |(left_match, left_score, left), (right_match, right_score, right)| {
            right_match
                .cmp(left_match)
                .then_with(|| right_score.total_cmp(left_score))
                .then_with(|| right.at.cmp(&left.at))
                .then_with(|| left.id.cmp(&right.id))
        },
    );
    ranked
        .into_iter()
        .take(MAX_RESULTS)
        .map(|(_, _, hit)| hit)
        .collect()
}

fn result_of(state: &AppState, hit: &SearchHit) -> SearchResult {
    let url = public_url(state, &hit.open_path());
    let hit = hit.clone();
    SearchResult {
        kind: hit.kind,
        id: hit.id.to_string(),
        title: hit.title,
        snippet: hit.snippet,
        project: hit.project_name,
        project_id: hit.project_id.map(|id| id.to_string()),
        conversation_id: hit.conversation_id.map(|id| id.to_string()),
        conversation: hit.conversation_name,
        author: hit.author,
        at: hit.at,
        url,
    }
}

/// The sources in the order the answer first cites them (then any it lists
/// but never cites), and the answer with each "[n]" renumbered to its place
/// in that list. A number naming no result loses its brackets' link: it's
/// dropped from the text, unless it comes right after a word (`retries[19]`,
/// quoted from a result): that is an index, and stays as written.
fn renumber(answer: &str, listed: &[i64], read: usize) -> (String, Vec<usize>) {
    let valid = |number: &str| {
        number
            .parse::<usize>()
            .ok()
            .and_then(|number| number.checked_sub(1))
            .filter(|index| *index < read)
    };
    let citation = regex_lite::Regex::new(r"\[(\d{1,2})\]").expect("citation pattern");
    let after_a_word = |found: &regex_lite::Captures<'_>| {
        let start = found.get(0).map_or(0, |whole| whole.start());
        answer[..start]
            .chars()
            .next_back()
            .is_some_and(|before| before.is_alphanumeric() || before == '_')
    };
    let mut order = Vec::new();
    for found in citation.captures_iter(answer) {
        if let Some(index) = valid(&found[1])
            && !order.contains(&index)
        {
            order.push(index);
        }
    }
    // A list of numbers alone doesn't ground a statement. Keep the hits
    // available as related results without presenting an uncited claim.
    if order.is_empty() {
        return (
            "I couldn't find a cited answer in these results.".to_owned(),
            order,
        );
    }
    for number in listed {
        if let Some(index) = valid(&number.to_string())
            && !order.contains(&index)
        {
            order.push(index);
        }
    }
    let text = citation
        .replace_all(answer, |found: &regex_lite::Captures<'_>| {
            valid(&found[1])
                .and_then(|index| order.iter().position(|cited| *cited == index))
                .map(|position| format!("[{}]", position + 1))
                .unwrap_or_else(|| {
                    if after_a_word(found) {
                        found[0].to_owned()
                    } else {
                        String::new()
                    }
                })
        })
        .into_owned();
    (text, order)
}

/// Nothing the asker can see matches: said without asking a model.
fn nothing() -> ToolResult<AnswerValue> {
    ToolResult::ok(AnswerValue {
        answer: "Nothing you can see here answers that. Try other words.".to_owned(),
        sources: Vec::new(),
        related: Vec::new(),
        read: 0,
        provider: String::new(),
        model: String::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::{SearchHit, Utc, Uuid, merged, renumber, searches};

    fn hit(kind: &str, title: &str, days_old: i64) -> SearchHit {
        SearchHit {
            kind: kind.to_owned(),
            id: Uuid::now_v7(),
            title: title.to_owned(),
            status: None,
            snippet: String::new(),
            project_id: None,
            workspace_id: Uuid::nil(),
            project_name: String::new(),
            conversation_id: None,
            conversation_name: None,
            author: None,
            at: (Utc::now() - chrono::Duration::days(days_old))
                .format("%Y-%m-%d %H:%M:%S%.6f+00")
                .to_string(),
            path: String::new(),
            rank: 0.0,
            link_kind: String::new(),
            link_id: Uuid::nil(),
            link_child: None,
        }
    }

    #[test]
    fn an_older_task_matching_both_terms_still_reaches_the_answer() {
        let task = hit("task", "DIST-17 Unload parcels at the harbor", 45);
        let results = |word| {
            let mut list = (0..12).map(|_| hit("page", word, 0)).collect::<Vec<_>>();
            list.push(task.clone());
            list.extend((0..12).map(|_| hit("message", "Dispatch", 0)));
            list
        };
        let hits = merged(
            "Where are harbor parcels left?",
            vec![vec![], results("parcels"), results("harbor")],
            Utc::now(),
        );
        assert_eq!(hits.len(), 12);
        assert_eq!(hits.iter().filter(|hit| hit.id == task.id).count(), 1);
    }

    #[test]
    fn a_replaced_decision_yields_to_a_current_one_but_remains_available() {
        let mut previous = hit("decision", "Launch date", 2);
        previous.status = Some("superseded".to_owned());
        let current = hit("decision", "New launch date", 1);
        let hits = merged(
            "Launch date",
            vec![
                vec![previous.clone()],
                vec![previous.clone(), current.clone()],
            ],
            Utc::now(),
        );
        assert_eq!(hits[0].id, current.id);
        assert_eq!(hits[1].id, previous.id);
    }

    #[test]
    fn the_models_words_are_only_words() {
        assert_eq!(
            searches(
                "theme colours",
                vec![
                    "palette".to_owned(),
                    "Theme  Colours".to_owned(),
                    "in:#secret -beta \"dark mode\"".to_owned(),
                    " ** ".to_owned(),
                ]
            ),
            ["theme colours", "palette", "in secret beta dark mode"]
        );
    }

    #[test]
    fn no_valid_inline_citation_means_no_claim() {
        for response in [
            "The ferry leaves at eight.",
            "The ferry leaves at eight [9].",
        ] {
            let (text, sources) = renumber(response, &[1], 2);
            assert!(!text.contains("eight"));
            assert!(sources.is_empty());
        }
    }

    #[test]
    fn citations_follow_the_sources_they_link_to() {
        // Cited out of rank order and skipping the first result.
        let (text, order) = renumber("B is so [3]. A too [2], and B again [3].", &[3, 2], 4);
        assert_eq!(order, vec![2, 1]);
        assert_eq!(text, "B is so [1]. A too [2], and B again [1].");
        // A number naming no result is dropped; a listed but uncited source comes last.
        let (text, order) = renumber("Said [9], seen [1].", &[4, 1], 4);
        assert_eq!(order, vec![0, 3]);
        assert_eq!(text, "Said , seen [1].");
        // An index quoted from a result stays; a citation set against its
        // word is still one.
        let (text, order) = renumber("Set retries[19] so [2]. The cap is five[3].", &[2], 4);
        assert_eq!(order, vec![1, 2]);
        assert_eq!(text, "Set retries[19] so [1]. The cap is five[2].");
    }
}
