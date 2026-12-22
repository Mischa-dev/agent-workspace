//! AWD-348: `quick_search`, the one search behind the quick search window.
//! It finds chats, people, agents, tasks and docs by name and by the words
//! inside them, newer first, and shows nobody anything they can't open.

use axum::http::StatusCode;
use serde_json::{Value, json};
use uuid::Uuid;

use super::support::{
    app::send,
    callers::{Call, Caller, Person},
    world::WorldBuilder,
};

async fn op(app: &axum::Router, by: &Person, name: &str, input: Value) -> Value {
    let (status, answer) = send(
        app,
        by.browser.request(
            "POST",
            &format!("/api/v2/ops/{name}"),
            Some(&Uuid::now_v7().to_string()),
            input,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{name}: {answer}");
    answer["value"].clone()
}

async fn hits(app: &axum::Router, by: &Person, q: &str) -> Vec<Value> {
    op(app, by, "quick_search", json!({"q": q})).await["hits"]
        .as_array()
        .expect("hits")
        .clone()
}

async fn say(app: &axum::Router, who: &Person, conversation: &str, words: &str) -> String {
    let (status, sent) = send(
        app,
        who.browser.request(
            "POST",
            &format!("/api/v1/conversations/{conversation}/messages"),
            Some(&Uuid::now_v7().to_string()),
            json!({"content": {"version": 1, "nodes": [{"type": "text", "text": words}]}}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{sent}");
    sent["message"]["id"].as_str().expect("message").to_owned()
}

fn ids(hits: &[Value]) -> Vec<&str> {
    hits.iter()
        .map(|hit| hit["id"].as_str().expect("id"))
        .collect()
}

#[tokio::test]
async fn one_search_finds_every_kind_newest_first_and_nothing_private() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .person("lena", "member")
        .person("mara", "member")
        .person("nina", "member")
        .agent("rook", "member")
        .dm("lena", "mara")
        .build("awd348_quick_search")
        .await
    else {
        return;
    };
    let app = &world.app;
    let work = world.project("WORK");
    let (lena, mara, nina) = (
        &world.people["lena"],
        &world.people["mara"],
        &world.people["nina"],
    );
    let dm = world.conversations["lena+mara"].clone();
    // A word nothing else has; "deploy" is in it, so it is typed as it starts.
    let word = format!("zqdeploy{}", &Uuid::now_v7().simple().to_string()[24..]);

    let channel = op(
        app,
        lena,
        "channel_create",
        json!({"projectId": work, "name": format!("{word}-talk")}),
    )
    .await;
    let channel = channel["conversationId"]
        .as_str()
        .or_else(|| channel["id"].as_str())
        .unwrap_or_else(|| panic!("a channel's id: {channel}"))
        .to_owned();
    let page = |title: String, body: String| async move {
        op(
            app,
            lena,
            "page_create",
            json!({"projectId": work, "title": title, "body": body}),
        )
        .await
    };
    let id_of = |made: &Value| {
        ["pageId", "id"]
            .iter()
            .find_map(|key| made[*key].as_str().or_else(|| made["page"][*key].as_str()))
            .unwrap_or_else(|| panic!("an id: {made}"))
            .to_owned()
    };
    let old = id_of(&page(format!("{word} plan"), format!("{word} {word} {word}")).await);
    let new = id_of(&page(format!("{word} steps"), format!("How to {word}.")).await);
    sqlx::query(
        "UPDATE project_pages SET updated_at = now() - interval '200 days' WHERE id = $1::uuid",
    )
    .bind(&old)
    .execute(world.pool())
    .await
    .expect("an old page");
    let said = say(app, mara, &channel, &format!("The {word} went out")).await;
    let whispered = say(app, mara, &dm, &format!("Our own {word} secret")).await;

    // Typed only as far as its first letters, and all of it.
    for typed in [&word[..6], word.as_str()] {
        let found = hits(app, lena, typed).await;
        let order = ids(&found);
        for id in [&channel, &old, &new, &said, &whispered] {
            assert_eq!(
                order.iter().filter(|listed| *listed == id).count(),
                1,
                "{typed}: {id} once in {found:?}"
            );
        }
        let at = |id: &str| order.iter().position(|listed| *listed == id).expect("id");
        assert!(at(&new) < at(&old), "newer first: {found:?}");
        assert!(at(&new) < at(&said), "a name before a mention: {found:?}");
        assert!(at(&said) < order.len(), "{found:?}");
    }
    let found = hits(app, lena, &word).await;
    let message = found
        .iter()
        .find(|hit| hit["id"] == said.as_str())
        .expect("the message");
    assert!(
        message["path"]
            .as_str()
            .is_some_and(|path| path.contains(&channel) && path.ends_with(&said)),
        "{message}"
    );
    assert!(
        message["snippet"]
            .as_str()
            .is_some_and(|text| text.contains("**")),
        "{message}"
    );

    // Someone outside the DM finds the rest, and nothing of the DM.
    let theirs = hits(app, nina, &word).await;
    assert!(ids(&theirs).contains(&said.as_str()), "{theirs:?}");
    assert!(!ids(&theirs).contains(&whispered.as_str()), "{theirs:?}");
    assert!(!format!("{theirs:?}").contains("Our own"), "{theirs:?}");

    // People by name: the one you have a DM with is that DM, once.
    let found = hits(app, lena, "mara").await;
    assert_eq!(found[0]["kind"], "dm", "{found:?}");
    assert_eq!(found[0]["id"], dm.as_str(), "{found:?}");
    assert_eq!(found[0]["accountId"], json!(mara.actor), "{found:?}");
    assert!(
        !found
            .iter()
            .any(|hit| hit["kind"] == "person" && hit["id"] == json!(mara.actor)),
        "{found:?}"
    );
    let found = hits(app, nina, "mara").await;
    assert_eq!(found[0]["kind"], "person", "{found:?}");
    // An agent is found the same way.
    let found = hits(app, lena, "rook").await;
    assert_eq!(found[0]["kind"], "person", "{found:?}");
    assert_eq!(
        found[0]["id"],
        json!(world.agents["rook"].actor),
        "{found:?}"
    );

    // Names as they are written, with the sign in front.
    let found = hits(app, nina, "@mara").await;
    assert_eq!(found[0]["id"], json!(mara.actor), "{found:?}");
    let found = hits(app, lena, "@mara").await;
    assert_eq!(found[0]["id"], dm.as_str(), "{found:?}");
    let found = hits(app, lena, &format!("#{word}")).await;
    assert!(ids(&found).contains(&channel.as_str()), "{found:?}");

    // The grammar narrows it, and a filter half typed finds nothing yet.
    let found = hits(app, lena, &format!("{word} from:@mara is:dm")).await;
    assert_eq!(ids(&found), [whispered.as_str()], "{found:?}");
    assert!(hits(app, lena, "is:").await.is_empty());
    // Asked for records alone, a page's row in the Pages list is found: no
    // page is there to be found in its place.
    let found = hits(app, lena, &format!("kind:record {word}")).await;
    assert!(ids(&found).contains(&new.as_str()), "{found:?}");
    assert!(found.iter().all(|hit| hit["kind"] == "record"), "{found:?}");
    let found = hits(app, nina, "is:dm from:@mara").await;
    assert!(found.is_empty(), "{found:?}");

    // An agent finds what it can read, through its tool.
    let (_, tool) = world.agents["rook"]
        .call(
            app,
            Call::Tool {
                name: "tool_run",
                arguments: json!({"name": "quick_search", "arguments": {"q": word}}),
            },
        )
        .await;
    let tool = tool.to_string();
    assert!(tool.contains(&said), "{tool}");
    assert!(!tool.contains(&whispered), "{tool}");
    world.finish().await;
}

/// A word in more messages than one search weighs up, all newer and in a
/// conversation the searcher isn't in, doesn't hide the searcher's own.
#[tokio::test]
async fn others_messages_never_use_up_the_newest() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .person("lena", "member")
        .person("mara", "member")
        .person("nina", "member")
        .dm("lena", "mara")
        .dm("mara", "nina")
        .build("awd348_newest")
        .await
    else {
        return;
    };
    let app = &world.app;
    let (lena, mara) = (&world.people["lena"], &world.people["mara"]);
    let (hers, others) = (
        world.conversations["lena+mara"].clone(),
        world.conversations["mara+nina"].clone(),
    );
    let mine = say(app, lena, &hers, "the zqcommon word").await;
    let copied = say(app, mara, &others, "the zqcommon word").await;
    let mut tx = world.pool().begin().await.expect("begin");
    sqlx::query("ALTER TABLE messages DISABLE TRIGGER USER")
        .execute(&mut *tx)
        .await
        .expect("no triggers");
    // Copies of the one message, whatever its columns are.
    let columns = sqlx::query_scalar::<_, String>(
        "SELECT string_agg(quote_ident(column_name), ', ') FROM information_schema.columns \
         WHERE table_schema = current_schema() AND table_name = 'messages' \
           AND is_generated = 'NEVER' AND column_name <> 'id'",
    )
    .fetch_one(&mut *tx)
    .await
    .expect("columns");
    // Made after the searcher's own message, so all of them are newer.
    sqlx::query(&format!(
        "INSERT INTO messages (id, {columns}) \
         SELECT ('ffffffff' || substr(gen_random_uuid()::text, 9))::uuid, {columns} \
         FROM messages, generate_series(1, 6000) WHERE id = $1::uuid"
    ))
    .bind(&copied)
    .execute(&mut *tx)
    .await
    .expect("many messages");
    sqlx::query("ALTER TABLE messages ENABLE TRIGGER USER")
        .execute(&mut *tx)
        .await
        .expect("triggers");
    tx.commit().await.expect("commit");
    let found = hits(app, lena, "zqcommon").await;
    assert_eq!(ids(&found), [mine.as_str()], "{found:?}");
    world.finish().await;
}

/// A question finds a page that shares none of its words, and the answer
/// links it. What the asker can't open stays out of the answer and out of
/// what's related.
#[tokio::test]
async fn an_answer_is_found_by_meaning_and_links_its_sources() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .project("SECRET")
        .person("lena", "member")
        .build("awd348_meaning")
        .await
    else {
        return;
    };
    let app = &world.app;
    let lena = &world.people["lena"];
    sqlx::query("DELETE FROM project_memberships WHERE project_id = $1::uuid AND actor_id = $2")
        .bind(world.project("SECRET"))
        .bind(lena.actor)
        .execute(world.pool())
        .await
        .expect("lena isn't in SECRET");
    for (space, title, body) in [
        ("WORK", "The palette", "Warm greys and one green."),
        ("SECRET", "Vault palette", "Ultraviolet, tell nobody."),
    ] {
        let _ = op(
            app,
            &world.owner,
            "page_create",
            json!({"projectId": world.project(space), "title": title, "body": body}),
        )
        .await;
    }
    let _ = op(
        app,
        &world.owner,
        "setting_update",
        json!({"key": "ai.provider", "scope": "workspace", "value": "fake"}),
    )
    .await;
    let question = json!({"question": "Which colours did we pick?"});
    let answer = op(app, lena, "search_answer", question).await;
    let text = answer.to_string();
    assert!(text.contains("Warm greys"), "{answer}");
    assert_eq!(answer["sources"][0]["title"], "The palette", "{answer}");
    // The page itself, not its row in the project's list of pages.
    assert_eq!(answer["sources"][0]["kind"], "page", "{answer}");
    assert!(
        answer["sources"][0]["url"]
            .as_str()
            .is_some_and(|url| url.contains("/docs/") || url.contains("/pages/")),
        "{answer}"
    );
    assert!(
        !text.contains("Vault") && !text.contains("Ultraviolet"),
        "{answer}"
    );
    world.finish().await;
}
