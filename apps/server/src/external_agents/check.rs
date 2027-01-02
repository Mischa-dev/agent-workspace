//! What stands between an agent and its first answer.
//!
//! Bringing in an agent has a few steps that happen somewhere else: a
//! message pasted into another app, a program restarted, a computer left
//! on. When one of them doesn't happen, all anyone sees here is silence.
//! `agent_connection_get` says which step it stopped at and what to do
//! about it, as a short list in the order the steps happen. The first run
//! shows it while it waits, the agent's page shows it later, and the agent
//! itself can read it (`aw doctor`).
//!
//! [`facts`] reads; [`judge`] decides, and touches nothing.

use chrono::{DateTime, Duration, Utc};
use rmcp::schemars::{self, JsonSchema};
use serde::{Deserialize, Serialize};
use sqlx::{FromRow, PgConnection};
use uuid::Uuid;

use crate::{
    access,
    error::AppError,
    ops::{Idempotency, OpCall, OpError, OpKind, Operation, Perm, Target, Targeted, refs::IdRef},
    replies::reach::{Reach, reach},
};

/// How long an app has to connect once it has its token, and an agent to
/// pick up what it was asked, before the wait is called a problem.
const PATIENCE: Duration = Duration::minutes(3);

pub struct AgentConnectionGet;

#[derive(Debug, Default, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AgentConnectionGetInput {
    /// The agent: its id or a link to it. Default: you.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<IdRef>,
}

impl Targeted for AgentConnectionGetInput {
    fn target(&self) -> Target {
        Target::Workspace(None)
    }
}

/// How one step, or the whole connection, stands.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Standing {
    /// Done, or working.
    Ok,
    /// Nothing is wrong: it hasn't happened yet.
    Waiting,
    /// It won't go on until someone does something.
    Problem,
}

/// What a screen can offer to do about a step.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Remedy {
    /// Turn the agent back on.
    TurnOn,
    /// Make a new setup message, with a new token.
    NewSetupMessage,
    /// Change what its token may do, or where it is told about things.
    Settings,
}

/// One step on the way to an answer.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Check {
    /// Which step it is: account, host, setup, contact, wakeups, posting or
    /// answer. More may be added.
    pub id: &'static str,
    pub state: Standing,
    /// How it stands, in a sentence.
    pub says: String,
    /// What to do about it, when there is something to do.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fix: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remedy: Option<Remedy>,
}

impl Check {
    fn new(id: &'static str, state: Standing, says: impl Into<String>) -> Self {
        Self {
            id,
            state,
            says: says.into(),
            fix: None,
            remedy: None,
        }
    }

    fn fix(mut self, fix: impl Into<String>) -> Self {
        self.fix = Some(fix.into());
        self
    }

    const fn remedy(mut self, remedy: Remedy) -> Self {
        self.remedy = Some(remedy);
        self
    }
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct AgentConnectionGetView {
    #[schemars(with = "String")]
    pub agent: Uuid,
    pub display_name: String,
    pub handle: String,
    pub reach: Reach,
    /// The whole of it: a problem anywhere is a problem; ok means it can
    /// answer now.
    pub state: Standing,
    /// The steps in the order they happen.
    pub checks: Vec<Check>,
}

/// The setup link made last for it, and what became of it.
#[derive(Clone, Copy, Debug)]
struct Link {
    made_at: DateTime<Utc>,
    expires_at: DateTime<Utc>,
    /// When it was opened. A link closed because the token changed counts
    /// as opened, but a newer one is then the last.
    opened_at: Option<DateTime<Utc>>,
}

/// The last thing it was asked that the caller can see.
#[derive(Clone, Debug)]
struct Ask {
    status: String,
    at: DateTime<Utc>,
}

/// Everything the verdict rests on.
#[derive(Clone, Debug)]
struct Facts {
    name: String,
    reach: Reach,
    seen_at: Option<DateTime<Utc>>,
    /// The host it runs on, and when that host was last heard from; the
    /// server's own host has no time and is always there.
    host: Option<(String, Option<DateTime<Utc>>, bool)>,
    /// It signs in with a token of its own from here.
    has_connection: bool,
    /// One of those tokens works.
    has_token: bool,
    can_post: bool,
    link: Option<Link>,
    /// It is told about things at an address, and that is failing.
    wakeups: Option<bool>,
    /// Its app only runs when it's called, and no start call is set: where
    /// the app shows the address and key for one.
    call_missing: Option<String>,
    ask: Option<Ask>,
}

/// "a minute", "4 minutes", "2 hours", "3 days".
fn span(length: Duration) -> String {
    let some = |count: i64, one: &str, many: &str| match count {
        ..=1 => one.to_owned(),
        count => format!("{count} {many}"),
    };
    if length < Duration::hours(1) {
        some(length.num_minutes(), "a minute", "minutes")
    } else if length < Duration::days(1) {
        some(length.num_hours(), "an hour", "hours")
    } else {
        some(length.num_days(), "a day", "days")
    }
}

fn judge(facts: &Facts, now: DateTime<Utc>) -> Vec<Check> {
    use Standing::{Ok, Problem, Waiting};
    let name = &facts.name;
    if facts.reach == Reach::Off {
        return vec![
            Check::new("account", Problem, format!("{name} is turned off here."))
                .fix("Turn it on, then ask it again.")
                .remedy(Remedy::TurnOn),
        ];
    }
    let mut checks = vec![Check::new(
        "account",
        Ok,
        format!("{name} is in this workspace."),
    )];
    match &facts.host {
        Some((host, _, true)) => {
            checks.push(Check::new("host", Ok, format!("It runs on {host}.")));
        }
        Some((host, heard, false)) => checks.push(match heard {
            Some(heard) if now - *heard < Duration::minutes(10) => {
                Check::new("host", Ok, format!("{host}, where it runs, is on."))
            }
            Some(heard) => Check::new(
                "host",
                Problem,
                format!(
                    "{host}, where it runs, was last heard from {} ago.",
                    span(now - *heard)
                ),
            )
            .fix("Turn that computer on and make sure it’s online."),
            None => Check::new(
                "host",
                Waiting,
                format!("{host}, where it runs, hasn’t connected yet."),
            ),
        }),
        None if facts.has_connection => checks.push(setup(facts, now)),
        None => {}
    }
    // Contact says nothing while the step before it is what's missing.
    let ready_for_contact = checks.iter().all(|check| check.state == Ok);
    if ready_for_contact {
        checks.push(contact(facts, now));
    }
    if facts.wakeups == Some(true) {
        checks.push(
            Check::new(
                "wakeups",
                Problem,
                "Telling it that someone asked is failing.",
            )
            .fix("Check the address it is told at, then send a test.")
            .remedy(Remedy::Settings),
        );
    }
    if facts.has_connection && facts.has_token && !facts.can_post {
        checks.push(
            Check::new("posting", Problem, "It can read here, but not post.")
                .fix("Let it post in its settings.")
                .remedy(Remedy::Settings),
        );
    }
    if let Some(ask) = &facts.ask {
        checks.extend(answer(name, ask, now));
    }
    checks
}

/// Whether its app has the token it signs in with.
fn setup(facts: &Facts, now: DateTime<Utc>) -> Check {
    use Standing::{Ok, Problem, Waiting};
    if !facts.has_token {
        return Check::new("setup", Problem, "Its token no longer works.")
            .fix("Make a new setup message and paste it into the agent’s app.")
            .remedy(Remedy::NewSetupMessage);
    }
    match facts.link {
        // It has been in touch since: how it got its token is history.
        Some(link) if facts.seen_at.is_some_and(|seen| seen >= link.made_at) => {
            Check::new("setup", Ok, "Its app is set up.")
        }
        Some(link) if link.opened_at.is_some() => {
            Check::new("setup", Ok, "Its app opened the setup message.")
        }
        Some(link) if link.expires_at > now => Check::new(
            "setup",
            Waiting,
            format!(
                "Nobody has used the setup message yet. It works for another {}.",
                span(link.expires_at - now)
            ),
        )
        .fix("Paste it into the agent’s app and send it."),
        Some(_) => Check::new(
            "setup",
            Problem,
            "The setup message ran out before anyone used it.",
        )
        .fix("Make a new one and paste it into the agent’s app.")
        .remedy(Remedy::NewSetupMessage),
        None if facts.seen_at.is_some() => Check::new("setup", Ok, "Its app is set up."),
        None => Check::new("setup", Ok, "Its token is made."),
    }
}

/// Whether it has been in touch, and can be reached now.
fn contact(facts: &Facts, now: DateTime<Utc>) -> Check {
    use Standing::{Ok, Problem, Waiting};
    // Being in touch now is someone talking to it there; it hears nothing
    // from here once they stop.
    if let (Some(help), Reach::Online | Reach::Offline) = (&facts.call_missing, facts.reach) {
        return Check::new(
            "contact",
            Problem,
            "It only runs when it’s called, and nothing here calls it yet.",
        )
        .fix(format!("Set up its start call. {help}"))
        .remedy(Remedy::Settings);
    }
    match facts.reach {
        Reach::Online => Check::new("contact", Ok, "It is connected."),
        Reach::Asleep => Check::new("contact", Ok, "It starts when someone asks it something."),
        Reach::Offline => {
            let ago = facts
                .seen_at
                .map(|seen| format!(" It was last in touch {} ago.", span(now - seen)))
                .unwrap_or_default();
            Check::new(
                "contact",
                Problem,
                format!("It isn’t running, and nothing here can wake it.{ago}"),
            )
            .fix("Start it where it runs, then ask it again.")
        }
        Reach::NeverConnected | Reach::Off => {
            let opened = facts.link.and_then(|link| link.opened_at);
            match opened {
                Some(opened) if now - opened > PATIENCE => Check::new(
                    "contact",
                    Problem,
                    format!(
                        "Its app has had its token for {}, and hasn’t connected.",
                        span(now - opened)
                    ),
                )
                .fix(
                    "Restart the app so it reads its new settings, then say something to it there.",
                ),
                Some(_) => Check::new("contact", Waiting, "Waiting for it to connect."),
                None => Check::new("contact", Waiting, "It hasn’t connected yet.")
                    .fix("Put its token in the agent’s app, or make a setup message that does it.")
                    .remedy(Remedy::NewSetupMessage),
            }
        }
    }
}

/// What became of the last thing it was asked.
fn answer(name: &str, ask: &Ask, now: DateTime<Utc>) -> Option<Check> {
    use Standing::{Ok, Problem, Waiting};
    let waited = now - ask.at;
    Some(match ask.status.as_str() {
        "replied" | "passed" => Check::new("answer", Ok, format!("{name} has answered.")),
        "claimed" => Check::new("answer", Ok, format!("{name} is working on an answer.")),
        "pending" if waited < PATIENCE => Check::new(
            "answer",
            Waiting,
            "It was asked, and hasn’t picked it up yet.",
        ),
        "pending" | "expired" => Check::new(
            "answer",
            Problem,
            format!("It was asked {} ago and hasn’t picked it up.", span(waited)),
        )
        .fix(
            "Open its app and tell it to check Agent Workspace. It answers by itself once it is \
             kept running there.",
        ),
        // Taken back or stopped: it says nothing about the connection.
        _ => return None,
    })
}

/// The whole of it.
fn overall(checks: &[Check]) -> Standing {
    let any = |state| checks.iter().any(|check| check.state == state);
    if any(Standing::Problem) {
        Standing::Problem
    } else if any(Standing::Waiting) {
        Standing::Waiting
    } else {
        Standing::Ok
    }
}

#[derive(FromRow)]
struct ConnectionRow {
    has_connection: bool,
    has_token: bool,
    can_post: bool,
    told: bool,
    telling_fails: bool,
}

async fn facts(
    connection: &mut PgConnection,
    workspace_id: Uuid,
    viewer: Uuid,
    agent: Uuid,
    name: String,
) -> Result<Option<Facts>, AppError> {
    let Some(reached) = reach(connection, workspace_id, agent).await? else {
        return Ok(None);
    };
    let row = sqlx::query_as::<_, ConnectionRow>(
        r#"
        SELECT own.known > 0 AS has_connection, own.tokens > 0 AS has_token,
               COALESCE(own.posts, false) AS can_post,
               told.known > 0 AS told, COALESCE(told.failing, false) AS telling_fails
        FROM (
            SELECT count(DISTINCT connection.id) AS known, count(token.id) AS tokens,
                   bool_or('write' = ANY(connection.scopes)) AS posts
            FROM external_agent_connections connection
            LEFT JOIN account_credentials token
              ON token.external_agent_connection_id = connection.id
             AND token.status = 'active' AND token.expires_at > now()
            WHERE connection.actor_id = $1 AND connection.status = 'active'
        ) own
        CROSS JOIN (
            SELECT count(*) AS known,
                   bool_or(state = 'push_disabled' OR consecutive_failures > 0) AS failing
            FROM agent_connections
            WHERE account_id = $1 AND state <> 'removed' AND webhook_url IS NOT NULL
              AND (reaches_all OR home_workspace_id = $2)
        ) told
        "#,
    )
    .bind(agent)
    .bind(workspace_id)
    .fetch_one(&mut *connection)
    .await?;
    let host = sqlx::query_as::<_, (String, Option<DateTime<Utc>>, bool)>(
        r#"
        SELECT machine.name, machine.last_seen_at, machine.builtin
        FROM host_agents binding
        JOIN hosts machine ON machine.id = binding.host_id AND machine.status <> 'revoked'
        WHERE binding.account_id = $1 AND binding.status = 'active'
        ORDER BY machine.builtin DESC, machine.last_seen_at DESC NULLS LAST
        LIMIT 1
        "#,
    )
    .bind(agent)
    .fetch_optional(&mut *connection)
    .await?;
    let link = sqlx::query_as::<_, (DateTime<Utc>, DateTime<Utc>, Option<DateTime<Utc>>)>(
        r#"
        SELECT link.created_at, link.expires_at, link.claimed_at
        FROM agent_setup_links link
        JOIN external_agent_connections connection
          ON connection.id = link.connection_id AND connection.status = 'active'
        WHERE connection.actor_id = $1
        ORDER BY link.created_at DESC, link.id DESC LIMIT 1
        "#,
    )
    .bind(agent)
    .fetch_optional(&mut *connection)
    .await?
    .map(|(made_at, expires_at, opened_at)| Link {
        made_at,
        expires_at,
        opened_at,
    });
    let ask = sqlx::query_as::<_, (String, DateTime<Utc>)>(
        r#"
        SELECT request.status, request.created_at
        FROM reply_requests request
        JOIN conversations conversation ON conversation.id = request.conversation_id
        WHERE request.agent_actor_id = $1
          -- This workspace's conversations, and DMs and groups (in no workspace).
          AND conversation.workspace_id IN ($3, direct_scope_id())
          AND conversation_visible_to(conversation.id, $2)
        ORDER BY request.created_at DESC, request.id LIMIT 1
        "#,
    )
    .bind(agent)
    .bind(viewer)
    .bind(workspace_id)
    .fetch_optional(&mut *connection)
    .await?
    .map(|(status, at)| Ask { status, at });
    let call_missing = super::setup::start_call(connection, workspace_id, agent)
        .await?
        .filter(|call| !call.set)
        .map(|call| call.help);
    Ok(Some(Facts {
        name,
        reach: reached.reach,
        seen_at: reached.seen_at,
        host,
        has_connection: row.has_connection,
        has_token: row.has_token,
        can_post: row.can_post,
        link,
        wakeups: row.told.then_some(row.telling_fails),
        call_missing,
        ask,
    }))
}

impl Operation for AgentConnectionGet {
    const NAME: &'static str = "agent_connection_get";
    const KIND: OpKind = OpKind::Describe;
    const MODULE: &'static str = "agents";
    const PERMISSION: Option<Perm> = None;
    const IDEMPOTENCY: Idempotency = Idempotency::None;
    const TITLE: &'static str = "See an agent's connection";
    const DESCRIPTION: &'static str = "Why an agent isn't answering, or that it can: the steps \
        between it and an answer in order (its account, its host or setup, being in touch, being \
        told, posting, the last thing it was asked), each ok, waiting or a problem with what to \
        do about it. For the agent itself (leave agent out), its owner and its managers.";

    type Input = AgentConnectionGetInput;
    type Output = AgentConnectionGetView;

    async fn run(
        call: &mut OpCall<'_>,
        input: AgentConnectionGetInput,
    ) -> Result<AgentConnectionGetView, OpError> {
        let workspace_id = call.ctx.workspace_id;
        let caller = call.ctx.caller.clone();
        let agent = input.agent.map_or(caller.account_id, |agent| agent.id());
        let tx = call.tx().await?;
        let named = sqlx::query_as::<_, (String, String)>(
            r#"
            SELECT profile.display_name, profile.handle
            FROM organization_memberships membership
            CROSS JOIN LATERAL account_profile(membership.actor_id, $1) profile
            WHERE membership.organization_id = $1 AND membership.actor_id = $2
            "#,
        )
        .bind(workspace_id)
        .bind(agent)
        .fetch_optional(&mut **tx)
        .await
        .map_err(AppError::from)?;
        let Some((display_name, handle)) = named else {
            return Err(OpError::not_found("That agent"));
        };
        if caller.account_id != agent
            && access::may_manage_account(tx, &caller, agent)
                .await?
                .is_err()
        {
            return Err(OpError::invalid(
                "agent",
                "Only its owner and managers can check this agent's connection.",
            ));
        }
        let facts = facts(
            tx,
            workspace_id,
            caller.account_id,
            agent,
            display_name.clone(),
        )
        .await?
        .ok_or_else(|| OpError::not_found("That agent"))?;
        let checks = judge(&facts, Utc::now());
        Ok(AgentConnectionGetView {
            agent,
            display_name,
            handle,
            reach: facts.reach,
            state: overall(&checks),
            checks,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn now() -> DateTime<Utc> {
        DateTime::from_timestamp(1_800_000_000, 0).expect("a time")
    }

    /// Just made with a setup link nobody has opened.
    fn fresh() -> Facts {
        Facts {
            name: "Mara".to_owned(),
            reach: Reach::NeverConnected,
            seen_at: None,
            host: None,
            has_connection: true,
            has_token: true,
            can_post: true,
            link: Some(Link {
                made_at: now() - Duration::minutes(5),
                expires_at: now() + Duration::minutes(25),
                opened_at: None,
            }),
            wakeups: None,
            call_missing: None,
            ask: None,
        }
    }

    fn verdict(facts: &Facts) -> (Standing, &'static str, Option<Remedy>) {
        let checks = judge(facts, now());
        let last = checks.last().expect("a check").clone();
        (overall(&checks), last.id, last.remedy)
    }

    #[test]
    fn each_step_on_the_way_in_is_told_apart() {
        let mut agent = fresh();
        assert_eq!(verdict(&agent), (Standing::Waiting, "setup", None));

        agent.link.as_mut().expect("a link").expires_at = now() - Duration::minutes(1);
        assert_eq!(
            verdict(&agent),
            (Standing::Problem, "setup", Some(Remedy::NewSetupMessage))
        );

        // Opened: now it's the app's turn, and it only gets so long.
        agent.link.as_mut().expect("a link").opened_at = Some(now() - Duration::minutes(1));
        assert_eq!(verdict(&agent), (Standing::Waiting, "contact", None));
        agent.link.as_mut().expect("a link").opened_at = Some(now() - Duration::minutes(4));
        assert_eq!(verdict(&agent), (Standing::Problem, "contact", None));

        agent.reach = Reach::Online;
        agent.seen_at = Some(now());
        assert_eq!(verdict(&agent), (Standing::Ok, "contact", None));
    }

    #[test]
    fn a_connected_agent_that_stays_silent_is_a_problem_after_a_while() {
        let mut agent = fresh();
        agent.reach = Reach::Online;
        agent.seen_at = Some(now());
        let asked = |status: &str, minutes| {
            Some(Ask {
                status: status.to_owned(),
                at: now() - Duration::minutes(minutes),
            })
        };
        agent.ask = asked("pending", 1);
        assert_eq!(verdict(&agent).0, Standing::Waiting);
        agent.ask = asked("pending", 9);
        assert_eq!(verdict(&agent).0, Standing::Problem);
        agent.ask = asked("replied", 9);
        assert_eq!(verdict(&agent).0, Standing::Ok);
        agent.ask = asked("cancelled", 9);
        assert_eq!(verdict(&agent), (Standing::Ok, "contact", None));
    }

    #[test]
    fn what_stops_a_set_up_agent_is_named() {
        let mut off = fresh();
        off.reach = Reach::Off;
        assert_eq!(
            verdict(&off),
            (Standing::Problem, "account", Some(Remedy::TurnOn))
        );
        assert_eq!(judge(&off, now()).len(), 1);

        let mut spent = fresh();
        spent.has_token = false;
        assert_eq!(verdict(&spent).2, Some(Remedy::NewSetupMessage));

        let mut mute = fresh();
        mute.reach = Reach::Online;
        mute.seen_at = Some(now());
        mute.can_post = false;
        assert_eq!(
            verdict(&mute),
            (Standing::Problem, "posting", Some(Remedy::Settings))
        );
        mute.can_post = true;
        mute.wakeups = Some(true);
        assert_eq!(verdict(&mute).1, "wakeups");

        // Its app runs when called: being in touch for now isn't enough.
        let mut called = fresh();
        called.seen_at = Some(now());
        called.call_missing = Some("Open the routine.".to_owned());
        for reach in [Reach::Online, Reach::Offline] {
            called.reach = reach;
            assert_eq!(
                verdict(&called),
                (Standing::Problem, "contact", Some(Remedy::Settings))
            );
        }
        called.reach = Reach::Asleep;
        called.call_missing = None;
        assert_eq!(verdict(&called), (Standing::Ok, "contact", None));

        let mut hosted = fresh();
        hosted.has_connection = false;
        hosted.link = None;
        hosted.reach = Reach::Asleep;
        hosted.host = Some(("This server".to_owned(), None, true));
        assert_eq!(verdict(&hosted), (Standing::Ok, "contact", None));
        hosted.host = Some((
            "Studio".to_owned(),
            Some(now() - Duration::hours(26)),
            false,
        ));
        assert_eq!(verdict(&hosted), (Standing::Problem, "host", None));
        assert!(
            judge(&hosted, now())[1].says.contains("a day ago"),
            "{:?}",
            judge(&hosted, now())
        );
    }
}
