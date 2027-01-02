//! The frame an open browser reads for a logged event. Browsers are told
//! about the changes they act on. Most are the typed notices
//! (`events::notice`): the frame names the event by its catalogue type,
//! the one name agents, webhooks and rules know it by, and carries the
//! notice's payload. A few are plain facts a screen refreshes on
//! ([`SIGNALS`], [`OWN_SIGNALS`]), framed with no more than each one's
//! listed keys. Who
//! hears it is the log's own audience (`subscriptions::Route`); the frame
//! adds nothing to that.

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

/// Facts that are no typed notice but that an open screen refreshes on
/// (AWD-244): the Docs tree, a sheet's named ranges and charts, outside
/// data's queries and connections. Each is filed for its space (or, in
/// [`PERSONAL_SIGNALS`], for one account), and with it the payload keys its frame keeps. A space's frame reaches everyone
/// in the space, among them people a restricted sheet or an unshared query
/// is kept from, so a frame names a thing only where a notice heard by the
/// same people already does (`sheet.updated` names its sheet) or where
/// everyone who reads the space may open the thing (an artifact). The
/// others name nothing: the screen reads its lists again, as itself.
pub(crate) const SIGNALS: &[(&str, &[&str])] = &[
    ("doc.tree_changed", &[]),
    ("sheet.ranges_changed", &["sheetId"]),
    ("sheet.charts_changed", &["sheetId"]),
    ("data_query.changed", &[]),
    ("data_connection.changed", &[]),
    ("agent_setup.changed", &[]),
    // Filed for the workspace's own space, whose members may all read the
    // list; it says only which workspace's.
    ("usual_members.changed", &["workspaceId"]),
    // An artifact is read by everyone who reads its space, so its frames
    // name it to no one who couldn't already open it. What changed (a
    // vote, a response, a design) is read by each screen as itself.
    ("artifact.created", &["artifactId"]),
    ("artifact.revised", &["artifactId"]),
    ("artifact.updated", &["artifactId"]),
    ("artifact.response_received", &["artifactId"]),
    ("artifact.response_reviewed", &["artifactId"]),
    ("artifact.votes_changed", &["artifactId"]),
    // A board's own notices already name it to its space; these say only
    // that its voting or timer is to be read again.
    ("whiteboard.voting_changed", &["whiteboardId"]),
    ("whiteboard.timer_changed", &["whiteboardId"]),
    // An opportunity's (and, for a private one, [`PERSONAL_SIGNALS`]): the
    // list is read again, as each screen's own account.
    ("opportunity.recorded", &[]),
    ("opportunity.updated", &[]),
    ("opportunity.responded", &[]),
    ("opportunity.taught", &[]),
    ("opportunity.due", &[]),
];

/// Events filed for one account that its own screens refresh on. The frame
/// reaches that account alone and carries nothing but the type: the screen
/// reads the list again, as itself.
pub(crate) const OWN_SIGNALS: &[&str] = &[
    // Your private notes, or ones you were let in to (or shut out of).
    "knowledge.changed",
];

/// The signals that may also be filed for one account: a private
/// opportunity's changes, filed once for each person who may read it, and
/// what is addressed to one. Such a frame is for that account alone, as a
/// notice to one account is.
pub(crate) const PERSONAL_SIGNALS: &[&str] = &[
    "opportunity.recorded",
    "opportunity.updated",
    "opportunity.responded",
    "opportunity.taught",
    "opportunity.due",
];

/// What a signal's frame carries of the payload it was logged with; None
/// for an event that is no signal.
fn signal_payload(event: &LoggedEvent) -> Option<serde_json::Value> {
    let (_, kept) = SIGNALS
        .iter()
        .find(|(name, _)| *name == event.event_type.as_str())?;
    let logged = event.payload.as_object()?;
    Some(serde_json::Value::Object(
        kept.iter()
            .filter_map(|key| Some(((*key).to_owned(), logged.get(*key)?.clone())))
            .collect(),
    ))
}

impl EventFrame {
    /// The frame of a logged event, rebuilt from the log on every
    /// instance's tail. None for an event that is neither a notice nor a
    /// signal, and for a notice the log filed for someone other than whom
    /// it names: one account's notice is heard by that account alone.
    pub(crate) fn of(event: &LoggedEvent) -> Option<Self> {
        if event.id.is_nil() || event.position < 1 {
            return None;
        }
        let filed_for = (event.audience == "account")
            .then_some(event.audience_account_id)
            .flatten();
        let (conversation_id, recipient, payload) = match Notice::of(event) {
            Some(notice) => {
                if notice.recipient() != filed_for {
                    return None;
                }
                (
                    notice.conversation_id(),
                    notice.recipient(),
                    notice.to_json().ok()?,
                )
            }
            // One account's own signal: heard by it alone, saying only that
            // something of its own changed.
            None if OWN_SIGNALS.contains(&event.event_type.as_str()) => {
                (None, Some(filed_for?), serde_json::json!({}))
            }
            // Any other signal is its space's to hear.
            None if event.audience == "space" => (None, None, signal_payload(event)?),
            // One account's only where the list says so, and then it is
            // named, so that no one else is sent it.
            None if PERSONAL_SIGNALS.contains(&event.event_type.as_str()) => {
                (None, Some(filed_for?), signal_payload(event)?)
            }
            None => return None,
        };
        Some(Self {
            event_id: event.id,
            event_cursor: event.position,
            version: FRAME_VERSION,
            // What is an account's own is in no space, as its DMs are in none.
            project_id: event.place().or_else(|| {
                OWN_SIGNALS
                    .contains(&event.event_type.as_str())
                    .then_some(crate::spaces::DIRECT)
            })?,
            conversation_id,
            recipient,
            event_type: event.event_type.clone(),
            occurred_at: event
                .created_at
                .format("%Y-%m-%dT%H:%M:%S%.6fZ")
                .to_string(),
            payload,
        })
    }
}
