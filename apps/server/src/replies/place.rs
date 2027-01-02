//! Where an answer goes (AWD-369). Something asked in a channel can be
//! answered in the channel itself, quoting the message, or in the thread
//! under it. The agent says which (`reply_send`'s `place`); left out, a
//! short answer stands in the channel, and what comes with work goes in the
//! thread: once anything is said or asked there, or a run works there, the
//! rest stays with it.
//!
//! The thread is made when the request is claimed, so everything that
//! belongs to one ask (its queue, its session, its follow-ups) has one key.
//! Until something happens in it nobody is shown it: a quick answer leaves
//! no empty thread behind.

use rmcp::schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sqlx::{FromRow, Postgres, Transaction};
use uuid::Uuid;

use crate::error::AppError;

/// Where an agent wants its answer.
#[derive(Clone, Copy, Debug, Deserialize, Eq, JsonSchema, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
#[schemars(crate = "rmcp::schemars")]
pub(crate) enum AnswerPlace {
    /// In the channel, quoting the message.
    Channel,
    /// In the thread under the message.
    Thread,
}

/// SQL, as a literal: nothing happened yet in `thread`, which was made for
/// an agent to answer in.
macro_rules! only_opened {
    () => {
        concat!(
            "(thread.next_entry_sequence = 1 \
              AND EXISTS (SELECT 1 FROM reply_requests heard WHERE heard.thread_id = thread.id) \
              AND NOT EXISTS (SELECT 1 FROM requests question \
                              WHERE question.conversation_id = thread.id) \
              AND NOT ",
            crate::runs::sql::run_in_thread!(),
            ")"
        )
    };
}
pub(crate) use only_opened;

/// SQL, for a list of threads (`thread`): leaves out one that was only
/// opened to be answered in. Nobody spoke, so there is nothing to open.
pub(crate) const SOMETHING_SAID: &str = concat!("NOT ", only_opened!());

/// SQL: the conversation the answer to `request` goes in unless its agent
/// says otherwise, and where its work shows until then.
pub(crate) const ANSWERS_IN: &str = concat!(
    "(CASE WHEN EXISTS (\
     -- visibility: whether a request's own thread is in use; the query around it checks sight\n \
                        SELECT 1 FROM conversations thread \
                        JOIN conversations asked_in ON asked_in.id = thread.parent_channel_id \
                        WHERE thread.id = request.thread_id AND asked_in.kind = 'channel' \
                          AND asked_in.id = request.conversation_id AND ",
    only_opened!(),
    ") THEN request.conversation_id \
      ELSE COALESCE(request.thread_id, request.conversation_id) END)"
);

/// Where one answer is posted.
pub(crate) struct Posts {
    pub conversation_id: Uuid,
    /// In a channel, the message it answers: it quotes it.
    pub quotes: Option<Uuid>,
    /// The other place its files may have been uploaded for.
    pub other: Option<Uuid>,
}

#[derive(FromRow)]
struct Places {
    asked_in: Uuid,
    thread_id: Option<Uuid>,
    message_id: Uuid,
    in_channel: bool,
    can_quote: bool,
    answers_in: Uuid,
    /// Where it was answered already: the same answer sent again goes there.
    answered_in: Option<Uuid>,
}

/// Where the answer of `account` to `request_id` is posted. `None` when the
/// request isn't one it can reach.
pub(crate) async fn of_answer(
    transaction: &mut Transaction<'_, Postgres>,
    request_id: Uuid,
    account: Uuid,
    project_id: Uuid,
    reach: &crate::access::Bounds,
    wanted: Option<AnswerPlace>,
    final_reply: bool,
) -> Result<Option<Posts>, AppError> {
    let Some(places) = sqlx::query_as::<_, Places>(&format!(
        r#"
        SELECT request.conversation_id AS asked_in, request.thread_id, request.message_id,
               asked_in.kind = 'channel' AS in_channel, {ANSWERS_IN} AS answers_in,
               asked.removed_at IS NULL AS can_quote, answer.conversation_id AS answered_in
        FROM reply_requests request
        JOIN messages asked ON asked.id = request.message_id
        JOIN conversations asked_in ON asked_in.id = request.conversation_id
        LEFT JOIN messages answer ON answer.id = request.reply_message_id
        WHERE request.id = $1 AND request.agent_actor_id = $2
          AND COALESCE(request.project_id, direct_scope_id()) IN ($3, direct_scope_id())
          AND credential_reaches(request.project_id, request.conversation_id,
                                 $4::uuid[], $5::uuid[])
        -- visibility: the agent's own request; the send checks it may post there
        "#
    ))
    .bind(request_id)
    .bind(account)
    .bind(project_id)
    .bind(&reach.spaces)
    .bind(&reach.direct)
    .fetch_optional(&mut **transaction)
    .await?
    else {
        return Ok(None);
    };
    let thread = places.thread_id.unwrap_or(places.asked_in);
    let conversation_id = match (wanted, places.answered_in) {
        (_, Some(answered_in)) if final_reply => answered_in,
        (Some(AnswerPlace::Channel), _) => places.asked_in,
        (Some(AnswerPlace::Thread), _) => thread,
        // More is coming: work, which has its thread.
        (None, _) if !final_reply => thread,
        (None, _) => places.answers_in,
    };
    Ok(Some(Posts {
        conversation_id,
        // A removed message can't be quoted; the send says it is gone.
        quotes: (places.in_channel && places.can_quote && conversation_id == places.asked_in)
            .then_some(places.message_id),
        other: places.thread_id.map(|thread| {
            if conversation_id == thread {
                places.asked_in
            } else {
                thread
            }
        }),
    }))
}

/// Where the answer to something asked in a channel goes when its agent
/// doesn't say.
pub(crate) async fn goes_in(
    transaction: &mut Transaction<'_, Postgres>,
    request_id: Uuid,
) -> Result<AnswerPlace, AppError> {
    let in_channel = sqlx::query_scalar::<_, bool>(&format!(
        "SELECT {ANSWERS_IN} = request.conversation_id FROM reply_requests request \
         WHERE request.id = $1"
    ))
    .bind(request_id)
    .fetch_one(&mut **transaction)
    .await?;
    Ok(if in_channel {
        AnswerPlace::Channel
    } else {
        AnswerPlace::Thread
    })
}
