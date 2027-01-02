//! A page's first screen in one answer (`GET /api/v1/start`): every read in
//! it is the app's own, in the same bytes, and says nothing to anyone the
//! app's own reads wouldn't.

use std::collections::BTreeMap;

use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode, header},
};
use serde_json::{Value, json};
use tower::ServiceExt;

use crate::support::{
    app::{Browser, send},
    callers::Person,
    world::{Workspace, WorldBuilder},
};

/// What one page's answer held: each promised read, as the app names it,
/// with its status and body, or nothing when the promise wasn't kept.
type Answers = BTreeMap<String, Option<(StatusCode, Value)>>;

fn escaped(value: &str) -> String {
    url::form_urlencoded::byte_serialize(value.as_bytes()).collect()
}

async fn start(app: &axum::Router, browser: &Browser, path: &str, from: Option<&str>) -> Answers {
    let from = from.map_or(String::new(), |from| format!("&from={}", escaped(from)));
    let uri = format!("/api/v1/start?path={}{from}", escaped(path));
    let response = app
        .clone()
        .oneshot(browser.request("GET", &uri, None, Value::Null))
        .await
        .expect("response");
    assert_eq!(response.status(), StatusCode::OK, "{uri}");
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    let body = to_bytes(response.into_body(), 16_000_000)
        .await
        .expect("body");
    let text = String::from_utf8(body.to_vec()).expect("text");
    let mut lines = text
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).expect("each line is JSON"));
    let promise = lines.next().expect("a promise");
    let reads = promise["reads"].as_array().expect("reads");
    for read in reads {
        // Another workspace's answer must never be taken for this one's.
        let names_none = read[1].as_str().expect("path").starts_with("/api/v2/ops/");
        assert_eq!(names_none, read[3].is_string(), "{read}");
    }
    let names: Vec<String> = reads.iter().map(Value::to_string).collect();
    let mut answers: Answers = names.iter().map(|name| (name.clone(), None)).collect();
    assert_eq!(answers.len(), names.len(), "no read is promised twice");
    while let Some(head) = lines.next() {
        let name = &names[usize::try_from(head["read"].as_u64().expect("place")).expect("small")];
        let status = StatusCode::from_u16(
            u16::try_from(head["status"].as_u64().expect("status")).expect("small"),
        )
        .expect("a status");
        let body = lines.next().expect("a body follows its head");
        let before = answers.insert(name.clone(), Some((status, body)));
        assert!(matches!(before, Some(None)), "{name} answered twice");
    }
    answers
}

/// Leaves out what changes from one read to the next.
fn steady(mut value: Value) -> Value {
    fn walk(value: &mut Value) {
        match value {
            Value::Object(fields) => {
                for name in ["traceId", "serverTime", "generatedAt", "asOf", "now"] {
                    fields.remove(name);
                }
                fields.values_mut().for_each(walk);
            }
            Value::Array(items) => items.iter_mut().for_each(walk),
            _ => {}
        }
    }
    walk(&mut value);
    value
}

/// Asks for a read the way the app does when it has no answer for it.
async fn asked(app: &axum::Router, browser: &Browser, name: &str) -> (StatusCode, Value) {
    let read: Value = serde_json::from_str(name).expect("a read");
    let method = if read[0] == "GET" { "GET" } else { "POST" };
    send(
        app,
        browser.request(
            method,
            read[1].as_str().expect("path"),
            None,
            read[2].clone(),
        ),
    )
    .await
}

async fn world(name: &str) -> Option<Workspace> {
    WorldBuilder::default()
        .project("WORK")
        .person("lena", "member")
        .person("mara", "member")
        .person("noor", "member")
        .dm("lena", "mara")
        .build(name)
        .await
}

async fn say(world: &Workspace, person: &Person, conversation: &str, text: &str) {
    let (status, answer) = person
        .browser
        .op(
            &world.app,
            "message_send",
            json!({"conversationId": conversation, "text": text}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
}

#[tokio::test]
async fn a_page_opens_with_the_same_answers_as_the_apps_own_reads() {
    let Some(world) = world("start_same").await else {
        return;
    };
    let lena = &world.people["lena"];
    let space = world.project("WORK").to_owned();
    let dm = world.conversations["lena+mara"].clone();
    say(&world, lena, &dm, "the ferry leaves at nine").await;
    let (status, task) = lena
        .browser
        .op(
            &world.app,
            "task_create",
            json!({"projectId": space, "title": "Paint the hull"}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{task}");

    for path in [
        "/".to_owned(),
        "/w/-/inbox".to_owned(),
        format!("/w/-/dm/{dm}"),
        format!("/w/-/messages/{dm}"),
        format!("/w/-/s/{space}"),
        format!("/w/-/s/{space}/tasks"),
        format!("/w/-/s/{space}/tasks?view=board"),
        format!("/w/-/s/{space}/tasks?view=board&columnsBy=priority"),
        format!("/w/-/s/{space}/tasks?groupBy=priority&showDone=true"),
        format!("/w/-/s/{space}/docs"),
    ] {
        let answers = start(&world.app, &lena.browser, &path, None).await;
        assert!(answers.len() > 8, "{path} reads {}", answers.len());
        for (name, answer) in answers {
            let (status, body) = answer.unwrap_or_else(|| panic!("{path}: {name} came"));
            assert_eq!(status, StatusCode::OK, "{path}: {name} {body}");
            let own = asked(&world.app, &lena.browser, &name).await;
            assert_eq!(
                (status, steady(body)),
                (own.0, steady(own.1)),
                "{path}: {name}"
            );
        }
    }
    world.finish().await;
}

#[tokio::test]
async fn a_board_opens_the_way_the_person_left_it() {
    let Some(world) = world("start_left").await else {
        return;
    };
    let lena = &world.people["lena"];
    let space = world.project("WORK").to_owned();
    let path = format!("/w/-/s/{space}/tasks");
    let board = |answers: &Answers| {
        answers
            .keys()
            .any(|name| name.contains("work-items/board?"))
    };
    let (status, answer) = send(
        &world.app,
        lena.browser.request(
            "PUT",
            &format!("/api/v1/projects/{space}/navigation"),
            None,
            json!({
                "location": {"kind": "work_items"},
                "expectedVersion": 0,
                "filters": {"view": "board"},
            }),
        ),
    )
    .await;
    assert!(status.is_success(), "{answer}");
    assert!(board(&start(&world.app, &lena.browser, &path, None).await));
    let mara = &world.people["mara"];
    assert!(!board(&start(&world.app, &mara.browser, &path, None).await));
    world.finish().await;
}

#[tokio::test]
async fn a_page_opened_from_another_leaves_out_what_that_one_read() {
    let Some(world) = world("start_from").await else {
        return;
    };
    let lena = &world.people["lena"];
    let space = world.project("WORK").to_owned();
    let list = format!("/w/-/s/{space}/tasks");
    let docs = format!("/w/-/s/{space}/docs");
    let whole = start(&world.app, &lena.browser, &docs, None).await;
    let from = start(&world.app, &lena.browser, &docs, Some(&list)).await;
    let had = start(&world.app, &lena.browser, &list, None).await;
    assert!(from.keys().any(|name| name.contains("/ops/doc_list")));
    assert!(from.len() < whole.len());
    assert!(from.keys().all(|name| !had.contains_key(name)));
    world.finish().await;
}

#[tokio::test]
async fn a_page_that_isnt_theirs_says_nothing() {
    let Some(world) = world("start_private").await else {
        return;
    };
    let (lena, noor) = (&world.people["lena"], &world.people["noor"]);
    let dm = world.conversations["lena+mara"].clone();
    say(&world, lena, &dm, "the ferry leaves at nine").await;
    let path = format!("/w/-/dm/{dm}");

    // Someone outside the conversation, and the workspace's owner.
    for outsider in [noor, &world.owner] {
        for address in [path.clone(), format!("/w/-/messages/{dm}")] {
            let answers = start(&world.app, &outsider.browser, &address, None).await;
            let text = format!("{answers:?}");
            assert!(!text.contains("ferry"), "{text}");
            for (name, answer) in &answers {
                // The list of their own DMs, which names nobody else's.
                if name.contains(&dm) {
                    let (status, body) = answer.clone().unwrap_or_else(|| panic!("{name} came"));
                    let own = asked(&world.app, &outsider.browser, name).await;
                    assert_eq!((status, steady(body)), (own.0, steady(own.1)), "{name}");
                }
            }
            let timeline = answers
                .iter()
                .find(|(name, _)| name.contains("/timeline"))
                .and_then(|(_, answer)| answer.as_ref())
                .expect("the timeline is answered");
            assert_eq!(timeline.0, StatusCode::NOT_FOUND);
        }
    }

    // A workspace they aren't in: only who they are and their own spaces.
    let answers = start(&world.app, &noor.browser, "/w/somebody-elses/inbox", None).await;
    assert_eq!(answers.len(), 2, "{answers:?}");

    // Signed out: only that.
    let nobody = Request::builder()
        .uri(format!("/api/v1/start?path={}", escaped(&path)))
        .body(Body::empty())
        .expect("request");
    let response = world.app.clone().oneshot(nobody).await.expect("response");
    assert_eq!(response.status(), StatusCode::OK);
    let body = to_bytes(response.into_body(), 1_000_000)
        .await
        .expect("body");
    let text = String::from_utf8(body.to_vec()).expect("text");
    assert_eq!(text.lines().count(), 3, "{text}");
    assert!(text.starts_with(r#"{"reads":[["GET","/api/v1/auth/session"]]}"#));
    assert!(!text.contains(&dm));
    world.finish().await;
}

#[tokio::test]
async fn board_metadata_counts_unarchived_tasks_and_keeps_unused_choices() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .build("start_counts")
        .await
    else {
        return;
    };
    let space = world.project("WORK");
    let browser = &world.owner.browser;
    let (status, created) = browser
        .op(
            &world.app,
            "task_create_many",
            json!({
                "projectId": space, "createMissingLabels": true,
                "tasks": [
                    {"title": "Load cargo", "status": "Ready", "labels": ["Dock", "Morning"]},
                    {"title": "Inspect gate", "status": "Done", "labels": ["Dock"]},
                    {"title": "Old issue", "type": "Bug", "status": "Ready", "labels": ["Dock", "Old"]}
                ]
            }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{created}");
    let old = &created["tasks"][2];
    let (status, archived) = browser
        .op(
            &world.app,
            "task_archive",
            json!({"taskId": old["id"], "expectedVersion": old["version"]}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{archived}");

    let path = format!("/w/-/s/{space}/tasks?view=board");
    let answers = start(&world.app, browser, &path, None).await;
    let read = |tail: &str| {
        let path = format!("/api/v1/projects/{space}/{tail}");
        let key = json!(["GET", path]).to_string();
        let (status, body) = answers[&key].as_ref().expect("metadata answered");
        assert_eq!(*status, StatusCode::OK, "{body}");
        body
    };
    let workflow = read("work-item-workflow");
    let labels = read("labels");
    for (choices, name, expected) in [
        (&workflow["types"], "Task", 2),
        (&workflow["types"], "Bug", 0),
        (&workflow["statuses"], "Ready", 1),
        (&workflow["statuses"], "Done", 1),
        (&workflow["statuses"], "Backlog", 0),
        (&labels["labels"], "Dock", 2),
        (&labels["labels"], "Morning", 1),
        (&labels["labels"], "Old", 0),
    ] {
        let choice = choices
            .as_array()
            .expect("choices")
            .iter()
            .find(|choice| choice["name"] == name)
            .unwrap_or_else(|| panic!("missing {name} in {choices}"));
        assert_eq!(choice["taskCount"], expected, "{choice}");
    }
    world.finish().await;
}
