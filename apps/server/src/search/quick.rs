//! `quick_search`: the one search behind the quick search window. It answers
//! while someone types, with places by name (chats, people and agents,
//! spaces, docs, a task by its key) and what the words find inside
//! everything else, ranked together: what's named like the words first,
//! newer before older.
//!
//! It finds nothing of its own. Names come from what `place_search` reads and
//! the rest from [`super::search`], each with its own access rule.

use std::collections::HashSet;

use chrono::{DateTime, Utc};
use rmcp::schemars::{self, JsonSchema};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::{
    MAX_QUERY_CHARACTERS, SearchFilter, SearchHit, grammar,
    ops::{PlaceHit, Reach, bare, places},
};
use crate::{
    addresses::Addresses,
    ops::{Idempotency, OpCall, OpError, OpKind, Operation, Target, Targeted, refs::IdRef},
};

/// How many results answer when the caller doesn't say, and at most.
const RESULTS: usize = 12;
const MAX_RESULTS: usize = 30;
/// The most results of one kind while other kinds have some left.
const OF_A_KIND: usize = 5;
/// How many matches of each kind inside things are ranked against the names.
const INSIDE: i64 = 8;
/// The same when only one kind is asked for: as many as can answer.
const INSIDE_ONE_KIND: i64 = 30;

pub struct QuickSearch;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct QuickSearchInput {
    /// What has been typed so far: words, a name, a task's key (AWD-12), or
    /// the search grammar (from:@name, in:#channel, kind:page).
    pub q: String,
    /// The space the caller is in: its own things come a little earlier.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space_id: Option<IdRef>,
    /// How many results: 12 unless said, at most 30.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u8>,
}

impl Targeted for QuickSearchInput {
    fn target(&self) -> Target {
        Target::Workspace(None)
    }
}

#[derive(Clone, Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct QuickHit {
    /// space, channel, dm, group, person, task, page, message, thread,
    /// decision, record, whiteboard, sheet, artifact, file or link.
    pub kind: String,
    #[schemars(with = "String")]
    pub id: Uuid,
    pub title: String,
    /// A task's key, a person's handle, or the space it is in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// Where the words are, between `**` marks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snippet: Option<String>,
    /// A thread's or task's status, or "superseded" for a replaced decision.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    /// When it last changed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<String>")]
    pub at: Option<DateTime<Utc>>,
    /// Its address in the web app; none for a person (open your DM with
    /// them, or their profile).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// The person or agent whose face it shows: themselves, or the other one
    /// in a DM.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<String>")]
    pub account_id: Option<Uuid>,
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct QuickSearchResults {
    pub hits: Vec<QuickHit>,
}

impl Operation for QuickSearch {
    const NAME: &'static str = "quick_search";
    const KIND: OpKind = OpKind::Query;
    const MODULE: &'static str = "workspace";
    const PERMISSION: Option<crate::ops::Perm> = None;
    const IDEMPOTENCY: Idempotency = Idempotency::None;
    const TITLE: &'static str = "Quick search";
    const DESCRIPTION: &'static str = "One short list of what best matches the words typed so far, \
        of every kind: channels, DMs, people, spaces, tasks, pages, messages and the rest, by name \
        and by what's inside them, newer first, each only where you can open it. For more results, \
        dates and filters of their own, use workspace_search.";

    type Input = QuickSearchInput;
    type Output = QuickSearchResults;

    async fn run(
        call: &mut OpCall<'_>,
        input: QuickSearchInput,
    ) -> Result<QuickSearchResults, OpError> {
        let typed = input.q.trim();
        if typed.is_empty() || typed.chars().count() > MAX_QUERY_CHARACTERS {
            return Err(OpError::invalid("q", "Type 1 to 200 characters."));
        }
        let limit = input
            .limit
            .map_or(RESULTS, usize::from)
            .clamp(1, MAX_RESULTS);
        let here = input.space_id.map(|space| space.id());
        let parsed = grammar::parse(typed);
        let reach = Reach::of(call).await?;
        // Read before the names, which hold the call's own connection.
        let inside = inside(call, &reach, &parsed).await?;
        // A filter asks about what is inside things, not for a place's name.
        let name = parsed.text.trim().to_lowercase();
        let names = if parsed.has_filters() || name.is_empty() || name.chars().count() > 80 {
            Vec::new()
        } else {
            places(call, &reach, &name).await?
        };
        Ok(QuickSearchResults {
            hits: ranked(names, inside, bare(&name), here, Utc::now(), limit),
        })
    }
}

/// What the words find inside things. A filter still being typed (`from:`)
/// finds nothing yet, and neither does a single letter.
async fn inside(
    call: &OpCall<'_>,
    reach: &Reach,
    parsed: &grammar::ParsedQuery,
) -> Result<Vec<SearchHit>, OpError> {
    let one_letter = parsed.text.trim().chars().count() < 2;
    if !parsed.errors.is_empty() || (one_letter && !parsed.has_filters()) {
        return Ok(Vec::new());
    }
    let account = call.account_id();
    let pool = &call.state.pool;
    let filter = SearchFilter {
        workspace: Some(call.ctx.workspace_id),
        confined: reach.confined,
        limit_each_kind: true,
        ..SearchFilter::default()
    };
    let Some(resolved) = super::resolve(pool, account, &reach.spaces, parsed, &[], filter).await?
    else {
        return Ok(Vec::new());
    };
    if resolved.text.is_empty() && !resolved.filter.narrows() {
        return Ok(Vec::new());
    }
    Ok(super::search(
        pool,
        Addresses::of(call.state),
        account,
        &reach.spaces,
        &resolved.text,
        &resolved.kinds,
        &resolved.filter,
        if resolved.kinds.len() == 1 {
            INSIDE_ONE_KIND
        } else {
            INSIDE
        },
    )
    .await?)
}

/// Names and matches inside things in one order, each thing once, with no
/// kind crowding out the others.
fn ranked(
    names: Vec<PlaceHit>,
    inside: Vec<SearchHit>,
    typed: &str,
    here: Option<Uuid>,
    now: DateTime<Utc>,
    limit: usize,
) -> Vec<QuickHit> {
    // A person you have a DM with is found as that DM.
    let in_dms = names
        .iter()
        .filter(|hit| hit.kind == "dm")
        .filter_map(|hit| hit.person)
        .collect::<HashSet<_>>();
    let best = inside
        .iter()
        .map(|hit| hit.rank)
        .filter(|rank| *rank < KEY_RANK)
        .fold(f32::EPSILON, f32::max);
    let mut scored = Vec::new();
    for hit in inside {
        let score = inside_score(&hit, typed, best, here, now);
        scored.push((score, quick_of(hit, here)));
    }
    for hit in names {
        if hit.kind == "person" && in_dms.contains(&hit.id) {
            continue;
        }
        let named = match hit.score {
            4 => KEY_RANK,
            3 => 1.0,
            2 => 0.8,
            1 if named_score(&hit.title, typed) > 0.0 => 0.6,
            _ => 0.3,
        };
        let score = named * hit.at.map_or(1.0, |at| freshness(at, now));
        scored.push((
            score,
            QuickHit {
                kind: hit.kind,
                id: hit.id,
                title: hit.title,
                detail: hit.detail,
                snippet: None,
                status: None,
                at: hit.at,
                path: hit.path,
                account_id: hit.person,
            },
        ));
    }
    scored.sort_by(|(left, _), (right, _)| right.total_cmp(left));
    // The first of the two a thing was found by is its better one, and only
    // the match inside it says where the words are.
    let mut seen = HashSet::new();
    let snippets = scored
        .iter()
        .filter_map(|(_, hit)| Some((hit.id, hit.snippet.clone()?)))
        .collect::<std::collections::HashMap<_, _>>();
    let mut of_a_kind = std::collections::HashMap::<String, usize>::new();
    let (mut first, mut later) = (Vec::new(), Vec::new());
    for (_, mut hit) in scored {
        if !seen.insert(hit.id) {
            continue;
        }
        if hit.snippet.is_none() {
            hit.snippet = snippets.get(&hit.id).cloned();
        }
        let count = of_a_kind.entry(hit.kind.clone()).or_default();
        *count += 1;
        if *count <= OF_A_KIND {
            first.push(hit);
        } else {
            later.push(hit);
        }
    }
    first.extend(later);
    first.truncate(limit);
    first
}

/// The rank a task's own key gives it, over any words'.
const KEY_RANK: f32 = 10.0;

/// How well something found by the words inside it matches: up to 1 for its
/// name, and up to a half for what's inside it.
fn inside_score(
    hit: &SearchHit,
    typed: &str,
    best: f32,
    here: Option<Uuid>,
    now: DateTime<Utc>,
) -> f32 {
    if hit.rank >= KEY_RANK {
        return hit.rank;
    }
    // A message's title says who wrote it and where, not what it's called.
    let named = if hit.kind == "message" {
        0.0
    } else {
        named_score(task_title(hit).1, typed)
    };
    let fresh = changed_at(hit).map_or(1.0, |at| freshness(at, now));
    let near = if here.is_some() && hit.project_id == here {
        1.15
    } else {
        1.0
    };
    // Its rank inside has its age in it already.
    (named * fresh + 0.5 * hit.rank / best) * near
}

/// 1 for the whole name, 0.8 for its start, 0.6 when each word typed starts
/// a word of it, 0 otherwise.
fn named_score(name: &str, typed: &str) -> f32 {
    let name = name.to_lowercase();
    if typed.is_empty() {
        0.0
    } else if name == typed {
        1.0
    } else if name.starts_with(typed) {
        0.8
    } else if typed.split_whitespace().all(|typed| {
        let typed = typed.trim_matches(|c: char| !c.is_alphanumeric());
        !typed.is_empty()
            && name
                .split(|c: char| !c.is_alphanumeric())
                .any(|word| word.starts_with(typed))
    }) {
        0.6
    } else {
        0.0
    }
}

/// The same fall with age as [`super::FRESH_SQL`].
fn freshness(at: DateTime<Utc>, now: DateTime<Utc>) -> f32 {
    let days = (now - at).num_hours().max(0) as f32 / 24.0;
    0.2 + 0.8 * (-days / 45.0).exp()
}

/// When a hit last changed, from the text PostgreSQL wrote it as.
fn changed_at(hit: &SearchHit) -> Option<DateTime<Utc>> {
    DateTime::parse_from_str(&hit.at, "%Y-%m-%d %H:%M:%S%.f%#z")
        .ok()
        .map(|at| at.to_utc())
}

/// A task's key and its title, which search writes as one; any other thing's
/// title alone.
fn task_title(hit: &SearchHit) -> (Option<&str>, &str) {
    match hit.title.split_once(' ') {
        Some((key, title)) if hit.kind == "task" => (Some(key), title),
        _ => (None, &hit.title),
    }
}

fn quick_of(hit: SearchHit, here: Option<Uuid>) -> QuickHit {
    let at = changed_at(&hit);
    let (key, title) = task_title(&hit);
    // The space it is in, unless the caller is there.
    let space = (hit.project_id != here && hit.project_id != Some(crate::spaces::DIRECT))
        .then_some(hit.project_name.as_str());
    let detail = [key, space].into_iter().flatten().collect::<Vec<_>>();
    // A message opens at the message.
    let path = if hit.kind == "message" {
        format!("{}#message-{}", hit.path, hit.id)
    } else {
        hit.path.clone()
    };
    QuickHit {
        id: hit.id,
        title: title.to_owned(),
        detail: (!detail.is_empty()).then(|| detail.join(" · ")),
        status: hit.status.clone(),
        at,
        path: Some(path),
        account_id: None,
        snippet: Some(hit.snippet).filter(|snippet| !snippet.trim().is_empty()),
        kind: hit.kind,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn now() -> DateTime<Utc> {
        "2026-12-21T12:00:00Z".parse().expect("a time")
    }

    fn days_ago(days: i64) -> DateTime<Utc> {
        now() - chrono::Duration::days(days)
    }

    /// Something found by the words inside it, its rank as search gives it.
    fn found(kind: &str, title: &str, days: i64, rank: f32) -> SearchHit {
        SearchHit {
            kind: kind.to_owned(),
            id: Uuid::now_v7(),
            title: title.to_owned(),
            status: None,
            snippet: "the **words** in it".to_owned(),
            project_id: Some(Uuid::from_u128(1)),
            workspace_id: Uuid::from_u128(2),
            project_name: "Launch".to_owned(),
            conversation_id: None,
            conversation_name: None,
            author: None,
            at: days_ago(days)
                .format("%Y-%m-%d %H:%M:%S%.6f+00")
                .to_string(),
            path: "/w/x/thing".to_owned(),
            rank: rank * freshness(days_ago(days), now()),
            link_kind: String::new(),
            link_id: Uuid::nil(),
            link_child: None,
        }
    }

    fn place(kind: &str, title: &str, score: u8, person: Option<Uuid>) -> PlaceHit {
        PlaceHit {
            kind: kind.to_owned(),
            id: person
                .filter(|_| kind == "person")
                .unwrap_or_else(Uuid::now_v7),
            title: title.to_owned(),
            detail: None,
            path: None,
            score,
            at: None,
            person,
        }
    }

    fn titles(hits: &[QuickHit]) -> Vec<&str> {
        hits.iter().map(|hit| hit.title.as_str()).collect()
    }

    #[test]
    fn newer_comes_before_older_and_a_name_before_a_mention() {
        let hits = ranked(
            Vec::new(),
            vec![
                found("page", "Plan for the old build", 200, 0.4),
                found("message", "Mara in #launch", 1, 0.1),
                found("page", "Deploy steps, first draft", 200, 0.4),
                found("task", "AWD-7 Deploy the site", 2, 0.2),
            ],
            "deploy",
            None,
            now(),
            12,
        );
        assert_eq!(
            titles(&hits),
            [
                "Deploy the site",
                "Deploy steps, first draft",
                "Mara in #launch",
                "Plan for the old build"
            ]
        );
        assert_eq!(hits[0].detail.as_deref(), Some("AWD-7 · Launch"));
        let message = hits[2].path.as_deref().expect("a message's address");
        assert!(message.contains("#message-"));
    }

    #[test]
    fn a_thing_found_twice_is_listed_once_and_says_where_the_words_are() {
        let page = found("page", "Deploy steps", 3, 0.3);
        let mut name = place("page", "Deploy steps", 2, None);
        name.id = page.id;
        let hits = ranked(vec![name], vec![page], "deploy", None, now(), 12);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].snippet.as_deref(), Some("the **words** in it"));
    }

    #[test]
    fn a_person_with_a_dm_is_found_as_the_dm() {
        let mara = Uuid::now_v7();
        let hits = ranked(
            vec![
                place("person", "Mara", 3, Some(mara)),
                place("dm", "Mara", 3, Some(mara)),
                place("person", "Marat", 2, Some(Uuid::now_v7())),
            ],
            Vec::new(),
            "mara",
            None,
            now(),
            12,
        );
        assert_eq!(
            hits.iter().map(|hit| hit.kind.as_str()).collect::<Vec<_>>(),
            ["dm", "person"]
        );
        assert_eq!(hits[0].account_id, Some(mara));
    }

    #[test]
    fn one_kind_leaves_room_for_the_others() {
        let mut inside = (0..9)
            .map(|n| found("task", &format!("AWD-{n} Deploy {n}"), 0, 0.5))
            .collect::<Vec<_>>();
        inside.push(found("message", "Mara in #launch", 0, 0.1));
        let hits = ranked(Vec::new(), inside.clone(), "deploy", None, now(), 8);
        assert_eq!(hits.len(), 8);
        assert_eq!(hits[OF_A_KIND].kind, "message");
        // A task's key wins whatever else there is.
        inside.push(SearchHit {
            rank: KEY_RANK,
            ..found("task", "AWD-40 Something else", 300, 1.0)
        });
        let hits = ranked(Vec::new(), inside, "awd-40", None, now(), 8);
        assert_eq!(hits[0].title, "Something else");
    }
}
