//! Whether an agent can answer right now, as one honest word.
//!
//! "Active" used to mean only "nobody switched it off", so an agent whose
//! machine had been off for a day looked ready. Every screen that says how
//! an agent is doing asks here instead: when it was last heard from, and
//! whether anything can wake it.

use chrono::{DateTime, Duration, Utc};
use rmcp::schemars::{self, JsonSchema};
use serde::Serialize;
use sqlx::{FromRow, PgConnection};
use uuid::Uuid;

use crate::error::AppError;

/// Heard from within this long counts as online. A connection's last use is
/// written at most every five minutes, so anything shorter would flicker.
const HEARD_LATELY: Duration = Duration::minutes(10);

/// How an agent can be reached.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Reach {
    /// It was in touch in the last few minutes.
    Online,
    /// It isn't running, and starts when somebody asks it something.
    Asleep,
    /// It isn't in touch and nothing here can wake it.
    Offline,
    /// It has never been in touch.
    NeverConnected,
    /// It is paused or turned off here.
    Off,
}

impl Reach {
    fn of(facts: &Facts, now: DateTime<Utc>) -> Self {
        if !facts.active {
            Self::Off
        } else if facts.seen_at.is_some_and(|seen| now - seen < HEARD_LATELY) {
            Self::Online
        } else if facts.wakes {
            Self::Asleep
        } else if facts.seen_at.is_some() {
            Self::Offline
        } else {
            Self::NeverConnected
        }
    }

    /// The stored word, for a notification's detail.
    pub const fn key(self) -> &'static str {
        match self {
            Self::Online => "online",
            Self::Asleep => "asleep",
            Self::Offline => "offline",
            Self::NeverConnected => "never_connected",
            Self::Off => "off",
        }
    }

    /// Why nothing came back from an agent in this state, and what to do
    /// about it.
    pub fn silence(key: &str) -> &'static str {
        match key {
            "offline" => {
                "It isn't running, and nothing here can wake it. Start it, then ask again."
            }
            "never_connected" => "It has never connected. Finish setting it up, then ask again.",
            "off" => "It is turned off. Turn it on, then ask again.",
            _ => "It was told, but hasn't picked the message up.",
        }
    }
}

/// An agent's reach, with the time behind it.
#[derive(Clone, Copy, Debug)]
pub struct Reached {
    pub reach: Reach,
    pub seen_at: Option<DateTime<Utc>>,
}

#[derive(Debug, FromRow)]
struct Facts {
    account_id: Uuid,
    active: bool,
    seen_at: Option<DateTime<Utc>>,
    wakes: bool,
}

/// How each of `accounts` can be reached from `workspace_id`, or, for a DM
/// or group kept in no workspace (`None`), from anywhere it works. An
/// account that doesn't exist is left out.
pub async fn reach_of(
    connection: &mut PgConnection,
    workspace_id: impl Into<Option<Uuid>>,
    accounts: &[Uuid],
) -> Result<Vec<(Uuid, Reached)>, AppError> {
    let facts = sqlx::query_as::<_, Facts>(
        r#"
        SELECT actor.id AS account_id,
               actor.status = 'active'
                   AND (own.known = 0 OR own.active > 0) AS active,
               greatest(own.seen_at, carried.seen_at, host.seen_at) AS seen_at,
               COALESCE(carried.wakes, false) OR COALESCE(host.wakes, false)
                   -- One the workspace runs itself starts when it's asked.
                   OR actor.kind = 'execution_worker' AS wakes -- // kind-check: mechanical (how it is started)
        FROM actors actor
        CROSS JOIN LATERAL (
            SELECT count(*) AS known, count(*) FILTER (WHERE status = 'active') AS active,
                   max(last_used_at) AS seen_at
            FROM external_agent_connections
            WHERE actor_id = actor.id AND status <> 'removed'
        ) own
        CROSS JOIN LATERAL (
            SELECT max(last_seen_at) AS seen_at,
                   bool_or(webhook_url IS NOT NULL AND state = 'active'
                           AND (expires_at IS NULL OR expires_at > now())) AS wakes
            FROM agent_connections
            WHERE account_id = actor.id AND state <> 'removed'
              AND ($2::uuid IS NULL OR reaches_all OR home_workspace_id = $2)
        ) carried
        CROSS JOIN LATERAL (
            SELECT max(machine.last_seen_at) AS seen_at,
                   bool_or(machine.status = 'active') AS wakes
            FROM host_agents binding
            JOIN hosts machine ON machine.id = binding.host_id
            WHERE binding.account_id = actor.id AND binding.status = 'active'
              AND machine.status <> 'revoked'
        ) host
        WHERE actor.id = ANY($1)
        "#,
    )
    .bind(accounts)
    .bind(workspace_id.into())
    .fetch_all(connection)
    .await?;
    let now = Utc::now();
    Ok(facts
        .into_iter()
        .map(|facts| {
            (
                facts.account_id,
                Reached {
                    reach: Reach::of(&facts, now),
                    seen_at: facts.seen_at,
                },
            )
        })
        .collect())
}

/// The same for one agent.
pub async fn reach(
    connection: &mut PgConnection,
    workspace_id: Uuid,
    account: Uuid,
) -> Result<Option<Reached>, AppError> {
    Ok(reach_of(connection, workspace_id, &[account])
        .await?
        .pop()
        .map(|(_, reached)| reached))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts(active: bool, seen: Option<i64>, wakes: bool) -> Facts {
        Facts {
            account_id: Uuid::nil(),
            active,
            seen_at: seen.map(|minutes| Utc::now() - Duration::minutes(minutes)),
            wakes,
        }
    }

    #[test]
    fn an_agent_is_only_called_ready_when_it_is() {
        let now = Utc::now();
        for (active, seen, wakes, expected) in [
            (true, Some(2), false, Reach::Online),
            (true, Some(2), true, Reach::Online),
            (true, Some(21 * 60), true, Reach::Asleep),
            (true, Some(21 * 60), false, Reach::Offline),
            (true, None, false, Reach::NeverConnected),
            (true, None, true, Reach::Asleep),
            (false, Some(2), true, Reach::Off),
        ] {
            assert_eq!(Reach::of(&facts(active, seen, wakes), now), expected);
        }
    }

    #[test]
    fn every_silence_says_what_to_do() {
        for reach in [
            Reach::Online,
            Reach::Asleep,
            Reach::Offline,
            Reach::NeverConnected,
            Reach::Off,
        ] {
            assert!(Reach::silence(reach.key()).ends_with('.'));
        }
    }
}
