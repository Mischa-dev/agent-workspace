//! AWD-340 part three: a page, sheet, whiteboard or artifact linked to the
//! repository or pull request it is about. The silent, costly failures: a
//! link made to code its maker may not see (which would say the code is
//! there), a linked pull request shown to a reader who may not see the
//! space's code or the private thread it was opened from, and one shown
//! where Code is switched off.

use serde_json::{Value, json};
use uuid::Uuid;

use super::support::{
    app::{send, tool},
    world::{Workspace, WorldBuilder},
};

const APP_ID: i64 = 4_442_593;

async fn op(world: &Workspace, who: &str, name: &str, input: Value) -> Value {
    let key = Uuid::now_v7().to_string();
    if let Some(agent) = world.agents.get(who) {
        let mut input = input;
        if name.ends_with("_create") {
            input["clientRequestId"] = json!(key);
        }
        return tool(&world.app, &agent.token, &agent.session, name, input).await;
    }
    let browser = if who == "owner" {
        &world.owner.browser
    } else {
        &world.people[who].browser
    };
    let route = format!("/api/v2/w/{}/ops/{name}", world.organization);
    send(
        &world.app,
        browser.request("POST", &route, Some(&key), input),
    )
    .await
    .1
}

fn ok(answer: &Value) -> &Value {
    assert_eq!(answer["outcome"], "ok", "{answer}");
    &answer["value"]
}

fn number() -> i64 {
    i64::from((Uuid::now_v7().as_u128() as u32 % 900_000_000) + 1_000)
}

struct Repository {
    id: Uuid,
    installation: Uuid,
    host_id: i64,
    full_name: &'static str,
}

/// A repository a space connected, as the code host's setup stores it.
async fn repository(world: &Workspace, project: &str, full_name: &'static str) -> Repository {
    let pool = world.pool();
    let space = world.project(project);
    let integration = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO actors (id, kind, status, owner_workspace_id) \
         SELECT $1, 'integration', 'active', organization_id FROM projects WHERE id = $2::uuid",
    )
    .bind(integration)
    .bind(space)
    .execute(pool)
    .await
    .expect("integration account");
    sqlx::query(
        "INSERT INTO project_memberships (id, project_id, actor_id, role, display_name, handle) \
         VALUES ($1, $2::uuid, $3, 'member', 'Code host', 'code_host_integration')",
    )
    .bind(Uuid::now_v7())
    .bind(space)
    .bind(integration)
    .execute(pool)
    .await
    .expect("integration membership");
    let repository = Repository {
        id: Uuid::now_v7(),
        installation: Uuid::now_v7(),
        host_id: number(),
        full_name,
    };
    let installation_number = number();
    sqlx::query(
        r#"
        INSERT INTO github_installations (
            id, project_id, integration_actor_id, app_id, installation_id,
            account_id, account_login, target_type, repository_selection,
            metadata_permission, contents_permission, pull_requests_permission,
            checks_permission, subscribed_events, state, enabled, last_success_at
        ) VALUES (
            $1, $2::uuid, $3, $4, $5, 777, 'octo-org', 'Organization', 'selected',
            'read', 'write', 'write', 'read', $6, 'available', true, now()
        )
        "#,
    )
    .bind(repository.installation)
    .bind(space)
    .bind(integration)
    .bind(APP_ID)
    .bind(installation_number)
    .bind(vec![
        "push",
        "pull_request",
        "pull_request_review",
        "check_suite",
        "check_run",
    ])
    .execute(pool)
    .await
    .expect("installation");
    let (owner, name) = full_name.split_once('/').expect("owner/name");
    sqlx::query(
        r#"
        INSERT INTO repositories (
            id, project_id, github_repository_id, github_app_installation_id, owner, name,
            clone_url, default_branch, mirror_path, trusted, enabled, preparation_state,
            prepared_at
        ) VALUES (
            $1, $2::uuid, $3, $4, $5, $6,
            'https://github.com/' || $5 || '/' || $6 || '.git', 'main',
            '/tmp/agent-workspace-test-' || $1::text || '.git', true, true, 'ready', now()
        )
        "#,
    )
    .bind(repository.id)
    .bind(space)
    .bind(repository.host_id)
    .bind(installation_number)
    .bind(owner)
    .bind(name)
    .execute(pool)
    .await
    .expect("repository");
    repository
}

/// An open pull request the code host's sync would have stored.
async fn pull_request(
    world: &Workspace,
    project: &str,
    repository: &Repository,
    number: i64,
    title: &str,
) -> Uuid {
    let id = Uuid::now_v7();
    sqlx::query(
        r#"
        INSERT INTO github_pull_requests (
            id, project_id, repository_id, github_installation_id, github_repository_id,
            pull_request_number, node_id, html_url, head_ref, head_sha, base_ref, title,
            author_login, draft, state, external_created_at, external_updated_at
        ) VALUES (
            $1, $2::uuid, $3, $4, $5, $6, $7, $8, 'feature', repeat('a', 40), 'main',
            $9, 'octo', false, 'open', now(), now()
        )
        "#,
    )
    .bind(id)
    .bind(world.project(project))
    .bind(repository.id)
    .bind(repository.installation)
    .bind(repository.host_id)
    .bind(number)
    .bind(format!("PR_{id}"))
    .bind(format!(
        "https://github.com/{}/pull/{number}",
        repository.full_name
    ))
    .bind(title)
    .execute(world.pool())
    .await
    .expect("pull request");
    id
}

/// The code a thing links to, as `who` reads the thing: (kind, title,
/// address, status) of each.
async fn code_of(
    world: &Workspace,
    who: &str,
    kind: &str,
    id: &str,
) -> Vec<(String, String, String, String)> {
    let links = if let Some(agent) = world.agents.get(who) {
        let read = tool(
            &world.app,
            &agent.token,
            &agent.session,
            "thing_get",
            json!({ "kind": kind, "id": id }),
        )
        .await;
        ok(&read)["links"].clone()
    } else {
        let browser = if who == "owner" {
            &world.owner.browser
        } else {
            &world.people[who].browser
        };
        let (status, read) = send(
            &world.app,
            browser.request(
                "GET",
                &format!("/api/v1/things/{kind}/{id}"),
                None,
                json!({}),
            ),
        )
        .await;
        assert!(status.is_success(), "{who} reads the {kind}: {read}");
        read["links"].clone()
    };
    let mut code = links
        .as_array()
        .unwrap_or_else(|| panic!("links for {who}: {links}"))
        .iter()
        .filter(|link| {
            matches!(
                link["other"]["kind"].as_str(),
                Some("pull_request" | "repository")
            )
        })
        .map(|link| {
            let text = |field: &str| link["other"][field].as_str().unwrap_or("").to_owned();
            (text("kind"), text("title"), text("href"), text("status"))
        })
        .collect::<Vec<_>>();
    code.sort();
    code
}

async fn explicit_links(world: &Workspace, from: &str) -> i64 {
    sqlx::query_scalar::<_, i64>(
        "SELECT count(*) FROM links WHERE from_thing_id = $1::uuid AND origin = 'explicit'",
    )
    .bind(from)
    .fetch_one(world.pool())
    .await
    .expect("links")
}

#[tokio::test]
async fn code_is_linked_and_shown_only_to_those_who_may_see_it() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .person("lena", "member")
        .person("pat", "member")
        .agent("rook", "member")
        .custom_role(
            "Writers",
            &[
                "projects.view",
                "pages.see",
                "pages.edit",
                "artifacts.use",
                "artifacts.edit",
            ],
        )
        .build("awd340_code_links")
        .await
    else {
        return;
    };
    let work = world.project("WORK").to_owned();
    // Pat writes pages here and may not see the code.
    let writers: Uuid = world.roles["Writers"].parse().expect("role");
    sqlx::query(
        "UPDATE project_memberships SET role_id = $1 WHERE project_id = $2::uuid AND actor_id = $3",
    )
    .bind(writers)
    .bind(&work)
    .bind(world.people["pat"].actor)
    .execute(world.pool())
    .await
    .expect("pat writes and sees no code");

    let app = repository(&world, "WORK", "octo-org/app").await;
    let open = pull_request(&world, "WORK", &app, 7, "Offline mode").await;
    let private = pull_request(&world, "WORK", &app, 9, "Quiet launch").await;
    // The second one was opened from a thread in a private channel only
    // the owner is in.
    let mut thread = String::new();
    for (key, body) in [
        (
            "private-launch",
            json!({ "name": "launch", "private": true }),
        ),
        ("private-thread", json!({ "name": "Build" })),
    ] {
        let path = if thread.is_empty() {
            format!("/api/v1/projects/{work}/channels")
        } else {
            format!("/api/v1/conversations/{thread}/threads")
        };
        let (status, made) = send(
            &world.app,
            world.owner.browser.request("POST", &path, Some(key), body),
        )
        .await;
        assert!(status.is_success(), "{made}");
        thread = made["conversation"]["id"]
            .as_str()
            .expect("conversation")
            .to_owned();
    }
    sqlx::query(
        "INSERT INTO github_pull_request_conversation_links (project_id, \
             github_pull_request_id, conversation_id, source, created_by_actor_id) \
         VALUES ($1::uuid, $2, $3::uuid, 'run_artifact', $4)",
    )
    .bind(&work)
    .bind(private)
    .bind(&thread)
    .bind(world.owner.actor)
    .execute(world.pool())
    .await
    .expect("a private pull request");

    let (status, page) = send(
        &world.app,
        world.owner.browser.request(
            "POST",
            &format!("/api/v1/projects/{work}/pages"),
            None,
            json!({ "title": "Offline plan", "body": "" }),
        ),
    )
    .await;
    assert!(status.is_success(), "{page}");
    let page = page["id"].as_str().expect("page").to_owned();
    let link = |to: Uuid| json!({ "from": page, "to": to, "kind": "about" });

    // Someone who may not see the code can't link to it, and a pull request
    // from a thread someone isn't in reads as no such thing. Nothing is kept.
    let refused = op(&world, "pat", "thing_link", link(open)).await;
    assert_ne!(refused["outcome"], "ok", "{refused}");
    let refused = op(&world, "pat", "thing_link", link(app.id)).await;
    assert_ne!(refused["outcome"], "ok", "{refused}");
    let hidden = op(&world, "lena", "thing_link", link(private)).await;
    assert_ne!(hidden["outcome"], "ok", "{hidden}");
    assert!(
        !hidden.to_string().contains("pull"),
        "a hidden end reads as no such thing: {hidden}"
    );
    assert_eq!(explicit_links(&world, &page).await, 0);

    // Whoever sees the code links it, the owner the private one too.
    let made = op(&world, "lena", "thing_link", link(open)).await;
    assert_eq!(ok(&made)["changed"], true, "{made}");
    let made = op(&world, "lena", "thing_link", link(app.id)).await;
    assert_eq!(ok(&made)["changed"], true, "{made}");
    let made = op(&world, "owner", "thing_link", link(private)).await;
    assert_eq!(ok(&made)["changed"], true, "{made}");

    let repository_line = (
        "repository".to_owned(),
        "octo-org/app".to_owned(),
        "https://github.com/octo-org/app".to_owned(),
        String::new(),
    );
    let open_line = (
        "pull_request".to_owned(),
        "octo-org/app#7 Offline mode".to_owned(),
        "https://github.com/octo-org/app/pull/7".to_owned(),
        "open".to_owned(),
    );
    let private_line = (
        "pull_request".to_owned(),
        "octo-org/app#9 Quiet launch".to_owned(),
        "https://github.com/octo-org/app/pull/9".to_owned(),
        "open".to_owned(),
    );
    // Each reader sees the code they may: the owner all of it, a member all
    // but the private pull request, an agent the same, and someone whose
    // role leaves code out none of it, though they read the page.
    assert_eq!(
        code_of(&world, "owner", "page", &page).await,
        vec![open_line.clone(), private_line, repository_line.clone()]
    );
    let public = vec![open_line.clone(), repository_line.clone()];
    assert_eq!(code_of(&world, "lena", "page", &page).await, public);
    assert_eq!(code_of(&world, "rook", "page", &page).await, public);
    assert_eq!(code_of(&world, "pat", "page", &page).await, vec![]);

    // An artifact starts a link too, as an agent's tool call.
    let made = op(
        &world,
        "rook",
        "artifact_create",
        json!({
            "spaceId": work, "title": "Offline designs", "retention": "kept",
            "template": {"key": "form", "inputs": {
                "heading": "Which design?",
                "fields": [{"id": "pick", "label": "Your pick"}],
            }},
        }),
    )
    .await;
    let artifact = ok(&made)["artifact"]["id"]
        .as_str()
        .unwrap_or_else(|| panic!("{made}"))
        .to_owned();
    let tied = op(
        &world,
        "rook",
        "thing_link",
        json!({ "from": artifact, "to": open, "kind": "about" }),
    )
    .await;
    assert_eq!(ok(&tied)["changed"], true, "{tied}");
    assert_eq!(
        code_of(&world, "lena", "artifact", &artifact).await,
        vec![open_line.clone()]
    );
    assert_eq!(code_of(&world, "pat", "artifact", &artifact).await, vec![]);

    // With Code switched off in the space, nobody is shown its code, and
    // nothing new is linked; switched back on, the links are as they were.
    let switch =
        |on: bool| json!({"projectId": work, "inProjectOnly": true, "modules": {"code": on}});
    ok(&op(&world, "owner", "workspace_update", switch(false)).await);
    assert_eq!(code_of(&world, "owner", "page", &page).await, vec![]);
    assert_eq!(code_of(&world, "lena", "page", &page).await, vec![]);
    let unlinked = op(&world, "lena", "thing_unlink", link(open)).await;
    assert_ne!(unlinked["outcome"], "ok", "{unlinked}");
    ok(&op(&world, "owner", "workspace_update", switch(true)).await);
    assert_eq!(code_of(&world, "lena", "page", &page).await, public);

    // Taking a link away needs the same sight and edit.
    let refused = op(&world, "pat", "thing_unlink", link(open)).await;
    assert_ne!(refused["outcome"], "ok", "{refused}");
    let gone = op(&world, "lena", "thing_unlink", link(open)).await;
    assert_eq!(ok(&gone)["changed"], true, "{gone}");
    assert_eq!(
        code_of(&world, "lena", "page", &page).await,
        vec![repository_line]
    );
    world.finish().await;
}

/// AWD-371: an artifact goes to a pull request only for someone who may
/// send code there, only when it can stand on its own, and where it went is
/// shown only to readers who see that code.
#[tokio::test]
async fn an_artifact_goes_to_a_pull_request_only_from_someone_who_may_send_code() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .project("APART")
        .person("lena", "member")
        .person("pat", "member")
        .agent("rook", "member")
        .custom_role(
            "Makers",
            &["projects.view", "artifacts.use", "artifacts.edit"],
        )
        .build("awd371_publish")
        .await
    else {
        return;
    };
    let work = world.project("WORK").to_owned();
    let makers: Uuid = world.roles["Makers"].parse().expect("role");
    sqlx::query(
        "UPDATE project_memberships SET role_id = $1 WHERE project_id = $2::uuid AND actor_id = $3",
    )
    .bind(makers)
    .bind(&work)
    .bind(world.people["pat"].actor)
    .execute(world.pool())
    .await
    .expect("pat makes artifacts and sees no code");
    let app = repository(&world, "WORK", "octo-org/app").await;
    let open = pull_request(&world, "WORK", &app, 7, "Offline mode").await;

    let mut made = Vec::new();
    for page in [
        "<!doctype html><h1>Before and after</h1>",
        "<!doctype html><main></main><script src=\"_aw/host.js\"></script>",
    ] {
        let answer = op(
            &world,
            "rook",
            "artifact_create",
            json!({"spaceId": work, "title": "Offline notice",
                   "files": [{"path": "index.html", "text": page}]}),
        )
        .await;
        made.push(
            ok(&answer)["artifact"]["id"]
                .as_str()
                .expect("id")
                .to_owned(),
        );
    }
    let put = |artifact: &str, to: &str| json!({"artifactId": artifact, "pullRequest": to});
    let address = "https://github.com/octo-org/app/pull/7";

    // Someone who can't see the code hears of no such pull request.
    for to in [address, &open.to_string()] {
        let refused = op(&world, "pat", "artifact_publish", put(&made[0], to)).await;
        assert_eq!(refused["outcome"], "invalid_request", "{refused}");
        assert!(refused.to_string().contains("you can see"), "{refused}");
    }
    // A repository nobody connected, and something that is no pull request.
    let other = "https://github.com/octo-org/other/pull/7";
    let refused = op(&world, "rook", "artifact_publish", put(&made[0], other)).await;
    assert_eq!(refused["outcome"], "invalid_request", "{refused}");
    assert!(refused.to_string().contains("you can see"), "{refused}");
    let refused = op(&world, "rook", "artifact_publish", put(&made[0], "#7")).await;
    assert_eq!(refused["outcome"], "invalid_request", "{refused}");
    // A design only the workspace can run stays here, and says what to do.
    let refused = op(&world, "rook", "artifact_publish", put(&made[1], address)).await;
    assert_eq!(refused["outcome"], "invalid_request", "{refused}");
    assert!(refused.to_string().contains("host interface"), "{refused}");
    // One that can goes as far as the code host, which this server has none
    // of; a pull request the space hasn't read is found by its address too.
    for to in [address, "https://github.com/octo-org/app/pull/8"] {
        let answer = op(&world, "rook", "artifact_publish", put(&made[0], to)).await;
        assert_eq!(answer["outcome"], "conflict", "{answer}");
        assert!(answer.to_string().contains("set up"), "{answer}");
    }

    // Where it is on the code host is for those who see the code.
    sqlx::query(
        "INSERT INTO artifact_pull_requests (artifact_id, workspace_id, space_id, repository_id, \
             pull_request_number, name, revision, commit_sha, external_number, url, \
             published_by_actor_id) \
         SELECT id, workspace_id, space_id, $2, 7, 'Offline notice', 1, repeat('a', 40), 3, $3, $4 \
         FROM artifacts WHERE id = $1::uuid",
    )
    .bind(&made[0])
    .bind(app.id)
    .bind(format!("{address}/artifacts/3"))
    .bind(world.agents["rook"].actor)
    .execute(world.pool())
    .await
    .expect("on the pull request");
    let read = json!({"artifactId": made[0]});
    let seen = op(&world, "lena", "artifact_get", read.clone()).await;
    let on = &ok(&seen)["pullRequests"][0];
    assert_eq!(on["repository"], "octo-org/app", "{seen}");
    assert_eq!(on["number"], 7, "{seen}");
    assert_eq!(on["url"], format!("{address}/artifacts/3"), "{seen}");
    let seen = op(&world, "pat", "artifact_get", read.clone()).await;
    assert!(ok(&seen).get("pullRequests").is_none(), "{seen}");
    // It moves with the artifact, and still only those readers see it.
    let apart = world.project("APART").to_owned();
    ok(&op(
        &world,
        "owner",
        "artifact_move",
        json!({"artifactId": made[0], "toSpaceId": apart}),
    )
    .await);
    let seen = op(&world, "owner", "artifact_get", read).await;
    assert_eq!(ok(&seen)["pullRequests"][0]["number"], 7, "{seen}");
    world.finish().await;
}
