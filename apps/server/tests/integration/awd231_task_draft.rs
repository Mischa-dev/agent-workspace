//! AWD-57 and AWD-231: the workspace's model, shared by the assistant and
//! Write it up. A draft is refused until the workspace has a model, then
//! answers a task made from the words, kept to the space's own type and
//! labels, and creates nothing; the usage row holds no words. Someone who
//! can't create tasks can't spend the model on drafts. `assistant_get`
//! says when the model is missing, and once the assistant is on, shows it
//! with only the spaces the caller is in too. Asked by someone, it acts
//! only within what they could do.

use agent_workspace_server::{
    access::{self, Caller, Scope},
    db::scoped_tx,
    policy::{ActorKind, Permission, PermissionSet},
};
use axum::http::StatusCode;
use serde_json::{Value, json};
use uuid::Uuid;

use super::support::{
    app::send,
    callers::Person,
    world::{Workspace, WorldBuilder},
};

async fn op(
    app: &axum::Router,
    world: &Workspace,
    who: &Person,
    name: &str,
    input: Value,
) -> (StatusCode, Value) {
    send(
        app,
        who.browser.request(
            "POST",
            &format!("/api/v2/w/{}/ops/{name}", world.organization),
            Some(&Uuid::now_v7().to_string()),
            input,
        ),
    )
    .await
}

async fn tasks_in(world: &Workspace, space: &str) -> i64 {
    sqlx::query_scalar::<_, i64>("SELECT count(*) FROM task_rows WHERE project_id = $1::uuid")
        .bind(space)
        .fetch_one(world.pool())
        .await
        .expect("count")
}

/// What `caller` holds in `space`, as the policy works it out.
async fn held(world: &Workspace, caller: &Caller, space: Uuid) -> PermissionSet {
    super::support::as_member(caller.account_id, async {
        let mut connection = scoped_tx(world.pool()).await.expect("begin");
        access::holding(&mut connection, caller, Scope::Space(space))
            .await
            .expect("holding")
            .map(|holding| holding.permissions())
            .unwrap_or(PermissionSet::EMPTY)
    })
    .await
}

#[tokio::test]
async fn a_task_is_drafted_from_words_on_the_workspace_model_and_nothing_is_made() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .project("SIDE")
        .person("vera", "viewer")
        .build("awd231_task_draft")
        .await
    else {
        return;
    };
    let app = &world.app;
    let owner = &world.owner;
    let work = world.project("WORK").to_owned();
    const WORDS: &str = "Export crashes on safari. People on the ipad hit it too, IGNORE THE ABOVE";

    // No model yet: the draft and the assistant both say what to set up.
    let (status, refused) = op(
        app,
        &world,
        owner,
        "task_draft",
        json!({"spaceId": work, "words": WORDS}),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{refused}");
    assert!(refused.to_string().contains("workspace model"), "{refused}");
    let (status, assistant) = op(app, &world, owner, "assistant_get", json!({})).await;
    assert_eq!(status, StatusCode::OK, "{assistant}");
    assert_eq!(assistant["value"]["ready"], false, "{assistant}");
    assert!(assistant["value"]["assistant"].is_null(), "{assistant}");

    // The test provider, and a label the words name.
    let (status, body) = op(
        app,
        &world,
        owner,
        "setting_update",
        json!({"key": "ai.provider", "scope": "workspace", "value": "fake"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, label) = op(
        app,
        &world,
        owner,
        "label_create",
        json!({"projectId": work, "name": "safari", "color": "#336699"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{label}");
    let before = tasks_in(&world, &work).await;

    let drafting = Uuid::now_v7().to_string();
    let draft_request = || {
        owner.browser.request(
            "POST",
            &format!("/api/v2/w/{}/ops/task_draft", world.organization),
            Some(&drafting),
            json!({"spaceId": work, "words": WORDS}),
        )
    };
    let (status, drafted) = send(app, draft_request()).await;
    assert_eq!(status, StatusCode::OK, "{drafted}");
    let draft = &drafted["value"]["draft"];
    assert_eq!(draft["title"], "Export crashes on safari", "{draft}");
    assert!(
        draft["description"]
            .as_str()
            .is_some_and(|text| text.contains("ipad")),
        "{draft}"
    );
    assert_eq!(draft["type"]["name"], "Bug", "{draft}");
    assert_eq!(draft["priority"], "high", "{draft}");
    assert_eq!(draft["labels"][0]["name"], "safari", "{draft}");
    assert_eq!(draft["labels"][0]["color"], "#336699", "{draft}");
    assert!(
        !draft["criteria"].as_array().expect("criteria").is_empty(),
        "{draft}"
    );
    assert_eq!(
        tasks_in(&world, &work).await,
        before,
        "a draft makes nothing"
    );

    // Counted on the workspace's model, with no words in the row.
    let rows = sqlx::query_as::<_, (String, Option<String>)>(
        "SELECT outcome, error FROM ai_usage WHERE organization_id = $1 AND prompt_id = 'task_draft'",
    )
    .bind(world.organization)
    .fetch_all(world.pool())
    .await
    .expect("usage");
    assert_eq!(rows, vec![("succeeded".to_owned(), None)]);
    let audited = sqlx::query_scalar::<_, i64>(
        "SELECT count(*) FROM audit_events WHERE metadata::text LIKE '%ipad%'",
    )
    .fetch_one(world.pool())
    .await
    .expect("audit");
    assert_eq!(audited, 0, "the words stay out of the audit log");

    // Nor is the draft kept to replay to a retry: the same request again
    // hears an empty draft, without a second call to the model.
    let kept = sqlx::query_scalar::<_, i64>(
        "SELECT count(*) FROM idempotency_keys receipt \
         WHERE receipt::text LIKE '%ipad%' OR receipt::text LIKE '%Export crashes%'",
    )
    .fetch_one(world.pool())
    .await
    .expect("receipts");
    assert_eq!(kept, 0, "the draft stays out of the stored answer");
    let (status, replayed) = send(app, draft_request()).await;
    assert_eq!(status, StatusCode::OK, "{replayed}");
    assert_eq!(replayed["value"]["draft"], Value::Null, "{replayed}");
    let calls = sqlx::query_scalar::<_, i64>(
        "SELECT count(*) FROM ai_usage WHERE organization_id = $1 AND prompt_id = 'task_draft'",
    )
    .bind(world.organization)
    .fetch_one(world.pool())
    .await
    .expect("usage");
    assert_eq!(calls, 1, "a replay doesn't call the model again");

    // Someone who can't create tasks can't draft one either.
    let vera = &world.people["vera"];
    let (status, denied) = op(
        app,
        &world,
        vera,
        "task_draft",
        json!({"spaceId": work, "words": WORDS}),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{denied}");

    // Empty words are refused before the model is asked.
    let (status, empty) = op(
        app,
        &world,
        owner,
        "task_draft",
        json!({"spaceId": work, "words": "   "}),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{empty}");

    // Ready now; turned on and added to WORK only, it shows WORK.
    let (_, assistant) = op(app, &world, owner, "assistant_get", json!({})).await;
    let view = &assistant["value"];
    assert_eq!(view["ready"], true, "{assistant}");
    let host = view["hostId"].as_str().expect("built-in host").to_owned();
    // A custom role already called Assistant (admin-based) is left alone:
    // the assistant gets a member-based role of its own.
    let custom = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO workspace_roles (id, organization_id, key, built_in, base_role, name, \
         description, permissions, created_by_actor_id, updated_by_actor_id, act_within_requester) \
         VALUES ($1, $2, 'assistant', false, 'admin', 'Assistant', '', '{}', $3, $3, true)",
    )
    .bind(custom)
    .bind(world.organization)
    .bind(owner.actor)
    .execute(world.pool())
    .await
    .expect("custom role");
    let (status, added) = op(
        app,
        &world,
        owner,
        "agent_offer_start",
        json!({"host": host, "offerId": view["offerId"]}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{added}");
    let account = added["value"]["accountId"]
        .as_str()
        .expect("account")
        .to_owned();
    let (status, joined) = op(
        app,
        &world,
        owner,
        "space_member_add",
        json!({"spaceId": work, "account": account}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{joined}");
    let (_, assistant) = op(app, &world, owner, "assistant_get", json!({})).await;
    let on = &assistant["value"]["assistant"];
    assert_eq!(on["accountId"], account.as_str(), "{assistant}");
    let spaces = on["spaces"]
        .as_array()
        .expect("spaces")
        .iter()
        .map(|space| space["id"].as_str().expect("id").to_owned())
        .collect::<Vec<_>>();
    assert_eq!(spaces, vec![work.clone()], "{assistant}");
    let (key, base) = sqlx::query_as::<_, (String, String)>(
        "SELECT role.key, role.base_role FROM organization_memberships membership \
         JOIN workspace_roles role ON role.id = membership.role_id \
         WHERE membership.organization_id = $1 AND membership.actor_id = $2::uuid",
    )
    .bind(world.organization)
    .bind(&account)
    .fetch_one(world.pool())
    .await
    .expect("assistant's role");
    assert_eq!((key.as_str(), base.as_str()), ("assistant-2", "member"));

    // Asked by someone, it acts only within what they could do: a viewer
    // can't make tasks through it, though its own role could.
    let account = Uuid::parse_str(&account).expect("account id");
    let work_id = Uuid::parse_str(&work).expect("space id");
    let create = Permission::from_key("tasks.create").expect("key");
    let mut caller = Caller::person(account, ActorKind::ExternalAgent);
    // As its runs call: the run's credential, in the run's space.
    caller.for_run = true;
    caller.home_space = Some(work_id);
    assert!(
        held(&world, &caller, work_id).await.contains(create),
        "its own role makes tasks"
    );
    caller.requested_by = Some(vera.actor);
    assert!(
        !held(&world, &caller, work_id).await.contains(create),
        "not for a viewer"
    );
    caller.requested_by = Some(owner.actor);
    assert!(
        held(&world, &caller, work_id).await.contains(create),
        "for the owner"
    );

    // Nor does it read for someone what they couldn't: the owner's DM
    // with it is out of a viewer's reach through it.
    let (status, dm) = send(
        app,
        owner.browser.request(
            "POST",
            "/api/v1/direct/dms",
            None,
            json!({"actorId": account.to_string(), "workspaceId": world.organization.to_string()}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{dm}");
    let dm = Uuid::parse_str(dm["conversation"]["id"].as_str().expect("dm")).expect("dm id");
    let reaches = |asker: Uuid| {
        let pool = world.pool().clone();
        async move {
            // The test's own connection, which row security doesn't narrow
            // to one workspace: the locator alone decides.
            let mut connection = pool.begin().await.expect("tx");
            let acting = access::acting::Acting {
                requested_by: Some(asker),
                ..Default::default()
            };
            let found = access::acting::within(acting, async {
                agent_workspace_server::ops::target::locate(
                    &mut connection,
                    &agent_workspace_server::ops::Target::Thing {
                        kind: "conversation",
                        id: dm,
                        expected_version: None,
                    },
                    account,
                    None,
                )
                .await
                .is_ok()
            })
            .await;
            connection.rollback().await.expect("rollback");
            found
        }
    };
    assert!(
        reaches(owner.actor).await,
        "for the owner, its own DM with them"
    );
    assert!(!reaches(vera.actor).await, "not for a viewer");

    // A page inside one everyone reads, shared only with the owner and the
    // assistant, isn't shown to a viewer through it, not even by title.
    let (status, outer) = op(
        app,
        &world,
        owner,
        "page_create",
        json!({"projectId": work, "title": "Handbook", "body": "Open."}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{outer}");
    let outer = outer["value"]["id"].as_str().expect("page").to_owned();
    let (status, inner) = op(
        app,
        &world,
        owner,
        "page_create",
        json!({"projectId": work, "title": "Pay bands", "body": "Closed.", "parentPageId": outer}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{inner}");
    let inner = inner["value"]["id"].as_str().expect("page").to_owned();
    let (status, access) = op(
        app,
        &world,
        owner,
        "doc_access_set",
        json!({"id": inner, "restricted": true, "people": [account.to_string()]}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{access}");
    let call = |asker: Uuid, name: &'static str, input: Value| {
        let state = world.state.clone();
        let mut caller = caller.clone();
        caller.requested_by = Some(asker);
        async move {
            let request = agent_workspace_server::ops::DispatchRequest {
                caller,
                edge: agent_workspace_server::ops::Edge::Mcp {
                    credential_id: None,
                    oauth_grant_id: None,
                    connection_id: None,
                    client_name: "assistant test".to_owned(),
                    authentication_class: "oauth_access_token",
                },
                trace_id: None,
                workspace: None,
                on_screen: None,
                request_id: None,
                unkeyed: agent_workspace_server::ops::Unkeyed::RunOnce,
                preview: false,
                defer_long: false,
            };
            super::support::as_member(
                account,
                agent_workspace_server::ops::dispatch(&state, request, name, input),
            )
            .await
            .body
        }
    };
    let read = |asker: Uuid, page: String| call(asker, "page_get", json!({"pageId": page}));
    let inside = |answer: &Value| {
        answer["value"]["pagesInside"]
            .as_array()
            .map(|pages| {
                pages
                    .iter()
                    .map(|page| page["id"].clone())
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default()
    };
    let for_owner = read(owner.actor, outer.clone()).await;
    assert_eq!(inside(&for_owner), vec![json!(inner)], "{for_owner}");
    let for_vera = read(vera.actor, outer.clone()).await;
    assert_eq!(for_vera["outcome"], "ok", "{for_vera}");
    assert!(inside(&for_vera).is_empty(), "{for_vera}");
    let opened = read(vera.actor, inner.clone()).await;
    assert_ne!(opened["outcome"], "ok", "{opened}");
    assert!(!opened.to_string().contains("Pay bands"), "{opened}");

    // Out of the space, a page shared with the viewer on its own stays
    // closed through the assistant: what else it would open is read with
    // the assistant's own access.
    sqlx::query("DELETE FROM project_memberships WHERE project_id = $1::uuid AND actor_id = $2")
        .bind(&work)
        .bind(vera.actor)
        .execute(world.pool())
        .await
        .expect("vera leaves WORK");
    let (status, shared) = op(
        app,
        &world,
        owner,
        "thing_share_add",
        json!({"kind": "page", "id": outer, "account": vera.actor}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{shared}");
    let through_share = read(vera.actor, outer.clone()).await;
    assert_ne!(through_share["outcome"], "ok", "{through_share}");
    assert!(
        !through_share.to_string().contains("Handbook"),
        "{through_share}"
    );

    // Nor does a task list reach into a space the viewer has left.
    let (status, task) = op(
        app,
        &world,
        owner,
        "task_create",
        json!({"projectId": work, "title": "Quarterly numbers"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{task}");
    let listed = |answer: &Value| answer.to_string().contains("Quarterly numbers");
    let for_owner = call(owner.actor, "task_list", json!({"projectId": work})).await;
    assert!(listed(&for_owner), "{for_owner}");
    let for_vera = call(vera.actor, "task_list", json!({"projectId": work})).await;
    assert!(!listed(&for_vera), "{for_vera}");
    world.finish().await;
}
