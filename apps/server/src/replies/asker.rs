//! A2.15: who asked. An agent says what it acts on (`context`: a reply
//! request addressed to it, one of its runs, or an event it heard) and the
//! call is made for that request's asker, the run's requester or the
//! event's actor: every write records them (K1.25), and a role held to its
//! requester acts only within what they may do. Answering a reply request
//! (claiming, sending, passing) is made for its asker without being told.
//!
//! Only the agent itself can name its context: a reply request addressed
//! to someone else, another account's run or an event the caller wasn't
//! shown is refused, so nobody can write as if someone else had asked.

use serde::Deserialize;
use serde_json::Value;
use sqlx::PgConnection;
use uuid::Uuid;

use crate::{
    error::AppError,
    events::chain::{self, Cause},
    ops::OpError,
};

/// What a call says it acts on (`context` on any operation).
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Context {
    pub reply_request_id: Option<Uuid>,
    pub run_id: Option<Uuid>,
    #[serde(default, deserialize_with = "event_id")]
    pub event_id: Option<Uuid>,
}

/// An event's id as `event_list` gives it, or as a delivery writes it
/// (`evt_<id>`).
fn event_id<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Option<Uuid>, D::Error> {
    let Some(text) = Option::<String>::deserialize(deserializer)? else {
        return Ok(None);
    };
    Uuid::parse_str(text.strip_prefix("evt_").unwrap_or(&text))
        .map(Some)
        .map_err(serde::de::Error::custom)
}

const SHAPE: &str = "context names one of replyRequestId, runId or eventId, by id.";

/// `context` as a tool lists it. Every tool takes it.
pub fn schema() -> Value {
    serde_json::json!({
        "type": "object",
        "description": "What this call acts on, so it is made for whoever asked. Name one, by id.",
        "properties": {
            "replyRequestId": {
                "type": "string",
                "format": "uuid",
                "description": "A reply request addressed to you.",
            },
            "runId": {
                "type": "string",
                "format": "uuid",
                "description": "One of your runs.",
            },
            "eventId": {
                "type": "string",
                "description": "An event you were shown, by its id (a delivery's evt_ id works too).",
            },
        },
        "additionalProperties": false,
        "minProperties": 1,
        "maxProperties": 1,
    })
}

/// What `context` named: whose asking it was, and the wake the call acts on
/// (AWD-394).
#[derive(Clone, Copy, Debug, Default)]
pub struct Named {
    pub asker: Option<Uuid>,
    pub cause: Option<Cause>,
}

/// The asker and the wake `context` names for `caller`, or a refusal naming
/// `context`.
pub async fn resolve(
    connection: &mut PgConnection,
    caller: Uuid,
    context: Value,
) -> Result<Named, OpError> {
    let context: Context =
        serde_json::from_value(context).map_err(|_| OpError::invalid("context", SHAPE))?;
    let named = [
        context.reply_request_id.is_some(),
        context.run_id.is_some(),
        context.event_id.is_some(),
    ]
    .into_iter()
    .filter(|named| *named)
    .count();
    if named != 1 {
        return Err(OpError::invalid("context", SHAPE));
    }
    let found = if let Some(request) = context.reply_request_id {
        of_reply_request(&mut *connection, caller, request).await
    } else if let Some(run) = context.run_id {
        of_run(&mut *connection, caller, run).await
    } else if let Some(event) = context.event_id {
        of_event(&mut *connection, caller, event).await
    } else {
        Ok(None)
    }
    .map_err(|error| OpError::logged("context", &error))?;
    let Some(asker) = found else {
        return Err(OpError::invalid(
            "context",
            "That isn't a reply request addressed to you, one of your runs or an event you \
             were told of.",
        ));
    };
    let cause = if let Some(request) = context.reply_request_id {
        chain::of_request(connection, caller, request).await
    } else if let Some(run) = context.run_id {
        chain::of_run(connection, run).await
    } else if let Some(event) = context.event_id {
        chain::of_event(connection, event).await
    } else {
        Ok(None)
    }
    .map_err(|error| OpError::logged("context", &error))?;
    Ok(Named { asker, cause })
}

/// The asker of a reply request addressed to `caller`: who wrote the
/// message it asks about. `None` when it isn't addressed to them.
pub async fn of_reply_request(
    connection: &mut PgConnection,
    caller: Uuid,
    request: Uuid,
) -> Result<Option<Option<Uuid>>, AppError> {
    Ok(sqlx::query_scalar::<_, Uuid>(
        r#"
        SELECT message.author_actor_id
        FROM reply_requests request
        JOIN messages message ON message.id = request.message_id
        WHERE request.id = $1 AND request.agent_actor_id = $2
          AND conversation_visible_to(request.conversation_id, $2)
        "#,
    )
    .bind(request)
    .bind(caller)
    .fetch_optional(&mut *connection)
    .await?
    .map(|author| (author != caller).then_some(author)))
}

/// The requester of one of `caller`'s runs.
async fn of_run(
    connection: &mut PgConnection,
    caller: Uuid,
    run: Uuid,
) -> Result<Option<Option<Uuid>>, AppError> {
    Ok(crate::runs::store::get(&mut *connection, run)
        .await?
        .filter(|run| run.account_id == caller)
        .map(|run| run.requested_by_account_id.filter(|asker| *asker != caller)))
}

/// The actor of an event `caller` may be told of.
async fn of_event(
    connection: &mut PgConnection,
    caller: Uuid,
    event: Uuid,
) -> Result<Option<Option<Uuid>>, AppError> {
    Ok(crate::events::heard_actor(connection, caller, event)
        .await?
        .map(|actor| actor.filter(|actor| *actor != caller)))
}

/// Whose sight also bounds what `caller` reads in the current call: the
/// account it acts for, when one of `caller`'s roles is held to its
/// requester (K1.25). Such an agent (the workspace's assistant) is shared
/// by everyone who can ask it, so what it was told in one conversation
/// mustn't reach someone who couldn't read that conversation. `None` reads
/// as the caller alone.
pub async fn read_bound(
    connection: &mut PgConnection,
    caller: Uuid,
) -> Result<Option<Uuid>, AppError> {
    let Some(requester) = crate::access::acting::current().requested_by else {
        return Ok(None);
    };
    if requester == caller {
        return Ok(None);
    }
    let held = sqlx::query_scalar::<_, bool>(
        r#"
        SELECT EXISTS (
            SELECT 1 FROM organization_memberships membership
            JOIN workspace_roles role ON role.id = membership.role_id
            WHERE membership.actor_id = $1 AND membership.enabled AND role.act_within_requester
        ) OR EXISTS (
            SELECT 1 FROM project_memberships membership
            JOIN workspace_roles role ON role.id = membership.role_id
            WHERE membership.actor_id = $1 AND membership.enabled AND role.act_within_requester
        )
        "#,
    )
    .bind(caller)
    .fetch_one(&mut *connection)
    .await?;
    Ok(held.then_some(requester))
}

/// What answering reply request `request_id` acts as: the current call,
/// made for the request's asker when it is addressed to `caller`, and acting
/// on the wake that told them of it. A failed lookup leaves the call as it
/// was.
pub async fn acting_for_request(
    state: &crate::AppState,
    caller: Uuid,
    request_id: &str,
) -> crate::access::acting::Acting {
    let mut acting = crate::access::acting::current();
    let Some(request) = crate::ops::refs::parse_id(request_id) else {
        return acting;
    };
    let says_cause = acting.cause.is_some_and(|cause| cause.said());
    if acting.requested_by.is_some() && says_cause {
        return acting;
    }
    let Ok(mut connection) = crate::db::scoped_tx(&state.pool).await else {
        return acting;
    };
    if let Ok(Some(asker)) = of_reply_request(&mut connection, caller, request).await {
        acting.requested_by = acting.requested_by.or(asker);
        if !says_cause
            && let Ok(Some(cause)) = chain::of_request(&mut connection, caller, request).await
        {
            acting.cause = Some(cause);
        }
    }
    let _ = connection.commit().await;
    acting
}

#[cfg(test)]
mod tests {
    use super::Context;

    #[test]
    fn an_event_is_named_by_its_id_or_as_a_delivery_writes_it() {
        let id = uuid::Uuid::now_v7();
        for written in [id.to_string(), format!("evt_{id}")] {
            let context: Context =
                serde_json::from_value(serde_json::json!({ "eventId": written })).expect("context");
            assert_eq!(context.event_id, Some(id));
        }
        let none: Context = serde_json::from_value(serde_json::json!({})).expect("context");
        assert_eq!(none.event_id, None);
        assert!(
            serde_json::from_value::<Context>(serde_json::json!({ "eventId": "evt_nope" }))
                .is_err()
        );
    }
}
