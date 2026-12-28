//! Claims under contention (AWD-245). A task claim, taking the next task
//! from a queue, and a reply claim are each one SQL statement, so their rule
//! is checked here against PostgreSQL itself: many callers at the same
//! moment, each on its own task and connection, for several rounds. The
//! silent failures: two agents holding one task, one task handed to two
//! workers, a request claimed twice into two generations or two threads,
//! and an answer posted twice.

use std::{collections::HashSet, sync::Arc};

use axum::http::StatusCode;
use futures_util::future::join_all;
use serde_json::{Value, json};
use tokio::sync::Barrier;
use uuid::Uuid;

use super::support::{
    app::{initialize, send, tool},
    callers::Agent,
    world::{Workspace, WorldBuilder},
};

const AGENTS: [&str; 6] = ["ada", "bo", "cy", "dee", "eli", "fay"];

/// One caller: an agent's token and one of its sessions.
#[derive(Clone)]
struct Caller {
    actor: Uuid,
    token: String,
    session: String,
}

impl From<&Agent> for Caller {
    fn from(agent: &Agent) -> Self {
        Self {
            actor: agent.actor,
            token: agent.token.clone(),
            session: agent.session.clone(),
        }
    }
}

/// Every caller makes the same call at the same moment, each on its own
/// task, so the statements meet in the database.
async fn all_at_once(
    app: &axum::Router,
    callers: &[Caller],
    name: &'static str,
    arguments: impl Fn(usize) -> Value,
) -> Vec<Value> {
    let barrier = Arc::new(Barrier::new(callers.len()));
    let calls = callers.iter().enumerate().map(|(index, caller)| {
        let (app, caller, barrier) = (app.clone(), caller.clone(), Arc::clone(&barrier));
        let arguments = arguments(index);
        tokio::spawn(async move {
            barrier.wait().await;
            tool(&app, &caller.token, &caller.session, name, arguments).await
        })
    });
    join_all(calls)
        .await
        .into_iter()
        .map(|answer| answer.expect("the call ran"))
        .collect()
}

fn outcomes(answers: &[Value], outcome: &str) -> usize {
    answers
        .iter()
        .filter(|answer| answer["outcome"] == outcome)
        .count()
}

async fn world(name: &str) -> Option<(Workspace, Vec<Caller>)> {
    let builder = AGENTS
        .iter()
        .fold(WorldBuilder::default().project("CL"), |builder, handle| {
            builder.agent(handle, "member")
        });
    let world = builder.build(name).await?;
    let callers = AGENTS
        .iter()
        .map(|handle| Caller::from(&world.agents[*handle]))
        .collect();
    Some((world, callers))
}

async fn new_task(world: &Workspace, title: &str) -> String {
    let (status, task) = crate::support::tasks::send(
        &world.app,
        &world.owner.browser,
        "POST",
        &format!("/api/v1/projects/{}/work-items", world.project("CL")),
        Some(&Uuid::now_v7().to_string()),
        json!({"title": title}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{task}");
    task["id"].as_str().expect("task").to_owned()
}

/// Who holds `task`, as the database has it: at most one row can exist.
async fn holders(world: &Workspace, task: &str) -> Vec<Uuid> {
    sqlx::query_scalar::<_, Uuid>(
        "SELECT actor_id FROM work_item_claims WHERE work_item_id = $1::uuid",
    )
    .bind(task)
    .fetch_all(world.pool())
    .await
    .expect("claims")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn one_agent_holds_a_task_however_many_claim_it_at_once() {
    let Some((world, callers)) = world("awd245_task_claim").await else {
        return;
    };
    let app = &world.app;
    let mut tasks = Vec::new();
    for round in 0..5 {
        let task = new_task(&world, &format!("Contended {round}")).await;
        let answers = all_at_once(app, &callers, "task_claim", |_| json!({"taskId": task})).await;
        assert_eq!(outcomes(&answers, "ok"), 1, "one holder: {answers:#?}");
        assert_eq!(
            outcomes(&answers, "conflict"),
            callers.len() - 1,
            "the rest are told it is taken: {answers:#?}"
        );
        let winner = answers
            .iter()
            .position(|answer| answer["outcome"] == "ok")
            .expect("a winner");
        assert_eq!(holders(&world, &task).await, [callers[winner].actor]);
        tasks.push((task, winner));
    }

    // A claim that ran out is taken once too, whether by its old holder or
    // by another agent.
    sqlx::query(
        "UPDATE work_item_claims \
         SET claimed_at = now() - interval '2 hours', expires_at = now() - interval '1 second'",
    )
    .execute(world.pool())
    .await
    .expect("run the claims out");
    for (task, _) in &tasks {
        let answers = all_at_once(app, &callers, "task_claim", |_| json!({"taskId": task})).await;
        assert_eq!(outcomes(&answers, "ok"), 1, "one holder: {answers:#?}");
        let winner = answers
            .iter()
            .position(|answer| answer["outcome"] == "ok")
            .expect("a winner");
        assert_eq!(holders(&world, task).await, [callers[winner].actor]);
    }

    // The holder renewing while the others try: the holder keeps it.
    for (task, _) in &tasks {
        let holder = holders(&world, task).await[0];
        let answers = all_at_once(app, &callers, "task_claim", |_| json!({"taskId": task})).await;
        assert_eq!(outcomes(&answers, "ok"), 1, "{answers:#?}");
        assert_eq!(holders(&world, task).await, [holder]);
    }
    world.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_queue_hands_each_task_to_one_worker_however_many_ask_at_once() {
    let Some((world, callers)) = world("awd245_claim_next").await else {
        return;
    };
    let app = &world.app;
    let space = world.project("CL").to_owned();
    for round in 0..3 {
        // Fewer tasks than workers: every task goes out, each once, and
        // the workers left over are told there is nothing.
        let mut ready = HashSet::new();
        for index in 0..4 {
            ready.insert(new_task(&world, &format!("Queued {round}.{index}")).await);
        }
        let answers = all_at_once(
            app,
            &callers,
            "task_claim_next",
            |_| json!({"spaceId": space}),
        )
        .await;
        assert_eq!(outcomes(&answers, "ok"), callers.len(), "{answers:#?}");
        let handed = answers
            .iter()
            .filter(|answer| answer["value"]["claimed"] == true)
            .map(|answer| {
                answer["value"]["task"]["taskId"]
                    .as_str()
                    .expect("task")
                    .to_owned()
            })
            .collect::<Vec<_>>();
        assert_eq!(
            handed.iter().cloned().collect::<HashSet<_>>(),
            ready,
            "every task, and only those: {answers:#?}"
        );
        assert_eq!(handed.len(), ready.len(), "each once: {answers:#?}");
        for (caller, answer) in callers.iter().zip(&answers) {
            if answer["value"]["claimed"] == true {
                let task = answer["value"]["task"]["taskId"].as_str().expect("task");
                assert_eq!(holders(&world, task).await, [caller.actor]);
            }
        }
        // Finished, so the next round starts with every worker free.
        for (caller, answer) in callers.iter().zip(&answers) {
            if answer["value"]["claimed"] == true {
                let done = tool(
                    app,
                    &caller.token,
                    &caller.session,
                    "task_finish",
                    json!({"taskId": answer["value"]["task"]["taskId"], "result": "Done."}),
                )
                .await;
                assert_eq!(done["outcome"], "ok", "{done}");
            }
        }
    }
    world.finish().await;
}

/// A channel in the project where the first agent is asked something; the
/// request's id and the message it is about.
async fn asked_in_a_channel(world: &Workspace, callers: &[Caller], name: &str) -> (String, String) {
    let app = &world.app;
    let asked = &callers[0];
    let call = async |name: &str, arguments: Value| {
        let answer = tool(app, &asked.token, &asked.session, name, arguments).await;
        assert_eq!(answer["outcome"], "ok", "{name}: {answer}");
        answer["value"].clone()
    };
    let channel = call(
        "channel_create",
        json!({"spaceId": world.project("CL"), "name": name}),
    )
    .await["id"]
        .as_str()
        .expect("channel")
        .to_owned();
    call("channel_join", json!({"channelId": channel})).await;
    let (status, message) = send(
        app,
        world.owner.browser.request(
            "POST",
            &format!("/api/v1/channels/{channel}/messages"),
            None,
            json!({"content": {"version": 1, "nodes": [
                {"type": "mention", "actorId": asked.actor.to_string()},
                {"type": "text", "text": " are empty rows kept?"}
            ]}}),
        ),
    )
    .await;
    assert!(status.is_success(), "{message}");
    let inbox = call("inbox_list", json!({})).await;
    let request = inbox["requests"]
        .as_array()
        .and_then(|requests| requests.first())
        .unwrap_or_else(|| panic!("a request: {inbox}"));
    (
        request["requestId"].as_str().expect("request").to_owned(),
        request["messageId"].as_str().expect("message").to_owned(),
    )
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_request_claimed_and_answered_from_many_sessions_is_claimed_and_answered_once() {
    let Some((world, callers)) = world("awd245_reply_claim").await else {
        return;
    };
    let app = &world.app;
    let pool = world.pool();
    // One agent, as six runners that all woke for the same request.
    let mut sessions = vec![callers[0].clone()];
    for _ in 1..6 {
        sessions.push(Caller {
            session: initialize(app, &callers[0].token)
                .await
                .expect("another session"),
            ..callers[0].clone()
        });
    }
    // In the channel each answer quotes its message, or in the message's thread.
    let answers_by_agent = async |message: &str| {
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM messages answer \
             LEFT JOIN conversations place ON place.id = answer.conversation_id \
             WHERE $1::uuid IN (answer.reply_to_message_id, place.origin_message_id) \
               AND answer.author_actor_id = $2",
        )
        .bind(message)
        .bind(callers[0].actor)
        .fetch_one(pool)
        .await
        .expect("messages")
    };

    for (round, same_text) in [(0, true), (1, false)] {
        let (request, message) =
            asked_in_a_channel(&world, &callers, &format!("contended-{round}")).await;
        let before = sqlx::query_scalar::<_, i32>(
            "SELECT generation FROM reply_requests WHERE id = $1::uuid",
        )
        .bind(&request)
        .fetch_one(pool)
        .await
        .expect("request");

        // Claimed by all at once: one claim, one generation, one thread.
        let claims = all_at_once(
            app,
            &sessions,
            "reply_claim",
            |_| json!({"requestId": request}),
        )
        .await;
        assert_eq!(outcomes(&claims, "ok"), sessions.len(), "{claims:#?}");
        let (status, generation, thread) = sqlx::query_as::<_, (String, i32, Option<Uuid>)>(
            "SELECT status, generation, thread_id FROM reply_requests WHERE id = $1::uuid",
        )
        .bind(&request)
        .fetch_one(pool)
        .await
        .expect("request");
        assert_eq!(status, "claimed");
        assert_eq!(generation, before + 1, "one claim, not one for each call");
        let thread = thread.expect("a channel tag is answered in a thread");
        for claim in &claims {
            assert_eq!(claim["value"]["request"]["generation"], generation);
            assert_eq!(claim["value"]["request"]["threadId"], thread.to_string());
        }
        let threads = sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM conversations \
             WHERE kind = 'thread' AND origin_message_id = $1::uuid",
        )
        .bind(&message)
        .fetch_one(pool)
        .await
        .expect("threads");
        assert_eq!(threads, 1, "one thread from the message");

        // Answered by all at once: one message, whether they send the
        // same words (a retry) or each their own.
        let sent = all_at_once(app, &sessions, "reply_send", |index| {
            let text = if same_text {
                "Empty rows are kept.".to_owned()
            } else {
                format!("Empty rows are kept, says runner {index}.")
            };
            json!({"requestId": request, "generation": generation, "text": text})
        })
        .await;
        assert!(outcomes(&sent, "ok") >= 1, "{sent:#?}");
        assert_eq!(
            outcomes(&sent, "ok") + outcomes(&sent, "conflict"),
            sessions.len(),
            "{sent:#?}"
        );
        if same_text {
            assert_eq!(outcomes(&sent, "ok"), sessions.len(), "{sent:#?}");
        }
        assert_eq!(answers_by_agent(&message).await, 1, "one answer: {sent:#?}");
        let posted = sent
            .iter()
            .filter(|answer| answer["outcome"] == "ok")
            .map(|answer| answer["value"]["messageId"].clone())
            .collect::<HashSet<_>>();
        assert_eq!(posted.len(), 1, "every ok names the one message: {sent:#?}");
        let status = sqlx::query_scalar::<_, String>(
            "SELECT status FROM reply_requests WHERE id = $1::uuid",
        )
        .bind(&request)
        .fetch_one(pool)
        .await
        .expect("request");
        assert_eq!(status, "replied");
    }
    world.finish().await;
}
