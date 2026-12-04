//! The frame an open browser reads for a logged event. Browsers are told
//! about the changes they act on, which are the typed notices
//! (`events::notice`): the frame names the event by its catalogue type,
//! the one name agents, webhooks and rules know it by, and carries the
//! notice's payload. Who hears it is the log's own audience
//! (`subscriptions::Route`); the frame adds nothing to that.

use serde::Serialize;
use uuid::Uuid;

use crate::events::{LoggedEvent, notice::Notice};

/// The version of the frame's own fields.
pub const FRAME_VERSION: i32 = 1;

#[derive(Clone, Debug, Serialize)]
pub(crate) struct EventFrame {
    pub event_id: Uuid,
    /// The event's position in the log.
    pub event_cursor: i64,
    pub version: i32,
    /// The space, or the direct scope for a DM's or group's event.
    pub project_id: Uuid,
    #[serde(rename = "conversationId")]
    pub conversation_id: Option<Uuid>,
    /// The one account it is for, when it is for one alone.
    #[serde(skip)]
    pub(crate) recipient: Option<Uuid>,
    /// The event's catalogue type.
    #[serde(rename = "type")]
    pub event_type: String,
    pub occurred_at: String,
    pub payload: serde_json::Value,
}

impl EventFrame {
    /// The frame of a logged event, rebuilt from the log on every
    /// instance's tail. None for an event that is no notice, and for a
    /// notice the log filed for someone other than whom it names: one
    /// account's notice is heard by that account alone.
    pub(crate) fn of(event: &LoggedEvent) -> Option<Self> {
        let notice = Notice::of(event)?;
        let filed_for = (event.audience == "account")
            .then_some(event.audience_account_id)
            .flatten();
        if notice.recipient() != filed_for || event.id.is_nil() || event.position < 1 {
            return None;
        }
        Some(Self {
            event_id: event.id,
            event_cursor: event.position,
            version: FRAME_VERSION,
            project_id: event.place()?,
            conversation_id: notice.conversation_id(),
            recipient: notice.recipient(),
            event_type: event.event_type.clone(),
            occurred_at: event
                .created_at
                .format("%Y-%m-%dT%H:%M:%S%.6fZ")
                .to_string(),
            payload: notice.to_json().ok()?,
        })
    }
}
