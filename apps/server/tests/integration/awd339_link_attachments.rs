//! AWD-339: external links attached to messages, tasks and pages. The silent
//! failures: a link in a DM read by someone outside it, a viewer changing a
//! task's links, a retried send attaching twice, an address rewritten on the
//! way in, and search finding a link its reader can't see.

use axum::http::StatusCode;
use serde_json::{Value, json};

use super::support::{
    app::send,
    callers::{Call, Caller},
    world::{Workspace, WorldBuilder},
};

async fn agent(world: &Workspace, who: &str, name: &'static str, arguments: Value) -> Value {
    world.agents[who]
        .call(&world.app, Call::Tool { name, arguments })
        .await
        .1
}

async fn channel(world: &Workspace, name: &str) -> String {
    let (status, channel) = send(
        &world.app,
        world.owner.browser.request(
            "POST",
            &format!("/api/v1/projects/{}/channels", world.project("WORK")),
            Some(&format!("channel-{name}")),
            json!({ "name": name }),
        ),
    )
    .await;
    assert!(status.is_success(), "{channel}");
    channel["conversation"]["id"]
        .as_str()
        .or_else(|| channel["id"].as_str())
        .expect("channel")
        .to_owned()
}

fn urls(links: &Value) -> Vec<String> {
    links
        .as_array()
        .unwrap_or_else(|| panic!("links in {links}"))
        .iter()
        .map(|link| link["url"].as_str().expect("url").to_owned())
        .collect()
}

fn hits_of(found: &Value, kind: &str) -> usize {
    found["value"]["results"]
        .as_array()
        .unwrap_or_else(|| panic!("results in {found}"))
        .iter()
        .filter(|hit| hit["kind"] == kind)
        .count()
}

#[tokio::test]
async fn links_go_out_with_a_message_once_and_as_written() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .agent("rook", "member")
        .build("awd339_message_links")
        .await
    else {
        return;
    };
    let general = channel(&world, "links-general").await;
    let address = "https://docs.example.com/Plan?view=board&q=a%20b#section-2";
    let message = json!({
        "conversationId": general,
        "text": "The plan",
        "clientRequestId": "plan-1",
        "links": [
            {"url": address, "title": "  Quarter plan  "},
            {"url": "example.org/status"},
        ],
    });
    let sent = agent(&world, "rook", "message_send", message.clone()).await;
    assert_eq!(sent["outcome"], "ok", "{sent}");
    let message_id = sent["value"]["messageId"]
        .as_str()
        .expect("message")
        .to_owned();

    // The query and fragment are kept, a bare address becomes https, the
    // title is trimmed and the host is the one the link really goes to.
    let listed = agent(
        &world,
        "rook",
        "link_attachment_list",
        json!({"messageId": message_id}),
    )
    .await;
    assert_eq!(listed["outcome"], "ok", "{listed}");
    let links = &listed["value"]["links"];
    assert_eq!(
        urls(links),
        vec![address.to_owned(), "https://example.org/status".to_owned()]
    );
    assert_eq!(links[0]["title"], "Quarter plan", "{links}");
    assert_eq!(links[0]["host"], "docs.example.com", "{links}");
    assert!(links[1]["title"].is_null(), "{links}");

    // A retry with the same request id attaches nothing more; the same id
    // with other links is refused.
    let again = agent(&world, "rook", "message_send", message).await;
    assert_eq!(again["outcome"], "ok", "{again}");
    assert_eq!(again["value"]["messageId"], json!(message_id), "{again}");
    let other = agent(
        &world,
        "rook",
        "message_send",
        json!({"conversationId": general, "text": "The plan", "clientRequestId": "plan-1",
               "links": [{"url": "https://example.net"}]}),
    )
    .await;
    assert_eq!(other["outcome"], "conflict", "{other}");
    let stored = sqlx::query_scalar::<_, i64>(
        "SELECT count(*) FROM link_attachments WHERE message_id = $1::uuid",
    )
    .bind(&message_id)
    .fetch_one(world.pool())
    .await
    .expect("count");
    assert_eq!(stored, 2);

    // Readers see the links on the message, in both reads. message_list
    // shows a message once every write here that began before it has
    // finished: the one refused above ends a moment after its answer.
    let mut read = json!({});
    let mut mine = None;
    for _ in 0..200 {
        read = agent(
            &world,
            "rook",
            "message_list",
            json!({"spaceId": world.project("WORK"), "conversationId": general}),
        )
        .await;
        assert_eq!(read["outcome"], "ok", "{read}");
        mine = read["value"]["messages"]
            .as_array()
            .expect("messages")
            .iter()
            .find(|item| item["id"] == json!(message_id))
            .cloned();
        if mine.is_some() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    let mine = mine.unwrap_or_else(|| panic!("the message in {read}"));
    assert_eq!(urls(&mine["links"]).len(), 2, "{mine}");
    let opened = agent(
        &world,
        "rook",
        "conversation_get",
        json!({"conversationId": general}),
    )
    .await;
    assert!(
        opened.to_string().contains("docs.example.com"),
        "conversation_get shows the links: {opened}"
    );

    // Links alone make a message; a bad address sends nothing.
    let bare = agent(
        &world,
        "rook",
        "message_send",
        json!({"conversationId": general, "links": [{"url": "http://intranet.local:8080/x"}]}),
    )
    .await;
    assert_eq!(bare["outcome"], "ok", "{bare}");
    for refused in [
        "javascript:alert(1)",
        "ftp://example.com/file",
        "https://user:secret@example.com/",
        "file:///etc/passwd",
        "https://",
    ] {
        let answer = agent(
            &world,
            "rook",
            "message_send",
            json!({"conversationId": general, "text": "no", "links": [{"url": refused}]}),
        )
        .await;
        assert_eq!(answer["outcome"], "invalid_request", "{refused}: {answer}");
    }

    // The person who sent it can take a link off; it isn't anyone else's.
    let first = links[0]["id"].as_str().expect("link id").to_owned();
    let (status, taken) = world
        .owner
        .browser
        .op(
            &world.app,
            "link_attachment_remove",
            json!({"linkId": first}),
        )
        .await;
    assert_ne!(
        status,
        StatusCode::OK,
        "only its sender removes it: {taken}"
    );
    let removed = agent(
        &world,
        "rook",
        "link_attachment_remove",
        json!({"linkId": first}),
    )
    .await;
    assert_eq!(removed["outcome"], "ok", "{removed}");
    let left = agent(
        &world,
        "rook",
        "link_attachment_list",
        json!({"messageId": message_id}),
    )
    .await;
    assert_eq!(urls(&left["value"]["links"]).len(), 1, "{left}");
    world.finish().await;
}

#[tokio::test]
async fn a_link_in_a_dm_stays_with_its_members() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .person("lena", "member")
        .person("mara", "member")
        .agent("rook", "member")
        .dm("lena", "mara")
        .build("awd339_dm_links")
        .await
    else {
        return;
    };
    let dm = world.conversations["lena+mara"].clone();
    let (status, sent) = world.people["lena"]
        .browser
        .op(
            &world.app,
            "message_send",
            json!({"conversationId": dm, "text": "Our secret",
                   "links": [{"url": "https://private.example.com/zephyrine", "title": "Zephyrine notes"}]}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{sent}");
    let message_id = sent["messageId"]
        .as_str()
        .or_else(|| sent["message"]["id"].as_str())
        .unwrap_or_else(|| panic!("message id in {sent}"))
        .to_owned();
    let link_id = sqlx::query_scalar::<_, uuid::Uuid>(
        "SELECT id FROM link_attachments WHERE message_id = $1::uuid",
    )
    .bind(&message_id)
    .fetch_one(world.pool())
    .await
    .expect("link");

    // Mara, in the DM, reads it.
    let (status, read) = world.people["mara"]
        .browser
        .op(
            &world.app,
            "link_attachment_get",
            json!({"linkId": link_id}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{read}");
    assert_eq!(read["host"], "private.example.com", "{read}");

    // The agent and the workspace's owner, outside it, can't by any read.
    for (name, arguments) in [
        ("link_attachment_get", json!({"linkId": link_id})),
        ("link_attachment_list", json!({"messageId": message_id})),
        ("link_attachment_list", json!({"conversationId": dm})),
    ] {
        let answer = agent(&world, "rook", name, arguments.clone()).await;
        assert_ne!(answer["outcome"], "ok", "{name} {arguments}: {answer}");
        let (status, answer) = world.owner.browser.op(&world.app, name, arguments).await;
        assert_ne!(status, StatusCode::OK, "{name}: {answer}");
        assert!(!answer.to_string().contains("zephyrine"), "{answer}");
    }
    let removed = agent(
        &world,
        "rook",
        "link_attachment_remove",
        json!({"linkId": link_id}),
    )
    .await;
    assert_ne!(removed["outcome"], "ok", "{removed}");

    // Search finds it for no one outside the DM.
    let found = agent(
        &world,
        "rook",
        "workspace_search",
        json!({"query": "zephyrine", "kinds": ["links"]}),
    )
    .await;
    assert_eq!(found["outcome"], "ok", "{found}");
    assert_eq!(hits_of(&found, "link"), 0, "{found}");
    world.finish().await;
}

#[tokio::test]
async fn task_links_follow_the_task_permissions() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .person("vic", "viewer")
        .agent("rook", "member")
        .build("awd339_task_links")
        .await
    else {
        return;
    };
    let made = agent(
        &world,
        "rook",
        "task_create",
        json!({"spaceId": world.project("WORK"), "title": "Ship the plan",
               "clientRequestId": "task-plan"}),
    )
    .await;
    assert_eq!(made["outcome"], "ok", "{made}");
    let task = made["value"]["taskId"]
        .as_str()
        .unwrap_or_else(|| panic!("task id in {made}"))
        .to_owned();

    let added = agent(
        &world,
        "rook",
        "link_attachment_add",
        json!({"taskId": task, "url": "https://tracker.example.com/board?id=7#top",
               "title": "Quillboard tracker"}),
    )
    .await;
    assert_eq!(added["outcome"], "ok", "{added}");
    let link_id = added["value"]["link"]["id"]
        .as_str()
        .expect("id")
        .to_owned();
    assert_eq!(added["value"]["link"]["taskId"], json!(task), "{added}");

    // The same address again answers the link it has.
    let twice = agent(
        &world,
        "rook",
        "link_attachment_add",
        json!({"taskId": task, "url": "https://tracker.example.com/board?id=7#top"}),
    )
    .await;
    assert_eq!(twice["outcome"], "ok", "{twice}");
    assert_eq!(twice["value"]["alreadyAttached"], true, "{twice}");
    assert_eq!(twice["value"]["link"]["id"], json!(link_id), "{twice}");

    // A viewer reads the links but can't change them.
    let (status, listed) = world.people["vic"]
        .browser
        .op(&world.app, "link_attachment_list", json!({"taskId": task}))
        .await;
    assert_eq!(status, StatusCode::OK, "{listed}");
    assert_eq!(urls(&listed["links"]).len(), 1, "{listed}");
    let (status, refused) = world.people["vic"]
        .browser
        .op(
            &world.app,
            "link_attachment_add",
            json!({"taskId": task, "url": "https://example.com/viewer"}),
        )
        .await;
    assert_ne!(status, StatusCode::OK, "{refused}");
    let (status, refused) = world.people["vic"]
        .browser
        .op(
            &world.app,
            "link_attachment_remove",
            json!({"linkId": link_id}),
        )
        .await;
    assert_ne!(status, StatusCode::OK, "{refused}");

    // A comment's links show with the task's own.
    let commented = agent(
        &world,
        "rook",
        "task_comment_create",
        json!({"taskId": task, "text": "Spec", "links": [{"url": "https://spec.example.com/v2"}]}),
    )
    .await;
    assert_eq!(commented["outcome"], "ok", "{commented}");
    let opened = agent(&world, "rook", "task_get", json!({"taskId": task})).await;
    assert_eq!(opened["outcome"], "ok", "{opened}");
    assert!(
        opened.to_string().contains("tracker.example.com")
            && opened.to_string().contains("spec.example.com"),
        "task_get shows the task's and its comments' links: {opened}"
    );
    let listed = agent(
        &world,
        "rook",
        "link_attachment_list",
        json!({"taskId": task}),
    )
    .await;
    assert_eq!(urls(&listed["value"]["links"]).len(), 2, "{listed}");

    // Search finds it by title for someone who can see the task.
    let found = agent(
        &world,
        "rook",
        "workspace_search",
        json!({"query": "quillboard"}),
    )
    .await;
    assert_eq!(found["outcome"], "ok", "{found}");
    assert_eq!(hits_of(&found, "link"), 1, "{found}");

    // An editor takes it off; it is gone from the list and from search.
    let removed = agent(
        &world,
        "rook",
        "link_attachment_remove",
        json!({"linkId": link_id}),
    )
    .await;
    assert_eq!(removed["outcome"], "ok", "{removed}");
    assert_eq!(removed["value"]["removed"], true, "{removed}");
    let listed = agent(
        &world,
        "rook",
        "link_attachment_list",
        json!({"taskId": task}),
    )
    .await;
    assert_eq!(urls(&listed["value"]["links"]).len(), 1, "{listed}");
    let found = agent(
        &world,
        "rook",
        "workspace_search",
        json!({"query": "quillboard"}),
    )
    .await;
    assert_eq!(hits_of(&found, "link"), 0, "{found}");
    world.finish().await;
}

#[tokio::test]
async fn page_links_are_added_listed_and_removed() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .agent("rook", "member")
        .build("awd339_page_links")
        .await
    else {
        return;
    };
    let page = agent(
        &world,
        "rook",
        "page_create",
        json!({"spaceId": "WORK", "title": "Runbook", "body": "Steps"}),
    )
    .await;
    assert_eq!(page["outcome"], "ok", "{page}");
    let page_id = page["value"]["id"].as_str().expect("page").to_owned();
    let (status, added) = world
        .owner
        .browser
        .op(
            &world.app,
            "link_attachment_add",
            json!({"pageId": page_id, "url": "HTTPS://Dashboard.Example.com/x?a=1",
                   "title": "Dashboard"}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{added}");
    assert_eq!(added["link"]["host"], "dashboard.example.com", "{added}");
    assert_eq!(
        added["link"]["url"], "https://dashboard.example.com/x?a=1",
        "{added}"
    );
    let listed = agent(
        &world,
        "rook",
        "link_attachment_list",
        json!({"pageId": page_id}),
    )
    .await;
    assert_eq!(listed["outcome"], "ok", "{listed}");
    assert_eq!(urls(&listed["value"]["links"]).len(), 1, "{listed}");
    // The shortest address the checks accept is kept too (an intranet host).
    let short = agent(
        &world,
        "rook",
        "link_attachment_add",
        json!({"pageId": page_id, "url": "http://a"}),
    )
    .await;
    assert_eq!(short["outcome"], "ok", "{short}");
    assert_eq!(short["value"]["link"]["url"], "http://a/", "{short}");
    let removed = agent(
        &world,
        "rook",
        "link_attachment_remove",
        json!({"linkId": short["value"]["link"]["id"]}),
    )
    .await;
    assert_eq!(removed["outcome"], "ok", "{removed}");
    let link = added["link"]["id"].as_str().expect("id").to_owned();
    let removed = agent(
        &world,
        "rook",
        "link_attachment_remove",
        json!({"linkId": link}),
    )
    .await;
    assert_eq!(removed["outcome"], "ok", "{removed}");
    let listed = agent(
        &world,
        "rook",
        "link_attachment_list",
        json!({"pageId": page_id}),
    )
    .await;
    assert_eq!(listed["value"]["links"], json!([]), "{listed}");
    world.finish().await;
}

async fn link_spaces(world: &Workspace, url: &str) -> Vec<String> {
    sqlx::query_scalar::<_, Option<uuid::Uuid>>(
        "SELECT space_id FROM link_attachments WHERE url = $1 AND removed_at IS NULL",
    )
    .bind(url)
    .fetch_all(world.pool())
    .await
    .expect("link spaces")
    .into_iter()
    .map(|space| space.map(|space| space.to_string()).unwrap_or_default())
    .collect()
}

#[tokio::test]
async fn links_go_with_a_page_or_task_moved_to_another_space() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .project("TEAM")
        .agent("rook", "admin")
        .build("awd339_links_move")
        .await
    else {
        return;
    };
    let work = world.project("WORK").to_owned();
    let team = world.project("TEAM").to_owned();

    // A page with a link, moved: the link stays on it, in its new space.
    let page = agent(
        &world,
        "rook",
        "page_create",
        json!({"spaceId": work, "title": "Runbook", "body": "Steps"}),
    )
    .await;
    assert_eq!(page["outcome"], "ok", "{page}");
    let page_id = page["value"]["id"].as_str().expect("page").to_owned();
    let page_url = "https://dashboard.example.com/runbook";
    let added = agent(
        &world,
        "rook",
        "link_attachment_add",
        json!({"pageId": page_id, "url": page_url}),
    )
    .await;
    assert_eq!(added["outcome"], "ok", "{added}");
    let version = agent(&world, "rook", "page_get", json!({"pageId": page_id})).await;
    let version = version["value"]["page"]["version"]
        .as_i64()
        .or_else(|| version["value"]["version"].as_i64())
        .unwrap_or_else(|| panic!("page version in {version}"));
    let moved = agent(
        &world,
        "rook",
        "page_move",
        json!({"pageId": page_id, "toSpaceId": team, "expectedVersion": version}),
    )
    .await;
    assert_eq!(moved["outcome"], "ok", "{moved}");
    assert_eq!(link_spaces(&world, page_url).await, vec![team.clone()]);
    let listed = agent(
        &world,
        "rook",
        "link_attachment_list",
        json!({"pageId": page_id}),
    )
    .await;
    assert_eq!(urls(&listed["value"]["links"]), vec![page_url], "{listed}");

    // A task with a link and a comment carrying one, moved: both follow
    // it to the task made in the new space.
    let made = agent(
        &world,
        "rook",
        "task_create",
        json!({"spaceId": work, "title": "Ship the plan", "clientRequestId": "move-task"}),
    )
    .await;
    assert_eq!(made["outcome"], "ok", "{made}");
    let task = made["value"]["taskId"].as_str().expect("task").to_owned();
    let task_url = "https://tracker.example.com/board?id=7";
    let comment_url = "https://notes.example.com/plan#risks";
    let added = agent(
        &world,
        "rook",
        "link_attachment_add",
        json!({"taskId": task, "url": task_url}),
    )
    .await;
    assert_eq!(added["outcome"], "ok", "{added}");
    let commented = agent(
        &world,
        "rook",
        "task_comment_create",
        json!({"taskId": task, "text": "Risks are here.", "links": [{"url": comment_url}],
               "clientRequestId": "move-comment"}),
    )
    .await;
    assert_eq!(commented["outcome"], "ok", "{commented}");
    // Found by search, a comment's link opens its task, not its comments
    // conversation as if it were a channel.
    let found = agent(
        &world,
        "rook",
        "workspace_search",
        json!({"query": "notes.example.com", "kinds": ["links"]}),
    )
    .await;
    let hit = found["value"]["results"]
        .as_array()
        .and_then(|hits| hits.iter().find(|hit| hit["kind"] == "link"))
        .unwrap_or_else(|| panic!("the comment's link in {found}"))
        .clone();
    let url = hit["url"].as_str().expect("url");
    assert!(url.contains(&task), "opens the task: {hit}");
    assert!(!url.contains("/channels/"), "{hit}");
    let previewed = agent(
        &world,
        "rook",
        "task_move",
        json!({"taskId": task, "toSpaceId": team, "preview": true}),
    )
    .await;
    assert_eq!(previewed["outcome"], "ok", "{previewed}");
    let snapshot = previewed["value"]["preview"]["snapshot"].clone();
    let moved = agent(
        &world,
        "rook",
        "task_move",
        json!({"taskId": task, "toSpaceId": team, "snapshot": snapshot,
               "leaveUnresolved": true, "clientRequestId": "move-it"}),
    )
    .await;
    assert_eq!(moved["outcome"], "ok", "{moved}");
    let new_task = moved["value"]["moved"][0]["id"]
        .as_str()
        .expect("new task")
        .to_owned();
    assert_eq!(link_spaces(&world, task_url).await, vec![team.clone()]);
    assert_eq!(link_spaces(&world, comment_url).await, vec![team.clone()]);
    let listed = agent(
        &world,
        "rook",
        "link_attachment_list",
        json!({"taskId": new_task}),
    )
    .await;
    assert_eq!(listed["outcome"], "ok", "{listed}");
    assert_eq!(
        urls(&listed["value"]["links"]),
        vec![task_url, comment_url],
        "the task's own link, then its comments': {listed}"
    );
    world.finish().await;
}

#[tokio::test]
async fn an_agent_held_to_its_requester_finds_only_what_they_could() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .person("vic", "member")
        .person("lena", "member")
        .agent("rook", "member")
        .dm("lena", "rook")
        .build("awd339_search_requester")
        .await
    else {
        return;
    };
    let dm = world.conversations["lena+rook"].clone();
    let sent = agent(
        &world,
        "rook",
        "message_send",
        json!({"conversationId": dm, "text": "The quillboard numbers.",
               "links": [{"url": "https://secret.example.com/q?key=1"}],
               "clientRequestId": "dm-link"}),
    )
    .await;
    assert_eq!(sent["outcome"], "ok", "{sent}");
    let found = |context: Option<Value>, kinds: &'static str, query: &'static str| {
        let mut arguments = json!({"query": query, "kinds": [kinds]});
        if let Some(context) = context {
            arguments["context"] = context;
        }
        agent(&world, "rook", "workspace_search", arguments)
    };
    // On its own, rook finds its DM's link and message.
    let own = found(None, "links", "secret").await;
    assert_eq!(hits_of(&own, "link"), 1, "{own}");
    let own = found(None, "messages", "quillboard").await;
    assert_eq!(hits_of(&own, "message"), 1, "{own}");

    // Held to its requester and acting for Vic, who isn't in that DM: it
    // finds neither, though its own sight would.
    sqlx::query(
        "UPDATE workspace_roles SET act_within_requester = true WHERE id = \
         (SELECT role_id FROM project_memberships WHERE project_id = $1::uuid AND actor_id = $2)",
    )
    .bind(world.project("WORK"))
    .bind(world.agents["rook"].actor)
    .execute(world.pool())
    .await
    .expect("rook's role is held to its requester");
    let run = agent(
        &world,
        "rook",
        "run_create",
        json!({"spaceId": world.project("WORK"), "title": "For Vic", "cause": {"kind": "manual"}}),
    )
    .await;
    assert_eq!(run["outcome"], "ok", "{run}");
    let run_id = run["value"]["run"]["runId"]
        .as_str()
        .expect("run")
        .to_owned();
    sqlx::query("UPDATE runs SET requested_by_account_id = $2 WHERE id = $1::uuid")
        .bind(&run_id)
        .bind(world.people["vic"].actor)
        .execute(world.pool())
        .await
        .expect("Vic asked for it");
    let for_vic = json!({"runId": run_id});
    let theirs = found(Some(for_vic.clone()), "links", "secret").await;
    assert_eq!(theirs["outcome"], "ok", "{theirs}");
    assert_eq!(hits_of(&theirs, "link"), 0, "{theirs}");
    let theirs = found(Some(for_vic), "messages", "quillboard").await;
    assert_eq!(hits_of(&theirs, "message"), 0, "{theirs}");
    world.finish().await;
}

#[tokio::test]
async fn whoever_may_comment_takes_their_comments_links_off() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .person("cara", "member")
        .custom_role(
            "Commenters",
            &["projects.view", "tasks.view", "tasks.comment"],
        )
        .build("awd339_comment_link_removal")
        .await
    else {
        return;
    };
    let commenters: uuid::Uuid = world.roles["Commenters"].parse().expect("role");
    sqlx::query(
        "UPDATE project_memberships SET role_id = $1 WHERE project_id = $2::uuid AND actor_id = $3",
    )
    .bind(commenters)
    .bind(world.project("WORK"))
    .bind(world.people["cara"].actor)
    .execute(world.pool())
    .await
    .expect("cara comments but can't post in channels");
    let (status, made) = world
        .owner
        .browser
        .op(
            &world.app,
            "task_create",
            json!({"projectId": world.project("WORK"), "title": "Review"}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{made}");
    let task = made["workItemId"]
        .as_str()
        .unwrap_or_else(|| panic!("task in {made}"))
        .to_owned();
    let cara = &world.people["cara"].browser;
    let (status, commented) = cara
        .op(
            &world.app,
            "task_comment_create",
            json!({"taskId": task, "text": "See this.", "links": [{"url": "https://docs.example.com/a"}]}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{commented}");
    let (status, listed) = cara
        .op(&world.app, "link_attachment_list", json!({"taskId": task}))
        .await;
    assert_eq!(status, StatusCode::OK, "{listed}");
    let link = listed["links"][0]["id"].as_str().expect("link").to_owned();
    // Links alone are a comment too, through either comment operation.
    let (status, only_links) = cara
        .op(
            &world.app,
            "task_comment_create",
            json!({"taskId": task, "links": [{"url": "https://docs.example.com/b"}]}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{only_links}");
    let (status, only_links) = cara
        .op(
            &world.app,
            "comment_create",
            json!({"thing": {"kind": "task", "id": task}, "links": [{"url": "https://docs.example.com/c"}]}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{only_links}");
    // Removing it asks for the task's comment permission, not channel posting.
    let (status, removed) = cara
        .op(
            &world.app,
            "link_attachment_remove",
            json!({"linkId": link}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{removed}");
    world.finish().await;
}
