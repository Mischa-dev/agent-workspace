//! Where docs sit stays a tree, whoever writes the row (AWD-243).
//!
//! The Docs rule is read up from one doc (`doc_open_to`) and down from the
//! top for a whole space (`doc_hidden`, which the row rules use). On a loop,
//! or below the depth both stop at, the two give different answers, which
//! the visibility oracle found. The app's moves check before they write;
//! this is the table refusing the same rows from anyone else.

use sqlx::PgPool;
use uuid::Uuid;

use super::support::{db::db, visibility_worlds::seed};

/// The longest chain of places the table takes, top to bottom.
const DEEPEST: u128 = 32;

struct Tree {
    pool: PgPool,
    workspace: Uuid,
    space: Uuid,
}

fn thing(number: u128) -> Uuid {
    Uuid::from_u128(0x7000_0000 + number)
}

impl Tree {
    /// Puts `thing` under `parent`, or moves it there. The constraint that
    /// refused it, if one did.
    async fn place(&self, thing: Uuid, parent: Option<Uuid>) -> Result<(), String> {
        sqlx::query(
            "INSERT INTO doc_places (thing_id, thing_kind, workspace_id, space_id, parent_id) \
             VALUES ($1, 'folder', $2, $3, $4) \
             ON CONFLICT (thing_id) DO UPDATE SET parent_id = EXCLUDED.parent_id",
        )
        .bind(thing)
        .bind(self.workspace)
        .bind(self.space)
        .bind(parent)
        .execute(&self.pool)
        .await
        .map(|_| ())
        .map_err(|error| {
            let refused = error
                .as_database_error()
                .unwrap_or_else(|| panic!("not the database's refusal: {error}"));
            assert_eq!(
                refused.code().as_deref(),
                Some("23514"),
                "refused as a broken check: {error}"
            );
            refused
                .constraint()
                .unwrap_or_else(|| panic!("a refusal that names no constraint: {error}"))
                .to_owned()
        })
    }
}

#[tokio::test]
async fn a_doc_never_sits_inside_itself_or_deeper_than_the_rules_read() {
    let Some(database) = db("doc_places_tree").await else {
        return;
    };
    seed(&database.pool).await;
    let (space, workspace) = sqlx::query_as::<_, (Uuid, Uuid)>(
        "SELECT id, organization_id FROM projects ORDER BY id LIMIT 1",
    )
    .fetch_one(&database.pool)
    .await
    .expect("a space");
    let tree = Tree {
        pool: database.pool.clone(),
        workspace,
        space,
    };
    let tree_refuses = Err("doc_places_tree".to_owned());
    let depth_refuses = Err("doc_places_depth".to_owned());

    // Three in a row: the top can't go under the bottom, or the middle
    // under the bottom.
    let (top, middle, bottom) = (thing(1), thing(2), thing(3));
    assert_eq!(tree.place(top, None).await, Ok(()));
    assert_eq!(tree.place(middle, Some(top)).await, Ok(()));
    assert_eq!(tree.place(bottom, Some(middle)).await, Ok(()));
    assert_eq!(tree.place(top, Some(bottom)).await, tree_refuses);
    assert_eq!(tree.place(middle, Some(bottom)).await, tree_refuses);
    // A move that keeps it a tree is taken.
    assert_eq!(tree.place(bottom, Some(top)).await, Ok(()));

    // A thing may be placed under one that has no place yet. That one
    // can't then be put under it.
    let (first, later) = (thing(10), thing(11));
    assert_eq!(tree.place(first, Some(later)).await, Ok(()));
    assert_eq!(tree.place(later, Some(first)).await, tree_refuses);
    assert_eq!(tree.place(later, None).await, Ok(()));

    // A chain as long as the limit is taken; one more place isn't.
    let chain = |number: u128| thing(100 + number);
    assert_eq!(tree.place(chain(1), None).await, Ok(()));
    for number in 2..=DEEPEST {
        assert_eq!(
            tree.place(chain(number), Some(chain(number - 1))).await,
            Ok(()),
            "place {number} of the chain"
        );
    }
    assert_eq!(
        tree.place(chain(DEEPEST + 1), Some(chain(DEEPEST))).await,
        depth_refuses
    );
    // What sits under a thing moves with it: two in a row fit under the
    // place two from the end, and not under the one after it.
    let (pair, under_pair) = (thing(200), thing(201));
    assert_eq!(tree.place(pair, None).await, Ok(()));
    assert_eq!(tree.place(under_pair, Some(pair)).await, Ok(()));
    assert_eq!(
        tree.place(pair, Some(chain(DEEPEST - 1))).await,
        depth_refuses
    );
    assert_eq!(tree.place(pair, Some(chain(DEEPEST - 2))).await, Ok(()));

    // Both rules still answer for the deepest place, and the same.
    let agree = sqlx::query_scalar::<_, bool>(
        "SELECT doc_open_to($1, $2) AND NOT EXISTS (SELECT 1 FROM doc_hidden($2) hidden WHERE hidden = $1)",
    )
    .bind(under_pair)
    .bind(Uuid::nil())
    .fetch_one(&tree.pool)
    .await
    .expect("ask both rules");
    assert!(
        agree,
        "the deepest place the table takes is open by both rules"
    );

    // Restricting a place isn't a move, and is never looked at.
    sqlx::query("UPDATE doc_places SET restricted = true WHERE thing_id = $1")
        .bind(under_pair)
        .execute(&tree.pool)
        .await
        .expect("restrict the deepest place");

    drop(tree);
    database.finish().await;
}
