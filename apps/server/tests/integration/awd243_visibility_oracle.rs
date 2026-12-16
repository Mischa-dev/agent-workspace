//! The visibility oracle (AWD-243): who PostgreSQL says can see what, held
//! to a second answer worked out in plain Rust.
//!
//! Who sees a conversation, a space, a doc or a thing with comments is
//! decided in SQL: the access functions a query joins, and the row rules
//! under them. Migrations rewrite those, and a rewrite that drops a clause
//! still compiles. The kernel has the same rules as one pure model
//! (`agent_workspace_kernel::visibility`). Here each of a few thousand
//! worlds (`support/visibility_worlds.rs`: the seed's two workspaces after
//! a handful of random changes) is asked the same questions of both:
//!
//! - every access function, for a few accounts and every conversation,
//!   space, doc and thing, with no scope set, as a query that names its
//!   viewer asks it;
//! - then as each of those accounts under strict row rules, as a database
//!   role they bind: which rows each table shows (never one the model
//!   doesn't allow, always the ones the account sees), and what the access
//!   functions answer from inside that scope.
//!
//! One disagreement fails the test with the fewest changes that still give
//! it, as SQL. Either the database is wrong (fix it in a migration) or the
//! model is (fix `crates/kernel/src/visibility.rs`); a rule changed on
//! purpose changes in both, in one pull request. The skill
//! `visibility-oracle` says how to read a failure and replay one world.

use std::fmt::Write as _;

use super::support::{
    db::{db, row_rules_role},
    visibility_worlds::{CHANGES, Tally, Worlds, seed},
};

/// Worlds per seed, unless `VISIBILITY_ORACLE_WORLDS` says otherwise. A
/// world is some sixteen hundred answers compared.
const WORLDS: u64 = 250;

/// Every question a world is asked. Each must be answered both ways over
/// a seed's worlds, or the worlds stopped reaching what it guards.
const QUESTIONS: [&str; 28] = [
    "conversation_readable_by",
    "conversation_visible_to",
    "conversations listed in scope",
    "doc_hidden",
    "doc_open_to",
    "knowledge_open_to",
    "page_visible_to",
    "rows of collection_records shown",
    "rows of collections shown",
    "rows of conversation_members shown",
    "rows of conversations shown",
    "rows of doc_folders shown",
    "rows of knowledge_notes shown",
    "rows of knowledge_readers shown",
    "rows of messages shown",
    "rows of project_pages shown",
    "rows of projects shown",
    "rows of sheets shown",
    "rows of whiteboards shown",
    "space_readable_by",
    "spaces listed in scope",
    "spaces_readable_by",
    "subject_visible_to page",
    "subject_visible_to record",
    "subject_visible_to sheet",
    "subject_visible_to task",
    "subject_visible_to whiteboard",
    "things seen in scope",
];

/// How many of a world's disagreements a failure lists.
const SHOWN: usize = 20;

/// Asked about an id under a kind it isn't: the answer is always no.
const NEVER: &str = "subject_visible_to under another kind";

fn from_environment(name: &str) -> Option<u64> {
    let value = std::env::var(name).ok()?;
    Some(
        value
            .parse()
            .unwrap_or_else(|_| panic!("{name} is a number, not {value:?}")),
    )
}

/// Checks the worlds of one seed. `VISIBILITY_ORACLE_WORLD` checks only
/// the world of that number, to replay a failure, and
/// `VISIBILITY_ORACLE_SEED_SHIFT` adds to every seed, to look at worlds
/// CI doesn't.
async fn agree(seed_number: u64) {
    let Some(database) = db(&format!("visibility_oracle_{seed_number}")).await else {
        return;
    };
    // Dropped when the test ends, however it ends. Not `finish`: two
    // hundred and fifty transactions of rolled-back writes bring the
    // autovacuum to this database, and a drop that can't stop it fails.
    let (pool, _, _dropped) = database.until_dropped();
    seed(&pool).await;
    let schema = sqlx::query_scalar::<_, String>("SELECT current_schema()::text")
        .fetch_one(&pool)
        .await
        .expect("the schema");
    let plain_role = row_rules_role(&pool, &schema).await;
    let shift = from_environment("VISIBILITY_ORACLE_SEED_SHIFT").unwrap_or(0);
    let seed_number = seed_number + shift;
    let mut worlds = Worlds::new(pool, plain_role, seed_number).await;

    let only = from_environment("VISIBILITY_ORACLE_WORLD");
    let count = from_environment("VISIBILITY_ORACLE_WORLDS").unwrap_or(WORLDS);
    let numbers = only.map_or(0..count, |world| world..world + 1);
    let mut failure = None;
    for number in numbers {
        let (disagreements, taken) = worlds.check(number).await;
        if disagreements.is_empty() {
            continue;
        }
        let (fewest, kept) = worlds.fewest(number, taken).await;
        let mut message = format!(
            "PostgreSQL and the model disagree in world {number} of seed {seed_number}.\n\
             After these changes to the seed's rows (the fewest that still disagree):\n"
        );
        for change in &kept {
            let _ = writeln!(message, "  {};", change.sql);
        }
        if kept.is_empty() {
            message.push_str("  (none: the seed's own rows are enough)\n");
        }
        message.push_str("they answer differently:\n");
        // One wrong clause shows for many pairs; the first of them say
        // which.
        for found in fewest.iter().take(SHOWN) {
            let says = |yes: bool| if yes { "yes" } else { "no" };
            let _ = writeln!(
                message,
                "  {}, {} for account {}: PostgreSQL says {}, the model says {}",
                found.asked,
                found.about,
                found.viewer,
                says(found.database),
                says(found.model),
            );
        }
        if fewest.len() > SHOWN {
            let _ = writeln!(message, "  and {} more", fewest.len() - SHOWN);
        }
        let _ = write!(
            message,
            "Replay it alone with VISIBILITY_ORACLE_WORLD={number} and this test's name"
        );
        if shift > 0 {
            let _ = write!(message, ", and VISIBILITY_ORACLE_SEED_SHIFT={shift}");
        }
        message.push('.');
        failure = Some(message);
        break;
    }
    let tally = std::mem::take(&mut worlds.tally);
    drop(worlds);
    if let Some(message) = failure {
        panic!("{message}");
    }
    // A full run only: a handful of worlds needn't reach everything.
    if only.is_none() && count >= WORLDS {
        reached_everything(&tally);
    }
}

/// The worlds were real ones: every kind of change was made, and every
/// question was answered yes for someone and no for someone.
fn reached_everything(tally: &Tally) {
    for kind in CHANGES {
        let taken = tally.changes.get(kind).map_or(0, |counts| counts.0);
        assert!(taken > 0, "no world made the change {kind:?}: {tally:#?}");
    }
    for kind in tally.changes.keys() {
        assert!(CHANGES.contains(kind), "{kind:?} isn't listed in CHANGES");
    }
    for question in QUESTIONS {
        let (yes, no) = tally.answers.get(question).copied().unwrap_or_default();
        assert!(
            yes > 0 && no > 0,
            "{question:?} was answered yes {yes} times and no {no} times: \
             the worlds no longer reach both"
        );
    }
    for (question, (yes, _)) in &tally.answers {
        if question == NEVER {
            assert_eq!(*yes, 0, "{NEVER:?} was answered yes");
        } else {
            assert!(
                QUESTIONS.contains(&question.as_str()),
                "{question:?} isn't listed in QUESTIONS"
            );
        }
    }
}

// Eight seeds, each its own test and database, so they run side by side
// and a failure names its seed.

#[tokio::test]
async fn postgresql_and_the_model_agree_on_the_worlds_of_seed_1() {
    agree(1).await;
}

#[tokio::test]
async fn postgresql_and_the_model_agree_on_the_worlds_of_seed_2() {
    agree(2).await;
}

#[tokio::test]
async fn postgresql_and_the_model_agree_on_the_worlds_of_seed_3() {
    agree(3).await;
}

#[tokio::test]
async fn postgresql_and_the_model_agree_on_the_worlds_of_seed_4() {
    agree(4).await;
}

#[tokio::test]
async fn postgresql_and_the_model_agree_on_the_worlds_of_seed_5() {
    agree(5).await;
}

#[tokio::test]
async fn postgresql_and_the_model_agree_on_the_worlds_of_seed_6() {
    agree(6).await;
}

#[tokio::test]
async fn postgresql_and_the_model_agree_on_the_worlds_of_seed_7() {
    agree(7).await;
}

#[tokio::test]
async fn postgresql_and_the_model_agree_on_the_worlds_of_seed_8() {
    agree(8).await;
}
