//! Message wakes for start calls. Evaluate the same decision at selection,
//! before every POST, and when the receiver picks up the event. A rule
//! replaces only chat filters in its own space. Ordinary subscriptions,
//! assignment, watch and stop signals never pass through this override.
use std::collections::HashMap;

use crate::delivery::connections::Connection;
use rmcp::schemars::{self, JsonSchema};
use serde::Serialize;
use sqlx::{FromRow, PgConnection};
use uuid::Uuid;

use crate::{
    accounts::AccountKind, error::AppError, events::LoggedEvent, policy::OptionalChatWake,
};

pub(crate) fn chat_event(event: &LoggedEvent) -> bool {
    event.event_type.starts_with("message.")
        || matches!(
            event.event_type.as_str(),
            "reply.requested" | "reply.followup" | "comment.mentioned"
        )
}

/// Only a managed decision replaces a subscription. Fail closed on missing
/// rows. Reply events have no actor, so resolve the original message in
/// the database, never from the caller or the envelope.
pub(crate) async fn decisions(
    db: &mut PgConnection,
    connection: Uuid,
    positions: Vec<i64>,
) -> Result<HashMap<i64, String>, AppError> {
    if positions.is_empty() {
        return Ok(HashMap::new());
    }
    // Avoid joining message and thread data for unchanged subscribers.
    let original = sqlx::query_scalar::<_, bool>(
        "SELECT a.wake_mode='everyone' AND NOT EXISTS
          (SELECT 1 FROM agent_chat_wakes w WHERE w.connection_id=c.id)
         FROM agent_connections c JOIN actors a ON a.id=c.account_id
         WHERE c.id=$1 AND c.push_shape='call'",
    )
    .bind(connection)
    .fetch_optional(&mut *db)
    .await?;
    if original == Some(true) {
        return Ok(positions
            .into_iter()
            .map(|p| (p, "manual".to_owned()))
            .collect());
    }
    #[derive(FromRow)]
    struct Candidate {
        position: i64,
        decision: String,
        space_id: Option<Uuid>,
        sender_id: Option<Uuid>,
        author_kind: Option<String>,
        can_post: bool,
        automated: bool,
    }
    let candidates = sqlx::query_as::<_, Candidate>(
        r#"
        SELECT e.position, CASE
          WHEN NOT COALESCE(chat_sender_allowed(recipient, sender), false) THEN 'account'
          WHEN rule.connection_id IS NULL OR e.type = 'comment.mentioned' THEN 'manual'
          WHEN sender.id IS NULL OR sender.id = recipient.id OR channel.id IS NULL
            OR m.removed_at IS NOT NULL OR e.created_at < rule.enabled_at
            OR NOT conversation_visible_to(c.id, sender.id)
            OR author.actor_id IS NULL
            OR NOT conversation_visible_to(c.id, recipient.id)
            OR NOT EXISTS (SELECT 1 FROM project_memberships seat
                           WHERE seat.actor_id = recipient.id AND seat.project_id = e.space_id
                             AND seat.enabled)
            THEN 'unavailable'
          WHEN rule.senders IS NOT NULL AND NOT sender.id = ANY(rule.senders) THEN 'project'
          WHEN e.type IN ('reply.requested','reply.followup') AND r.mentioned
            AND (rule.future_mentions OR channel.id = ANY(rule.mentions || rule.all_messages))
            THEN CASE WHEN r.required THEN 'required' ELSE 'optional_tag' END
          -- A delayed scan must never turn old dry-run traffic into paid calls.
          WHEN e.created_at < cutoff.since THEN 'unavailable'
          -- The normal thread follower request must still be pending.
          -- Walk back only through adjacent superseded invitations.
          -- Stop at the first explicit addressee. Limit both each gap
          -- and the whole burst so a long thread cannot extend it forever.
          WHEN rule.follow_ups AND c.kind='thread' AND c.thread_status='Open' AND NOT r.required AND NOT r.mentioned
            AND r.chain_depth=0 AND r.follows_request_id IS NULL
            AND m.register='message'
            AND (rule.future_mentions OR channel.id=ANY(rule.mentions || rule.all_messages))
            AND NOT EXISTS (SELECT 1 FROM message_mentions tag WHERE tag.message_id=m.id)
            AND EXISTS (
              SELECT 1 FROM messages target
              WHERE target.conversation_id=c.id AND target.author_actor_id=recipient.id
                AND target.removed_at IS NULL AND conversation_visible_to(target.conversation_id,sender.id)
                AND target.id=COALESCE(m.reply_to_message_id,(
                  WITH RECURSIVE fragments(seq,at_time,reply_to,depth) AS (
                    SELECT here.sequence,m.created_at,m.reply_to_message_id,1
                    FROM conversation_entries here
                    WHERE here.message_id=m.id AND here.conversation_id=c.id
                    UNION ALL
                    SELECT prior.sequence,prev.created_at,prev.reply_to_message_id,f.depth+1
                    FROM fragments f
                    JOIN conversation_entries prior ON prior.conversation_id=c.id
                      AND prior.sequence=f.seq-1
                    JOIN messages prev ON prev.id=prior.message_id
                    JOIN reply_requests old ON old.message_id=prev.id AND old.agent_actor_id=recipient.id
                    WHERE f.reply_to IS NULL AND f.depth<8
                      AND prev.conversation_id=c.id AND conversation_visible_to(prev.conversation_id,recipient.id)
                      AND prev.removed_at IS NULL AND prev.author_actor_id=sender.id
                      AND NOT prev.automated AND prev.via_oauth_grant_id IS NULL AND prev.agent_run_id IS NULL AND prev.register='message'
                      AND old.status='superseded' AND NOT old.mentioned AND NOT old.required
                      AND old.chain_depth=0 AND old.follows_request_id IS NULL
                      AND prev.created_at>=cutoff.since
                      AND f.at_time BETWEEN prev.created_at AND prev.created_at+interval '8 seconds'
                      AND m.created_at<=prev.created_at+interval '24 seconds'
                      AND NOT EXISTS (SELECT 1 FROM message_mentions tag WHERE tag.message_id=prev.id)
                  )
                  SELECT reply_to FROM fragments WHERE reply_to IS NOT NULL
                )))
            THEN 'followup'
          -- Only original top-level posts by people. No runs, connected
          -- apps, working notes, own posts or bot-to-bot ambient replies.
          WHEN e.type = 'message.created' AND c.id = channel.id
            AND channel.id = ANY(rule.all_messages)
            AND m.register = 'message' AND m.reply_to_message_id IS NULL
            AND NOT EXISTS (SELECT 1 FROM message_mentions tag
                            WHERE tag.message_id = m.id AND tag.actor_id = recipient.id)
            AND NOT EXISTS (SELECT 1 FROM reply_requests tagged
                            WHERE tagged.message_id = m.id AND tagged.agent_actor_id = recipient.id
                              AND tagged.mentioned)
            THEN CASE WHEN rule.observe_only THEN 'observe' ELSE 'optional' END
          ELSE 'channel'
        END AS decision, e.space_id, sender.id AS sender_id, sender.account_kind AS author_kind,
        COALESCE(role_allows(author.role,author.role_id,$3),false) AS can_post,
        (m.automated IS NOT FALSE OR m.via_oauth_grant_id IS NOT NULL OR m.agent_run_id IS NOT NULL
         OR m.author_actor_id IS DISTINCT FROM sender.id) AS automated
        FROM events e
        JOIN agent_connections ac ON ac.id = $1 AND ac.push_shape = 'call'
        JOIN actors recipient ON recipient.id = ac.account_id
        LEFT JOIN agent_chat_wakes rule ON rule.connection_id = ac.id
            AND rule.space_id = e.space_id AND rule.workspace_id = e.workspace_id
        LEFT JOIN reply_requests r ON r.id = e.thing_id AND r.agent_actor_id = recipient.id
            AND e.type IN ('reply.requested','reply.followup')
        LEFT JOIN messages m ON m.id = COALESCE(r.message_id,e.thing_id)
            AND m.workspace_id = e.workspace_id
            AND conversation_visible_to(m.conversation_id,recipient.id)
        LEFT JOIN actors sender ON sender.id = CASE
            WHEN e.type IN ('reply.requested','reply.followup') THEN m.author_actor_id
            ELSE COALESCE(e.actor_account_id, m.author_actor_id) END
        LEFT JOIN project_memberships author ON author.actor_id=sender.id
            AND author.project_id=e.space_id AND author.enabled
        LEFT JOIN conversations c ON c.id = m.conversation_id AND c.project_id = e.space_id
            AND c.archived_at IS NULL AND conversation_visible_to(c.id,recipient.id)
        LEFT JOIN conversations channel ON channel.id = COALESCE(c.parent_channel_id,c.id)
            AND channel.kind = 'channel' AND channel.project_id = e.space_id
            AND channel.archived_at IS NULL AND conversation_visible_to(channel.id,recipient.id)
        CROSS JOIN LATERAL (
            SELECT greatest(rule.optional_since,
                CASE WHEN c.kind='channel' OR NOT rule.future_mentions
                     THEN (rule.channel_since->>channel.id::text)::timestamptz END) AS since
        ) cutoff
        WHERE e.position = ANY($2)
        "#,
    )
    .bind(connection)
    .bind(positions)
    .bind(OptionalChatWake::PERMISSION.key())
    .fetch_all(db)
    .await?;
    let mut decisions = HashMap::with_capacity(candidates.len());
    for candidate in candidates {
        let mut decision = candidate.decision;
        // A direct tag (including an optional working note) is addressed
        // work. Only unsolicited attention requires this extra permission.
        if matches!(decision.as_str(), "observe" | "optional" | "followup") {
            let allowed = match (
                candidate.sender_id,
                candidate.space_id,
                candidate.author_kind,
            ) {
                (Some(sender), Some(space), Some(kind)) => OptionalChatWake::allows(
                    AccountKind::parse(&kind)?,
                    candidate.can_post
                        && !crate::access::limit_hides(sender, space, OptionalChatWake::PERMISSION),
                    candidate.automated,
                ),
                _ => false,
            };
            if !allowed {
                decision = "channel".into();
            }
        }
        decisions.insert(candidate.position, decision);
    }
    Ok(decisions)
}

pub(crate) fn wants(
    decisions: &HashMap<i64, String>,
    event: &LoggedEvent,
    subscription: bool,
) -> bool {
    if !chat_event(event) {
        return subscription;
    }
    match decisions.get(&event.position).map(String::as_str) {
        Some("manual") => subscription,
        Some("required" | "optional_tag" | "optional" | "followup" | "observe") => true,
        _ => false,
    }
}

#[derive(Debug, Serialize, JsonSchema, FromRow)]
#[serde(rename_all = "camelCase")]
pub struct WakeHistory {
    #[serde(skip)]
    position: i64,
    #[sqlx(skip)]
    current_filter: Option<String>,
    channel: String,
    at: String,
    delivery: String,
    reply: Option<String>,
    taken: bool,
    attention: Option<String>,
    reason: Option<String>,
}

// Keep transport and reply state independent. A claim on another
// connection says nothing about the HTTP receiver. Only show channels
// still visible to both accounts.
pub(crate) async fn history(
    db: &mut PgConnection,
    c: &Connection,
    space: Uuid,
    viewer: Uuid,
) -> Result<Vec<WakeHistory>, AppError> {
    let mut rows = sqlx::query_as::<_, WakeHistory>(
                r#"WITH recent AS (
             SELECT e.position,e.created_at,COALESCE(ch.name,'Thread') AS channel,r.status AS reply,
                    d.state,d.wake_taken_at,d.chat_attention AS attention,CASE WHEN r.status='released' THEN r.reason END AS reason
             FROM events e
             LEFT JOIN reply_requests r ON (r.id=e.thing_id OR (e.type='message.created' AND r.message_id=e.thing_id)) AND r.agent_actor_id=$2
             LEFT JOIN deliveries d ON d.connection_id=$3 AND d.event_position=e.position
             JOIN conversations ch ON ch.id=COALESCE(r.conversation_id,e.access_thing_id,e.conversation_id)
             WHERE e.space_id=$1 AND e.created_at >= $5 AND e.position IS NOT NULL
               AND (e.type IN ('reply.requested','reply.followup') AND e.audience_account_id=$2
                    OR e.type IN ('message.created','message.mentioned') AND d.state IS NOT NULL)
               AND ch.project_id=$1 AND conversation_visible_to(ch.id,$4) AND conversation_visible_to(ch.id,$2)
             ORDER BY e.position DESC LIMIT 8
           )
           SELECT position,channel,to_char(created_at AT TIME ZONE 'UTC','YYYY-MM-DD"T"HH24:MI:SS"Z"') AS at,
               attention,reason,CASE WHEN attention='observe' THEN 'observed' ELSE COALESCE(state,CASE WHEN position<=$6 THEN 'filtered' ELSE 'waiting' END) END AS delivery,
               reply,wake_taken_at IS NOT NULL AS taken FROM recent ORDER BY position DESC"#,
            )
    .bind(space)
    .bind(c.account_id)
    .bind(c.id)
    .bind(viewer)
    .bind(c.created_at)
    .bind(c.push_cursor)
    .fetch_all(&mut *db).await?;
    // Explain today's rule separately from historical transport facts.
    let mut decisions = decisions(
        db,
        c.id,
        rows.iter()
            .filter(|r| matches!(r.delivery.as_str(), "filtered" | "skipped"))
            .map(|r| r.position)
            .collect(),
    )
    .await?;
    for row in &mut rows {
        row.current_filter = decisions.remove(&row.position);
    }
    Ok(rows)
}

#[derive(FromRow)]
pub(crate) struct Receipt {
    pub position: i64,
    pub guidance: String,
    pub owner_guidance: String,
    pub attention: String,
    pub pending: bool,
}

/// Lock the current receipt. Recheck relevance and visibility at pickup.
pub(crate) async fn receipt(
    db: &mut PgConnection,
    id: Uuid,
    event_id: Uuid,
    space: Uuid,
    workspace: Uuid,
    account: Uuid,
) -> Result<Option<Receipt>, AppError> {
    Ok(sqlx::query_as::<_, Receipt>(
        "SELECT e.position,w.guidance,a.wake_guidance AS owner_guidance,
                -- not null: attention: the chat_attention IN predicate excludes unclassified deliveries
                d.chat_attention AS attention,d.state='pending' AS pending
             FROM deliveries d
             JOIN actors a ON a.id=$5 AND a.accepts_reply_requests
             JOIN events e ON e.position=d.event_position AND e.id=d.event_id
             JOIN agent_chat_wakes w ON w.connection_id=d.connection_id AND w.space_id=e.space_id AND w.workspace_id=e.workspace_id
             WHERE d.connection_id=$1 AND d.event_id=$2 AND e.space_id=$3 AND e.workspace_id=$4
               AND d.state IN ('pending','delivered') AND d.wake_taken_at IS NULL AND d.chat_attention IN ('required','optional_tag','optional','followup')
               AND d.event_type IN ('reply.requested','reply.followup','message.created','message.mentioned')
               AND delivery_visible($5,e) AND delivery_still_relevant($5,e) FOR UPDATE OF d",
            )
    .bind(id)
    .bind(event_id)
    .bind(space)
    .bind(workspace)
    .bind(account)
    .fetch_optional(db).await?)
}
