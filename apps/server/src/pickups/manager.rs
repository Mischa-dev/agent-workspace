//! A space led by an account that takes requests is managed by it: it sees
//! messages that name nobody first, hears of what is stuck, and looks the
//! space over every weekday morning. That look is an ordinary standing job,
//! made with the lead and gone with it, so it is listed, tried, changed and
//! stopped where every other one is.

use sqlx::{PgConnection, Postgres, Transaction};
use uuid::Uuid;

use crate::{
    automations::{self, Action, Conditions, CreateRule, Trigger},
    error::AppError,
    events::Caller,
    work_items::project_status::default_channel,
};

const MORNING: &str = "09:00";
const LOOK: &str = "Time for your look over this project. Get what is stuck moving, line up the \
    work that comes next, and tell us only what we should know or decide.";

/// Who leads a space now, and the standing job made for it.
async fn current(
    connection: &mut PgConnection,
    space_id: Uuid,
) -> Result<(Option<Uuid>, Option<Uuid>), AppError> {
    Ok(sqlx::query_as::<_, (Option<Uuid>, Option<Uuid>)>(
        "SELECT lead_actor_id, manager_rule_id FROM space_statuses WHERE space_id = $1",
    )
    .bind(space_id)
    .fetch_optional(connection)
    .await?
    .unwrap_or_default())
}

/// The same, read before the lead is changed. Two changes at once take
/// turns from here, so each removes the job the one before it made. The
/// space is locked, not its status: there may be no status yet.
pub(crate) async fn before_change(
    transaction: &mut Transaction<'_, Postgres>,
    space_id: Uuid,
) -> Result<(Option<Uuid>, Option<Uuid>), AppError> {
    sqlx::query("SELECT 1 FROM projects WHERE id = $1 FOR NO KEY UPDATE")
        .bind(space_id)
        .execute(&mut **transaction)
        .await?;
    current(transaction, space_id).await
}

/// The lead of a space changed from `before`: the old one's standing job
/// goes, and one is made for the new one where it takes requests and there
/// is a channel to ask it in. Leads who are people are asked nothing.
pub(crate) async fn lead_changed(
    transaction: &mut Transaction<'_, Postgres>,
    caller: &Caller,
    space_id: Uuid,
    before: (Option<Uuid>, Option<Uuid>),
    time_zone: Option<&str>,
) -> Result<(), AppError> {
    let (lead, _) = current(transaction, space_id).await?;
    if lead == before.0 {
        return Ok(());
    }
    if let Some(rule) = before.1 {
        automations::remove_in(transaction, caller, space_id, rule).await?;
    }
    let Some(lead) = lead.filter(|lead| *lead != caller.actor_id) else {
        return Ok(());
    };
    let Some((workspace_id, zone)) = sqlx::query_as::<_, (Uuid, String)>(
        r#"
        SELECT space.organization_id,
               COALESCE((SELECT zone.name FROM pg_timezone_names zone WHERE zone.name = $4),
                        (SELECT profile.time_zone FROM account_profiles profile
                         WHERE profile.account_id = $3), 'UTC')
        FROM projects space JOIN actors lead ON lead.id = $2
        WHERE space.id = $1 AND lead.accepts_reply_requests
        "#,
    )
    .bind(space_id)
    .bind(lead)
    .bind(caller.actor_id)
    .bind(time_zone)
    .fetch_optional(&mut **transaction)
    .await?
    else {
        return Ok(());
    };
    let Some(channel) = default_channel(transaction, space_id, lead).await? else {
        return Ok(());
    };
    let request = CreateRule {
        name: "Manager's morning look".to_owned(),
        trigger: Trigger::Schedule {
            frequency: "weekly".to_owned(),
            every: 1,
            weekdays: vec![1, 2, 3, 4, 5],
            month_day: None,
            time: MORNING.to_owned(),
            timezone: zone,
        },
        conditions: Conditions::default(),
        actions: vec![Action::AskAgent {
            account_id: lead,
            prompt: LOOK.to_owned(),
            conversation_id: Some(channel),
        }],
        enabled: Some(true),
    };
    let prepared = match automations::prepare_in(transaction, caller, space_id, request, &[]).await
    {
        Ok(prepared) => prepared,
        // Whoever set the lead can't see that channel or make standing
        // jobs: the lead still leads, without one.
        Err(AppError::NotFound(_) | AppError::Forbidden) => return Ok(()),
        Err(error) => return Err(error),
    };
    let rule = automations::insert(transaction, caller, workspace_id, space_id, &prepared).await?;
    sqlx::query("UPDATE space_statuses SET manager_rule_id = $2 WHERE space_id = $1")
        .bind(space_id)
        .bind(rule)
        .execute(&mut **transaction)
        .await?;
    Ok(())
}

/// Whether `account` manages the space a request was made in.
pub(crate) async fn manages(
    connection: &mut PgConnection,
    request_id: Uuid,
    account: Uuid,
) -> Result<bool, AppError> {
    Ok(sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS (SELECT 1 FROM reply_requests request \
                        JOIN space_statuses led ON led.space_id = request.project_id \
                        WHERE request.id = $1 AND led.lead_actor_id = $2)",
    )
    .bind(request_id)
    .bind(account)
    .fetch_one(connection)
    .await?)
}

/// Added to what a manager is told when it picks something up.
pub(crate) const MANAGER_WORDS: &str = " You manage this project: keep it moving without being \
    asked. Know its goal (space_overview_get) and where it stands (task_list, task_offer_list, \
    task_waiting_list). Turn what people want into tasks with clear criteria and set the next \
    ones to a ready status, a few at a time: each finds someone to do it and someone else to \
    check it by itself. Assign a task only when it must be one agent in particular. Look first \
    at what is stuck: blocked, waiting on nobody, or offered and not taken. Don't start work \
    nobody asked for: propose it in a line. Bring people only what they must decide, as one \
    short list with your recommendation, and record what was decided (decision_record). When \
    the state of the project changed, post an update with space_status_update_create. When \
    nothing needs anyone, say so in a line.";
