//! Change notices: the typed events the write paths emit for open browsers,
//! the notifier and the board. A notice is an event like any other (K3):
//! `send` stages it in the log, in the change's own transaction, under its
//! catalogue name, so a rollback leaves nothing and a commit is heard by
//! every reader of the log. Each payload names what changed by id (AGENTS.md
//! rule 10).
//!
//! `Notice::of` reads one back from a logged event, strictly: an event of
//! the same type whose payload has another shape is no notice. Realtime
//! frames an event for browsers when it is one (`realtime::frame`), and the
//! notifier decides whom to tell from the same typed payload.

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::json;
use sqlx::{FromRow, Postgres, Transaction};
use uuid::Uuid;

use super::{Audience, EventType, LoggedEvent, NewEvent, catalog};
use crate::{domain::RunState, error::AppError};

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NoticeConversationKind {
    Channel,
    Thread,
    Dm,
    Group,
    /// A thing's comments (C1.3).
    Comments,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ConversationCreatedPayload {
    pub conversation_id: Uuid,
    pub kind: NoticeConversationKind,
    pub version: i64,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ConversationUpdatedPayload {
    pub conversation_id: Uuid,
    pub version: i64,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReplyRequestsUpdatedPayload {
    pub conversation_id: Uuid,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ConversationArchivedPayload {
    pub conversation_id: Uuid,
    pub version: i64,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MessageCreatedPayload {
    pub conversation_id: Uuid,
    pub message_id: Uuid,
    pub sequence: i64,
    pub author_actor_id: Uuid,
    /// The id the sender's client gave the message (its `clientRequestId`),
    /// so a client recognises its own message when it comes back (A2.12).
    /// An id the client chose, never content.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_message_id: Option<String>,
}

/// A message was edited or removed. IDs and the revision only: never put
/// message text in a notice payload, because it is stored in the event log
/// and a removed message's text must vanish everywhere.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MessageUpdatedPayload {
    pub conversation_id: Uuid,
    pub message_id: Uuid,
    pub revision: i32,
    pub removed: bool,
}

/// Someone added or took away a reaction on a message. IDs only: browsers
/// refetch the reactions over HTTP, so no emoji, counts or names are stored
/// here or sent to anyone.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MessageReactionsUpdatedPayload {
    pub conversation_id: Uuid,
    pub message_id: Uuid,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReadStateUpdatedPayload {
    pub conversation_id: Uuid,
    pub actor_id: Uuid,
    pub highest_seen_sequence: i64,
    pub version: i64,
}

/// Someone was removed from a group (or left it). IDs and the group's version
/// only. Delivered only to the removed actor, and on purpose without a
/// conversation scope: they can no longer see the group, and this is how
/// their open browsers learn to drop what they hold of it.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ConversationMemberRemovedPayload {
    pub conversation_id: Uuid,
    pub actor_id: Uuid,
    pub version: i64,
}

/// Someone was added to a group or private channel (K4.11). IDs and the
/// conversation's version only; scoped to the conversation, so everyone who
/// can see it now, the new member included, hears it.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ConversationMemberAddedPayload {
    pub conversation_id: Uuid,
    pub actor_id: Uuid,
    pub version: i64,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AgentRunUpdatedPayload {
    pub conversation_id: Uuid,
    pub agent_run_id: Uuid,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<RunState>,
}

/// A1: a run changed, whoever runs it (the stopgap until K3's log carries
/// `run.*` events). IDs and the state only; `change` names what happened
/// (`opened`, `updated`, `activity`, `finished`, `liveness_changed`,
/// `result_added`, `usage_updated`, `changes_reported`, `cancel`).
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RunChangedPayload {
    pub run_id: Uuid,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conversation_id: Option<Uuid>,
    pub change: String,
    pub state: String,
    pub version: i64,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WorkItemUpdatedPayload {
    pub work_item_id: Uuid,
    pub version: i64,
    /// Where the task sits on the board after the change, so open boards
    /// can move the card in place instead of refetching. IDs only, like the
    /// rest of a notice: no titles or other text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placement: Option<WorkItemPlacement>,
}

/// A task's column and neighbours on the board: the cards just before and
/// after it among tasks with the same status and archived state, in board
/// order. Either neighbour is absent at the ends of the column.
#[derive(Clone, Debug, Deserialize, Eq, FromRow, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WorkItemPlacement {
    pub status_id: Uuid,
    pub archived: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before_id: Option<Uuid>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProjectMembershipUpdatedPayload {
    pub project_id: Uuid,
    pub actor_id: Uuid,
    pub version: i64,
}

/// Who manages an agent or app account changed (K1.4): delivered to the
/// manager named or un-named (`actorId`), whose screens refetch what they
/// may manage. Ids only.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AccountManagersChangedPayload {
    /// The manager whose rights changed.
    pub actor_id: Uuid,
    /// The agent or app account.
    pub account_id: Uuid,
    pub workspace_id: Uuid,
    /// Whether they are a manager now.
    pub managing: bool,
}

/// Someone's status changed (C2.15): delivered to each space they're in
/// where it shows, whose screens refetch it. Ids only.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AccountStatusChangedPayload {
    pub account_id: Uuid,
    /// The workspace of a status shown only there; None for one shown
    /// everywhere.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_id: Option<Uuid>,
}

/// Someone's profile or avatar changed (C2.17): delivered to each space
/// they're in, whose screens read it again. Ids only.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AccountProfileChangedPayload {
    pub account_id: Uuid,
    /// Its name or handle changed: whatever shows the account reads again.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub renamed: bool,
}

/// Someone's notifications changed (one was added or came back unread). The
/// recipient's ID only: delivered to them alone, and browsers refetch the
/// inbox over HTTP.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NotificationsUpdatedPayload {
    pub actor_id: Uuid,
}

/// A whiteboard's scene or details changed. IDs and counters only: open
/// boards fetch the elements changed since their `sceneSeq` over HTTP. The
/// envelope's project is the board's project, or the workspace's Messages
/// space for a board without one; realtime delivers it to whoever
/// `whiteboard_visible_to` allows, not to that project's members.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WhiteboardUpdatedPayload {
    pub whiteboard_id: Uuid,
    pub scene_seq: i64,
    pub version: i64,
}

/// A page's content or details changed. The page's ID and version only:
/// open editors fetch the changes they lack over HTTP, so no page text is
/// stored in the event or sent to anyone.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PageUpdatedPayload {
    pub page_id: Uuid,
    pub version: i64,
}

/// A page's comments or suggestions changed (AWD-53). The page's ID only:
/// open pages fetch the discussion over HTTP.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PageDiscussionUpdatedPayload {
    pub page_id: Uuid,
}

/// A collection, its fields or views, or some of its records changed
/// (AWD-90). IDs only: open screens fetch what they show over HTTP, so no
/// record's title or values are stored in the event or sent to anyone.
/// `record_ids` names the records a write changed (at most
/// `MAX_COLLECTION_EVENT_RECORDS`); none means the collection itself
/// changed, or more records than that did.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CollectionUpdatedPayload {
    pub collection_id: Uuid,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub record_ids: Vec<Uuid>,
    /// "computed" when only worked-out values changed (rollups after a
    /// related record changed); absent for a write.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cause: Option<String>,
}

/// The most records one `collection.updated` names; a larger change names
/// none, and open screens refetch what they show.
pub const MAX_COLLECTION_EVENT_RECORDS: usize = 100;

/// A sheet's cells, tabs or name changed (AWD-54). IDs and the revision
/// only: open screens fetch the sheet again over HTTP when theirs is older.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SheetUpdatedPayload {
    pub sheet_id: Uuid,
    pub revision: i64,
}

/// A shared dashboard's name, tiles or place changed, or it was removed
/// (T1.32). IDs and the version only: open screens fetch it again.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DashboardUpdatedPayload {
    pub dashboard_id: Uuid,
    pub version: i64,
}

/// The most modules one `space.modules_changed` names.
pub const MAX_MODULE_EVENT_SWITCHES: usize = 200;

/// A space's own module switches changed (M1.2): which modules, on or off.
/// Module ids only; open screens and other processes read the switches
/// again.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProjectModulesUpdatedPayload {
    pub workspace_id: Uuid,
    pub project_id: Uuid,
    /// Module id to on.
    pub changed: std::collections::BTreeMap<String, bool>,
}

/// A workspace's own emoji changed (C2.19): one added, retired or brought
/// back. Sent to each space of the workspace, whose reaction pickers read
/// the list again. Ids only.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CustomEmojiChangedPayload {
    pub workspace_id: Uuid,
    pub project_id: Uuid,
    pub emoji_id: Uuid,
}

/// A workspace's guards changed (A2.27): one made, changed or removed.
/// Sent to the workspace's own space; guard lists read them again. Ids
/// only.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GuardsChangedPayload {
    pub workspace_id: Uuid,
    pub project_id: Uuid,
}

/// A workspace's budgets changed (A2.14): one set, changed or removed.
/// Sent to the workspace's own space; budget lists read them again. Ids
/// only.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BudgetsChangedPayload {
    pub workspace_id: Uuid,
    pub project_id: Uuid,
}

/// Someone's draft changed (C2.28): saved or cleared on one of their
/// devices. Their id only, delivered to them alone; their open draft lists
/// read again over HTTP.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MessageDraftChangedPayload {
    pub actor_id: Uuid,
}

/// Someone's keyword alerts changed (C2.13). Their id only, delivered to
/// them alone; their open settings read the list again over HTTP.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NotificationKeywordsChangedPayload {
    pub actor_id: Uuid,
}

/// Who looks at a new problem with the server first changed (AWD-301). The
/// account that set it, delivered to it alone; its open Server page reads
/// the list again.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ServerFirstLookChangedPayload {
    pub actor_id: Uuid,
}

/// Someone approved an update of the app, or described a change in one.
/// Their id only, delivered to them alone; their other devices read the
/// list again.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ServerUpdateChangedPayload {
    pub actor_id: Uuid,
}

/// Someone's theme changed (made, changed, offered or deleted). Their id
/// and the theme's only, delivered to them alone; their other devices read
/// the theme again over HTTP.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ThemeChangedPayload {
    pub actor_id: Uuid,
    pub theme_id: Uuid,
}

/// A theme a workspace offers changed, or one started or stopped being
/// offered. Ids only, delivered in the workspace's own space; open theme
/// lists read again.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WorkspaceThemesChangedPayload {
    pub workspace_id: Uuid,
    pub project_id: Uuid,
    pub theme_id: Uuid,
}

/// A built module was made, changed, switched or archived (M1.6), or a
/// connected module installed, re-read, approved or revoked (M1.13). Ids
/// only, delivered in the module's space, or for a workspace-wide one the
/// workspace's own space (`whole_workspace`); module lists read again.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ModuleChangedPayload {
    pub workspace_id: Uuid,
    pub project_id: Uuid,
    pub module_id: Uuid,
    pub change: ModuleChange,
    pub whole_workspace: bool,
}

/// What happened to a module, which names its event.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ModuleChange {
    Created,
    Updated,
    Switched,
    Removed,
    Connected,
}

/// Someone's sidebar sections changed (C2.9). Their id only, delivered to
/// them alone; their other tabs read their sidebar again over HTTP.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SidebarChangedPayload {
    pub actor_id: Uuid,
}

/// Someone's saved searches changed (C2.26). Their id only, delivered to
/// them alone; their other tabs read the list again.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SavedSearchesChangedPayload {
    pub actor_id: Uuid,
}

/// What someone follows changed (A2.9): for them alone; their other tabs
/// read it again.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FollowsChangedPayload {
    pub actor_id: Uuid,
}

/// Someone's saved inbox views changed (C2.11). Their id only, delivered to
/// them alone; their other tabs read the views again.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct InboxViewsChangedPayload {
    pub actor_id: Uuid,
}

/// Who may message someone changed for them (C2.39): a block, or a message
/// request answered. Their id only, delivered to them alone; their screens
/// read the DM's standing again. A blocked account is never told.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DmRulesChangedPayload {
    pub actor_id: Uuid,
}

/// A workspace's lifecycle changed (H1.24): suspended, resumed, deletion
/// scheduled or kept. Ids and the state only; open screens refetch the
/// session. Delivered in the workspace's own space.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WorkspaceLifecycleChangedPayload {
    pub workspace_id: Uuid,
    /// The workspace's own space, which carries the envelope.
    pub project_id: Uuid,
    /// `active`, `importing`, `suspended` or `deleting`.
    pub lifecycle: String,
}

/// One change, typed. The variant's payload is the event's payload.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Notice {
    ConversationCreated(ConversationCreatedPayload),
    ConversationUpdated(ConversationUpdatedPayload),
    ReplyRequestsUpdated(ReplyRequestsUpdatedPayload),
    ConversationArchived(ConversationArchivedPayload),
    MessageCreated(MessageCreatedPayload),
    MessageUpdated(MessageUpdatedPayload),
    MessageReactionsUpdated(MessageReactionsUpdatedPayload),
    ReadStateUpdated(ReadStateUpdatedPayload),
    ConversationMemberRemoved(ConversationMemberRemovedPayload),
    ConversationMemberAdded(ConversationMemberAddedPayload),
    AgentRunUpdated(AgentRunUpdatedPayload),
    RunChanged(RunChangedPayload),
    WorkItemUpdated(WorkItemUpdatedPayload),
    ProjectMembershipUpdated(ProjectMembershipUpdatedPayload),
    NotificationsUpdated(NotificationsUpdatedPayload),
    AccountManagersChanged(AccountManagersChangedPayload),
    AccountStatusChanged(AccountStatusChangedPayload),
    AccountProfileChanged(AccountProfileChangedPayload),
    WhiteboardUpdated(WhiteboardUpdatedPayload),
    PageUpdated(PageUpdatedPayload),
    PageDiscussionUpdated(PageDiscussionUpdatedPayload),
    CollectionUpdated(CollectionUpdatedPayload),
    SheetUpdated(SheetUpdatedPayload),
    DashboardUpdated(DashboardUpdatedPayload),
    ProjectModulesUpdated(ProjectModulesUpdatedPayload),
    CustomEmojiChanged(CustomEmojiChangedPayload),
    GuardsChanged(GuardsChangedPayload),
    BudgetsChanged(BudgetsChangedPayload),
    MessageDraftChanged(MessageDraftChangedPayload),
    NotificationKeywordsChanged(NotificationKeywordsChangedPayload),
    ServerFirstLookChanged(ServerFirstLookChangedPayload),
    ServerUpdateChanged(ServerUpdateChangedPayload),
    ThemeChanged(ThemeChangedPayload),
    WorkspaceThemesChanged(WorkspaceThemesChangedPayload),
    ModuleChanged(ModuleChangedPayload),
    SidebarChanged(SidebarChangedPayload),
    SavedSearchesChanged(SavedSearchesChangedPayload),
    FollowsChanged(FollowsChangedPayload),
    InboxViewsChanged(InboxViewsChangedPayload),
    DmRulesChanged(DmRulesChangedPayload),
    WorkspaceLifecycleChanged(WorkspaceLifecycleChangedPayload),
}

impl Notice {
    /// The conversation a notice is about, for the frame a browser reads.
    pub fn conversation_id(&self) -> Option<Uuid> {
        match self {
            Self::ConversationCreated(payload) => Some(payload.conversation_id),
            Self::ConversationUpdated(payload) => Some(payload.conversation_id),
            Self::ReplyRequestsUpdated(payload) => Some(payload.conversation_id),
            Self::ConversationArchived(payload) => Some(payload.conversation_id),
            Self::MessageCreated(payload) => Some(payload.conversation_id),
            Self::MessageUpdated(payload) => Some(payload.conversation_id),
            Self::MessageReactionsUpdated(payload) => Some(payload.conversation_id),
            Self::ReadStateUpdated(payload) => Some(payload.conversation_id),
            Self::ConversationMemberAdded(payload) => Some(payload.conversation_id),
            Self::AgentRunUpdated(payload) => Some(payload.conversation_id),
            Self::RunChanged(payload) => payload.conversation_id,
            // The removed actor can no longer see the group, so delivery must
            // not depend on that visibility: the event has no conversation
            // scope and goes only to them (see recipient_actor_id).
            Self::ConversationMemberRemoved(_)
            | Self::WorkItemUpdated(_)
            | Self::ProjectMembershipUpdated(_)
            | Self::NotificationsUpdated(_)
            | Self::AccountManagersChanged(_)
            | Self::AccountStatusChanged(_)
            | Self::AccountProfileChanged(_)
            | Self::WhiteboardUpdated(_)
            | Self::PageUpdated(_)
            | Self::PageDiscussionUpdated(_)
            | Self::CollectionUpdated(_)
            | Self::SheetUpdated(_)
            | Self::DashboardUpdated(_)
            | Self::ProjectModulesUpdated(_)
            | Self::CustomEmojiChanged(_)
            | Self::GuardsChanged(_)
            | Self::BudgetsChanged(_)
            | Self::MessageDraftChanged(_)
            | Self::NotificationKeywordsChanged(_)
            | Self::ServerFirstLookChanged(_)
            | Self::ServerUpdateChanged(_)
            | Self::ThemeChanged(_)
            | Self::WorkspaceThemesChanged(_)
            | Self::ModuleChanged(_)
            | Self::SidebarChanged(_)
            | Self::SavedSearchesChanged(_)
            | Self::FollowsChanged(_)
            | Self::InboxViewsChanged(_)
            | Self::DmRulesChanged(_)
            | Self::WorkspaceLifecycleChanged(_) => None,
        }
    }

    /// The one account a notice is for, when it is for one alone: the
    /// log's audience for it is that account.
    pub(crate) fn recipient(&self) -> Option<Uuid> {
        match self {
            // Read cursors are private to the account that owns them.
            Self::ReadStateUpdated(payload) => Some(payload.actor_id),
            Self::ConversationMemberRemoved(payload) => Some(payload.actor_id),
            Self::NotificationsUpdated(payload) => Some(payload.actor_id),
            Self::AccountManagersChanged(payload) => Some(payload.actor_id),
            Self::MessageDraftChanged(payload) => Some(payload.actor_id),
            Self::NotificationKeywordsChanged(payload) => Some(payload.actor_id),
            Self::ServerFirstLookChanged(payload) => Some(payload.actor_id),
            Self::ServerUpdateChanged(payload) => Some(payload.actor_id),
            Self::ThemeChanged(payload) => Some(payload.actor_id),
            Self::SidebarChanged(payload) => Some(payload.actor_id),
            Self::SavedSearchesChanged(payload) => Some(payload.actor_id),
            Self::FollowsChanged(payload) => Some(payload.actor_id),
            Self::InboxViewsChanged(payload) => Some(payload.actor_id),
            Self::DmRulesChanged(payload) => Some(payload.actor_id),
            _ => None,
        }
    }

    /// The id a notice is keyed by; never nil.
    fn subject_id(&self) -> Uuid {
        match self {
            Self::ConversationCreated(payload) => payload.conversation_id,
            Self::ConversationUpdated(payload) => payload.conversation_id,
            Self::ReplyRequestsUpdated(payload) => payload.conversation_id,
            Self::ConversationArchived(payload) => payload.conversation_id,
            Self::MessageCreated(payload) => payload.message_id,
            Self::MessageUpdated(payload) => payload.message_id,
            Self::MessageReactionsUpdated(payload) => payload.message_id,
            // Read state is keyed by Conversation and Actor. The
            // conversation is named beside it, so the account is its key.
            Self::ReadStateUpdated(payload) => payload.actor_id,
            Self::ConversationMemberRemoved(payload) => payload.conversation_id,
            Self::ConversationMemberAdded(payload) => payload.conversation_id,
            Self::AgentRunUpdated(payload) => payload.agent_run_id,
            Self::RunChanged(payload) => payload.run_id,
            Self::WorkItemUpdated(payload) => payload.work_item_id,
            Self::ProjectMembershipUpdated(payload) => payload.project_id,
            // Keyed by recipient, like read state.
            Self::NotificationsUpdated(payload) => payload.actor_id,
            Self::AccountManagersChanged(payload) => payload.account_id,
            Self::AccountStatusChanged(payload) => payload.account_id,
            Self::AccountProfileChanged(payload) => payload.account_id,
            Self::WhiteboardUpdated(payload) => payload.whiteboard_id,
            Self::PageUpdated(payload) => payload.page_id,
            Self::PageDiscussionUpdated(payload) => payload.page_id,
            Self::CollectionUpdated(payload) => payload.collection_id,
            Self::SheetUpdated(payload) => payload.sheet_id,
            Self::DashboardUpdated(payload) => payload.dashboard_id,
            Self::ProjectModulesUpdated(payload) => payload.project_id,
            Self::CustomEmojiChanged(payload) => payload.project_id,
            Self::GuardsChanged(payload) => payload.project_id,
            Self::BudgetsChanged(payload) => payload.project_id,
            // Keyed by its writer, like notifications.
            Self::MessageDraftChanged(payload) => payload.actor_id,
            Self::NotificationKeywordsChanged(payload) => payload.actor_id,
            Self::ServerFirstLookChanged(payload) => payload.actor_id,
            Self::ServerUpdateChanged(payload) => payload.actor_id,
            Self::ThemeChanged(payload) => payload.actor_id,
            Self::WorkspaceThemesChanged(payload) => payload.project_id,
            Self::ModuleChanged(payload) => payload.project_id,
            Self::SidebarChanged(payload) => payload.actor_id,
            Self::SavedSearchesChanged(payload) => payload.actor_id,
            Self::FollowsChanged(payload) => payload.actor_id,
            Self::InboxViewsChanged(payload) => payload.actor_id,
            Self::DmRulesChanged(payload) => payload.actor_id,
            Self::WorkspaceLifecycleChanged(payload) => payload.project_id,
        }
    }

    fn validate(&self) -> Result<(), NoticeError> {
        if self.conversation_id().is_some_and(|id| id.is_nil()) || self.subject_id().is_nil() {
            return Err(NoticeError::MalformedPayload);
        }
        match self {
            Self::ConversationCreated(payload) if payload.version < 1 => {
                Err(NoticeError::MalformedPayload)
            }
            Self::ConversationUpdated(payload) if payload.version < 1 => {
                Err(NoticeError::MalformedPayload)
            }
            Self::ConversationArchived(payload) if payload.version < 1 => {
                Err(NoticeError::MalformedPayload)
            }
            Self::MessageCreated(payload)
                if payload.sequence < 1 || payload.author_actor_id.is_nil() =>
            {
                Err(NoticeError::MalformedPayload)
            }
            Self::MessageUpdated(payload) if payload.revision < 1 => {
                Err(NoticeError::MalformedPayload)
            }
            Self::ReadStateUpdated(payload)
                if payload.highest_seen_sequence < 0 || payload.version < 1 =>
            {
                Err(NoticeError::MalformedPayload)
            }
            Self::ConversationMemberRemoved(payload)
                if payload.actor_id.is_nil() || payload.version < 1 =>
            {
                Err(NoticeError::MalformedPayload)
            }
            Self::ConversationMemberAdded(payload)
                if payload.actor_id.is_nil() || payload.version < 1 =>
            {
                Err(NoticeError::MalformedPayload)
            }
            Self::AgentRunUpdated(payload) if payload.agent_run_id.is_nil() => {
                Err(NoticeError::MalformedPayload)
            }
            Self::RunChanged(payload)
                if payload.version < 1
                    || !(1..=40).contains(&payload.change.len())
                    || !(1..=40).contains(&payload.state.len()) =>
            {
                Err(NoticeError::MalformedPayload)
            }
            Self::WorkItemUpdated(payload)
                if payload.work_item_id.is_nil() || payload.version < 1 =>
            {
                Err(NoticeError::MalformedPayload)
            }
            Self::ProjectMembershipUpdated(payload)
                if payload.actor_id.is_nil() || payload.version < 1 =>
            {
                Err(NoticeError::MalformedPayload)
            }
            Self::WhiteboardUpdated(payload) if payload.scene_seq < 0 || payload.version < 1 => {
                Err(NoticeError::MalformedPayload)
            }
            Self::PageUpdated(payload) if payload.version < 1 => Err(NoticeError::MalformedPayload),
            Self::SheetUpdated(payload) if payload.revision < 1 || payload.sheet_id.is_nil() => {
                Err(NoticeError::MalformedPayload)
            }
            Self::DashboardUpdated(payload)
                if payload.version < 1 || payload.dashboard_id.is_nil() =>
            {
                Err(NoticeError::MalformedPayload)
            }
            Self::WorkspaceLifecycleChanged(payload)
                if payload.workspace_id.is_nil()
                    || !matches!(
                        payload.lifecycle.as_str(),
                        "active" | "importing" | "suspended" | "deleting"
                    ) =>
            {
                Err(NoticeError::MalformedPayload)
            }
            Self::ProjectModulesUpdated(payload)
                if payload.workspace_id.is_nil()
                    || payload.project_id.is_nil()
                    || !(1..=MAX_MODULE_EVENT_SWITCHES).contains(&payload.changed.len())
                    || payload.changed.keys().any(|module| {
                        !(1..=81).contains(&module.len())
                            || !module.bytes().all(|byte| {
                                byte.is_ascii_lowercase()
                                    || byte.is_ascii_digit()
                                    || byte == b'_'
                                    || byte == b'.'
                            })
                    }) =>
            {
                Err(NoticeError::MalformedPayload)
            }
            Self::CollectionUpdated(payload)
                if payload.record_ids.len() > MAX_COLLECTION_EVENT_RECORDS
                    || payload.record_ids.iter().any(Uuid::is_nil) =>
            {
                Err(NoticeError::MalformedPayload)
            }
            _ => Ok(()),
        }
    }

    /// The payload as the log stores it, checked and bounded.
    pub(crate) fn to_json(&self) -> Result<serde_json::Value, NoticeError> {
        self.validate()?;
        let value = match self {
            Self::ConversationCreated(payload) => serde_json::to_value(payload),
            Self::ConversationUpdated(payload) => serde_json::to_value(payload),
            Self::ReplyRequestsUpdated(payload) => serde_json::to_value(payload),
            Self::ConversationArchived(payload) => serde_json::to_value(payload),
            Self::MessageCreated(payload) => serde_json::to_value(payload),
            Self::MessageUpdated(payload) => serde_json::to_value(payload),
            Self::MessageReactionsUpdated(payload) => serde_json::to_value(payload),
            Self::ReadStateUpdated(payload) => serde_json::to_value(payload),
            Self::ConversationMemberRemoved(payload) => serde_json::to_value(payload),
            Self::ConversationMemberAdded(payload) => serde_json::to_value(payload),
            Self::AgentRunUpdated(payload) => serde_json::to_value(payload),
            Self::RunChanged(payload) => serde_json::to_value(payload),
            Self::WorkItemUpdated(payload) => serde_json::to_value(payload),
            Self::ProjectMembershipUpdated(payload) => serde_json::to_value(payload),
            Self::NotificationsUpdated(payload) => serde_json::to_value(payload),
            Self::AccountManagersChanged(payload) => serde_json::to_value(payload),
            Self::AccountStatusChanged(payload) => serde_json::to_value(payload),
            Self::AccountProfileChanged(payload) => serde_json::to_value(payload),
            Self::WhiteboardUpdated(payload) => serde_json::to_value(payload),
            Self::PageUpdated(payload) => serde_json::to_value(payload),
            Self::PageDiscussionUpdated(payload) => serde_json::to_value(payload),
            Self::CollectionUpdated(payload) => serde_json::to_value(payload),
            Self::SheetUpdated(payload) => serde_json::to_value(payload),
            Self::DashboardUpdated(payload) => serde_json::to_value(payload),
            Self::ProjectModulesUpdated(payload) => serde_json::to_value(payload),
            Self::CustomEmojiChanged(payload) => serde_json::to_value(payload),
            Self::GuardsChanged(payload) => serde_json::to_value(payload),
            Self::BudgetsChanged(payload) => serde_json::to_value(payload),
            Self::MessageDraftChanged(payload) => serde_json::to_value(payload),
            Self::NotificationKeywordsChanged(payload) => serde_json::to_value(payload),
            Self::ServerFirstLookChanged(payload) => serde_json::to_value(payload),
            Self::ServerUpdateChanged(payload) => serde_json::to_value(payload),
            Self::ThemeChanged(payload) => serde_json::to_value(payload),
            Self::WorkspaceThemesChanged(payload) => serde_json::to_value(payload),
            Self::ModuleChanged(payload) => serde_json::to_value(payload),
            Self::SidebarChanged(payload) => serde_json::to_value(payload),
            Self::SavedSearchesChanged(payload) => serde_json::to_value(payload),
            Self::FollowsChanged(payload) => serde_json::to_value(payload),
            Self::InboxViewsChanged(payload) => serde_json::to_value(payload),
            Self::DmRulesChanged(payload) => serde_json::to_value(payload),
            Self::WorkspaceLifecycleChanged(payload) => serde_json::to_value(payload),
        }
        .map_err(|_| NoticeError::MalformedPayload)?;
        validate_payload_size(&value)?;
        Ok(value)
    }

    /// The notice a logged event is, by its catalogue type and the exact
    /// shape of its payload; None for any other event.
    pub(crate) fn of(event: &LoggedEvent) -> Option<Self> {
        Self::decode(&event.event_type, event.payload.clone()).ok()
    }

    pub(crate) fn decode(event_type: &str, value: serde_json::Value) -> Result<Self, NoticeError> {
        fn typed<T: DeserializeOwned>(value: serde_json::Value) -> Result<T, NoticeError> {
            serde_json::from_value(value).map_err(|_| NoticeError::MalformedPayload)
        }
        validate_payload_size(&value)?;
        let notice = match event_type {
            "conversation.created" => Self::ConversationCreated(typed(value)?),
            "conversation.updated" => Self::ConversationUpdated(typed(value)?),
            "conversation.reply_requests_changed" => Self::ReplyRequestsUpdated(typed(value)?),
            "conversation.archived" => Self::ConversationArchived(typed(value)?),
            "message.created" => Self::MessageCreated(typed(value)?),
            "message.edited" | "message.removed" => Self::MessageUpdated(typed(value)?),
            "message.reactions_changed" => Self::MessageReactionsUpdated(typed(value)?),
            "conversation.read" => Self::ReadStateUpdated(typed(value)?),
            "conversation.member.removed" => Self::ConversationMemberRemoved(typed(value)?),
            "conversation.member.added" => Self::ConversationMemberAdded(typed(value)?),
            // The built-in host's turn in a conversation, or any run's record.
            "run.updated" | "run.finished" if value.get("agentRunId").is_some() => {
                Self::AgentRunUpdated(typed(value)?)
            }
            "run.updated" | "run.finished" => Self::RunChanged(typed(value)?),
            "task.created" | "task.updated" | "task.placement_changed" => {
                Self::WorkItemUpdated(typed(value)?)
            }
            "space.member.changed" => Self::ProjectMembershipUpdated(typed(value)?),
            "space.modules_changed" => Self::ProjectModulesUpdated(typed(value)?),
            "notification.changed" => Self::NotificationsUpdated(typed(value)?),
            "account.managers_changed" => Self::AccountManagersChanged(typed(value)?),
            "account.status_changed" => Self::AccountStatusChanged(typed(value)?),
            "account.profile_changed" => Self::AccountProfileChanged(typed(value)?),
            "whiteboard.scene_changed" => Self::WhiteboardUpdated(typed(value)?),
            "page.content_saved" => Self::PageUpdated(typed(value)?),
            "page.discussion_changed" => Self::PageDiscussionUpdated(typed(value)?),
            "collection.updated" => Self::CollectionUpdated(typed(value)?),
            "sheet.updated" => Self::SheetUpdated(typed(value)?),
            "dashboard.updated" => Self::DashboardUpdated(typed(value)?),
            "custom_emoji.changed" => Self::CustomEmojiChanged(typed(value)?),
            "guards.changed" => Self::GuardsChanged(typed(value)?),
            "budgets.changed" => Self::BudgetsChanged(typed(value)?),
            "message_draft.changed" => Self::MessageDraftChanged(typed(value)?),
            "notification_keywords.changed" => Self::NotificationKeywordsChanged(typed(value)?),
            "server_first_look.changed" => Self::ServerFirstLookChanged(typed(value)?),
            "server_update.changed" => Self::ServerUpdateChanged(typed(value)?),
            "theme.changed" => Self::ThemeChanged(typed(value)?),
            "workspace_themes.changed" => Self::WorkspaceThemesChanged(typed(value)?),
            "module.created" | "module.updated" | "module.switched" | "module.removed"
            | "module.connected" => Self::ModuleChanged(typed(value)?),
            "sidebar.changed" => Self::SidebarChanged(typed(value)?),
            "saved_searches.changed" => Self::SavedSearchesChanged(typed(value)?),
            "follows.changed" => Self::FollowsChanged(typed(value)?),
            "inbox_views.changed" => Self::InboxViewsChanged(typed(value)?),
            "dm_rules.changed" => Self::DmRulesChanged(typed(value)?),
            "workspace.lifecycle_changed" => Self::WorkspaceLifecycleChanged(typed(value)?),
            _ => return Err(NoticeError::UnknownEventType),
        };
        notice.validate()?;
        // The type is one this payload is emitted as (a removed message is
        // never `message.edited`, a module's change names its own type).
        if !notice.types().iter().any(|ty| ty.name == event_type) {
            return Err(NoticeError::TypeMismatch);
        }
        Ok(notice)
    }

    /// How the log files a notice: its catalogue type, the thing it is
    /// about, who hears it, the thing's version and who acted. A task's
    /// type comes from what its transaction did (`task`); with none it is
    /// the board's placement signal.
    fn describe(&self, task: Option<&TaskChange>) -> Described {
        // (type, thing kind, thing id, access thing, audience, version, actor)
        let (ty, kind, id, access, audience, version, actor): (
            &'static EventType,
            &'static str,
            Uuid,
            Option<Uuid>,
            Audience,
            Option<i64>,
            Option<Uuid>,
        ) = match self {
            Self::ConversationCreated(p) => (
                &catalog::CONVERSATION_CREATED,
                "conversation",
                p.conversation_id,
                None,
                Audience::ConversationOf(p.conversation_id),
                Some(p.version),
                None,
            ),
            Self::ConversationUpdated(p) => (
                &catalog::CONVERSATION_UPDATED,
                "conversation",
                p.conversation_id,
                None,
                Audience::ConversationOf(p.conversation_id),
                Some(p.version),
                None,
            ),
            Self::ReplyRequestsUpdated(p) => (
                &catalog::CONVERSATION_REPLY_REQUESTS_CHANGED,
                "conversation",
                p.conversation_id,
                None,
                Audience::ConversationOf(p.conversation_id),
                None,
                None,
            ),
            Self::ConversationArchived(p) => (
                &catalog::CONVERSATION_ARCHIVED,
                "conversation",
                p.conversation_id,
                None,
                Audience::ConversationOf(p.conversation_id),
                Some(p.version),
                None,
            ),
            Self::MessageCreated(p) => (
                &catalog::MESSAGE_CREATED,
                "message",
                p.message_id,
                Some(p.conversation_id),
                Audience::ConversationOf(p.conversation_id),
                None,
                Some(p.author_actor_id),
            ),
            Self::MessageUpdated(p) => (
                if p.removed {
                    &catalog::MESSAGE_REMOVED
                } else {
                    &catalog::MESSAGE_EDITED
                },
                "message",
                p.message_id,
                Some(p.conversation_id),
                Audience::ConversationOf(p.conversation_id),
                Some(i64::from(p.revision)),
                None,
            ),
            Self::MessageReactionsUpdated(p) => (
                &catalog::MESSAGE_REACTIONS_CHANGED,
                "message",
                p.message_id,
                Some(p.conversation_id),
                Audience::ConversationOf(p.conversation_id),
                None,
                None,
            ),
            Self::ReadStateUpdated(p) => (
                &catalog::CONVERSATION_READ,
                "conversation",
                p.conversation_id,
                None,
                Audience::Account(p.actor_id),
                Some(p.version),
                Some(p.actor_id),
            ),
            Self::ConversationMemberRemoved(p) => (
                &catalog::CONVERSATION_MEMBER_REMOVED,
                "conversation",
                p.conversation_id,
                None,
                Audience::Account(p.actor_id),
                Some(p.version),
                None,
            ),
            Self::ConversationMemberAdded(p) => (
                &catalog::CONVERSATION_MEMBER_ADDED,
                "conversation",
                p.conversation_id,
                None,
                Audience::ConversationOf(p.conversation_id),
                Some(p.version),
                None,
            ),
            Self::AgentRunUpdated(p) => (
                if p.state.is_some_and(|state| state.is_terminal()) {
                    &catalog::RUN_FINISHED
                } else {
                    &catalog::RUN_UPDATED
                },
                "run",
                p.agent_run_id,
                Some(p.conversation_id),
                Audience::ConversationOf(p.conversation_id),
                None,
                None,
            ),
            // A1's run record (build 1G): finished or still going.
            Self::RunChanged(p) => (
                if crate::runs::RunState::terminal_keys().contains(&p.state.as_str()) {
                    &catalog::RUN_FINISHED
                } else {
                    &catalog::RUN_UPDATED
                },
                "run",
                p.run_id,
                p.conversation_id,
                p.conversation_id
                    .map_or(Audience::Space, Audience::ConversationOf),
                Some(p.version),
                None,
            ),
            Self::WorkItemUpdated(p) => (
                task.map_or(&catalog::TASK_PLACEMENT_CHANGED, |task| task.ty),
                "task",
                p.work_item_id,
                None,
                Audience::Space,
                Some(p.version),
                task.and_then(|task| task.actor),
            ),
            Self::ProjectMembershipUpdated(p) => (
                &catalog::SPACE_MEMBER_CHANGED,
                "space",
                p.project_id,
                None,
                Audience::Space,
                Some(p.version),
                None,
            ),
            Self::ProjectModulesUpdated(p) => (
                &catalog::SPACE_MODULES_CHANGED,
                "space",
                p.project_id,
                None,
                Audience::Space,
                None,
                None,
            ),
            Self::WorkspaceLifecycleChanged(p) => (
                &catalog::WORKSPACE_LIFECYCLE_CHANGED,
                "workspace",
                p.workspace_id,
                None,
                Audience::Workspace,
                None,
                None,
            ),
            Self::NotificationsUpdated(p) => (
                &catalog::NOTIFICATION_CHANGED,
                "account",
                p.actor_id,
                None,
                Audience::Account(p.actor_id),
                None,
                None,
            ),
            Self::AccountManagersChanged(p) => (
                &catalog::ACCOUNT_MANAGERS_CHANGED,
                "account",
                p.account_id,
                None,
                Audience::Account(p.actor_id),
                None,
                None,
            ),
            Self::MessageDraftChanged(p) => (
                &catalog::MESSAGE_DRAFT_CHANGED,
                "account",
                p.actor_id,
                None,
                Audience::Account(p.actor_id),
                None,
                Some(p.actor_id),
            ),
            Self::NotificationKeywordsChanged(p) => (
                &catalog::NOTIFICATION_KEYWORDS_CHANGED,
                "account",
                p.actor_id,
                None,
                Audience::Account(p.actor_id),
                None,
                Some(p.actor_id),
            ),
            Self::ServerFirstLookChanged(p) => (
                &catalog::SERVER_FIRST_LOOK_CHANGED,
                "account",
                p.actor_id,
                None,
                Audience::Account(p.actor_id),
                None,
                Some(p.actor_id),
            ),
            Self::ServerUpdateChanged(p) => (
                &catalog::SERVER_UPDATE_CHANGED,
                "account",
                p.actor_id,
                None,
                Audience::Account(p.actor_id),
                None,
                Some(p.actor_id),
            ),
            Self::SidebarChanged(p) => (
                &catalog::SIDEBAR_CHANGED,
                "account",
                p.actor_id,
                None,
                Audience::Account(p.actor_id),
                None,
                Some(p.actor_id),
            ),
            Self::SavedSearchesChanged(p) => (
                &catalog::SAVED_SEARCHES_CHANGED,
                "account",
                p.actor_id,
                None,
                Audience::Account(p.actor_id),
                None,
                Some(p.actor_id),
            ),
            Self::FollowsChanged(p) => (
                &catalog::FOLLOWS_CHANGED,
                "account",
                p.actor_id,
                None,
                Audience::Account(p.actor_id),
                None,
                Some(p.actor_id),
            ),
            Self::InboxViewsChanged(p) => (
                &catalog::INBOX_VIEWS_CHANGED,
                "account",
                p.actor_id,
                None,
                Audience::Account(p.actor_id),
                None,
                Some(p.actor_id),
            ),
            Self::DmRulesChanged(p) => (
                &catalog::DM_RULES_CHANGED,
                "account",
                p.actor_id,
                None,
                Audience::Account(p.actor_id),
                None,
                Some(p.actor_id),
            ),
            Self::AccountStatusChanged(p) => (
                &catalog::ACCOUNT_STATUS_CHANGED,
                "account",
                p.account_id,
                None,
                Audience::Workspace,
                None,
                Some(p.account_id),
            ),
            Self::AccountProfileChanged(p) => (
                &catalog::ACCOUNT_PROFILE_CHANGED,
                "account",
                p.account_id,
                None,
                Audience::Workspace,
                None,
                Some(p.account_id),
            ),
            Self::CustomEmojiChanged(p) => (
                &catalog::CUSTOM_EMOJI_CHANGED,
                "custom_emoji",
                p.emoji_id,
                None,
                Audience::Workspace,
                None,
                None,
            ),
            Self::ThemeChanged(p) => (
                &catalog::THEME_CHANGED,
                "theme",
                p.theme_id,
                None,
                Audience::Account(p.actor_id),
                None,
                Some(p.actor_id),
            ),
            Self::WorkspaceThemesChanged(p) => (
                &catalog::WORKSPACE_THEMES_CHANGED,
                "theme",
                p.theme_id,
                None,
                Audience::Workspace,
                None,
                None,
            ),
            Self::ModuleChanged(p) => (
                match p.change {
                    ModuleChange::Created => &catalog::MODULE_CREATED,
                    ModuleChange::Updated => &catalog::MODULE_UPDATED,
                    ModuleChange::Switched => &catalog::MODULE_SWITCHED,
                    ModuleChange::Removed => &catalog::MODULE_REMOVED,
                    ModuleChange::Connected => &catalog::MODULE_CONNECTED,
                },
                "module",
                p.module_id,
                None,
                if p.whole_workspace {
                    Audience::Workspace
                } else {
                    Audience::Space
                },
                None,
                None,
            ),
            Self::GuardsChanged(p) => (
                &catalog::GUARDS_CHANGED,
                "workspace",
                p.workspace_id,
                None,
                Audience::Workspace,
                None,
                None,
            ),
            Self::BudgetsChanged(p) => (
                &catalog::BUDGETS_CHANGED,
                "workspace",
                p.workspace_id,
                None,
                Audience::Workspace,
                None,
                None,
            ),
            // A workspace board has no project of its own: whoever can see the
            // board hears it, checked per event (as realtime checks it).
            Self::WhiteboardUpdated(p) => (
                &catalog::WHITEBOARD_SCENE_CHANGED,
                "whiteboard",
                p.whiteboard_id,
                None,
                Audience::Thing,
                Some(p.version),
                None,
            ),
            Self::PageUpdated(p) => (
                &catalog::PAGE_CONTENT_SAVED,
                "page",
                p.page_id,
                None,
                Audience::Space,
                Some(p.version),
                None,
            ),
            Self::PageDiscussionUpdated(p) => (
                &catalog::PAGE_DISCUSSION_CHANGED,
                "page",
                p.page_id,
                None,
                Audience::Space,
                None,
                None,
            ),
            Self::CollectionUpdated(p) => (
                &catalog::COLLECTION_UPDATED,
                "collection",
                p.collection_id,
                None,
                Audience::Space,
                None,
                None,
            ),
            Self::SheetUpdated(p) => (
                &catalog::SHEET_UPDATED,
                "sheet",
                p.sheet_id,
                None,
                Audience::Space,
                Some(p.revision),
                None,
            ),
            Self::DashboardUpdated(p) => (
                &catalog::DASHBOARD_UPDATED,
                "dashboard",
                p.dashboard_id,
                None,
                Audience::Space,
                Some(p.version),
                None,
            ),
        };
        Described {
            ty,
            kind,
            id,
            access,
            audience,
            version,
            actor,
        }
    }

    /// Every catalogue type this notice can be emitted as.
    fn types(&self) -> Vec<&'static EventType> {
        match self {
            Self::WorkItemUpdated(_) => vec![
                &catalog::TASK_PLACEMENT_CHANGED,
                &catalog::TASK_CREATED,
                &catalog::TASK_UPDATED,
            ],
            _ => vec![self.describe(None).ty],
        }
    }
}

/// What `describe` says of a notice.
struct Described {
    ty: &'static EventType,
    kind: &'static str,
    id: Uuid,
    access: Option<Uuid>,
    audience: Audience,
    version: Option<i64>,
    actor: Option<Uuid>,
}

#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
pub enum NoticeError {
    #[error("the notice's payload is malformed")]
    MalformedPayload,
    #[error("the notice's payload exceeds its bound")]
    PayloadTooLarge,
    #[error("no notice has this event type")]
    UnknownEventType,
    #[error("the event type does not match the notice's payload")]
    TypeMismatch,
}

fn validate_payload_size(value: &serde_json::Value) -> Result<(), NoticeError> {
    if !value.is_object() {
        return Err(NoticeError::MalformedPayload);
    }
    let size = serde_json::to_vec(value)
        .map_err(|_| NoticeError::MalformedPayload)?
        .len();
    if size > super::MAX_PAYLOAD_BYTES {
        return Err(NoticeError::PayloadTooLarge);
    }
    Ok(())
}

/// Emit a notice in the change's transaction. `place` is the space the
/// change happened in, or the direct scope for a DM's or group's.
pub async fn send(
    transaction: &mut Transaction<'_, Postgres>,
    place: Uuid,
    notice: Notice,
) -> Result<Uuid, AppError> {
    send_on(transaction, place, notice).await
}

/// [`send`] on a connection the caller holds inside its transaction.
pub async fn send_on(
    connection: &mut sqlx::PgConnection,
    place: Uuid,
    notice: Notice,
) -> Result<Uuid, AppError> {
    if place.is_nil() {
        return Err(AppError::Internal("a notice names no place"));
    }
    let payload = notice
        .to_json()
        .map_err(|_| AppError::Internal("a notice's payload is malformed"))?;
    // A task's notice is the task's own fact (K3.7): created, or changed
    // with what changed, from the activity this transaction wrote for it.
    // A move or a comment alone stays the board's placement signal.
    let task = match &notice {
        Notice::WorkItemUpdated(p) => Some(task_change(connection, place, p.work_item_id).await?),
        _ => None,
    };
    let described = notice.describe(task.as_ref());
    let changes = task
        .as_ref()
        .map(|task| task.changes.iter().map(String::as_str).collect::<Vec<_>>())
        .unwrap_or_default();
    let direct = place == crate::spaces::DIRECT;
    let staged = super::emit(
        connection,
        NewEvent {
            id: Uuid::now_v7(),
            ty: described.ty,
            // A DM or group has no space: its events belong to the direct
            // scope and are heard by its participants.
            workspace_id: direct.then_some(place),
            space_id: (!direct).then_some(place),
            // A notification's subject is the account, which is not a thing.
            thing: (described.kind != "account").then_some((described.id, described.kind)),
            access_thing: described.access,
            version: described.version,
            changes: &changes,
            audience: described.audience,
            payload,
            actor: described.actor,
        },
    )
    .await?;
    // A task in a collection that acts like a task is also that
    // collection's record, with the same ID: its created or changed fact is
    // the record's too, for whoever follows the collection's records (views,
    // other tabs, rules on records) (AWD-173).
    if let (Notice::WorkItemUpdated(p), Some(task)) = (&notice, &task)
        && [catalog::TASK_CREATED.name, catalog::TASK_UPDATED.name].contains(&task.ty.name)
        && let Some(collection_id) = sqlx::query_scalar::<_, Option<Uuid>>(
            "SELECT collection_id FROM task_rows WHERE project_id = $1 AND id = $2",
        )
        .bind(place)
        .bind(p.work_item_id)
        .fetch_optional(&mut *connection)
        .await?
        .flatten()
    {
        let record_ty = if task.ty.name == catalog::TASK_CREATED.name {
            &catalog::RECORD_CREATED
        } else {
            &catalog::RECORD_UPDATED
        };
        let mut event = NewEvent::thing(record_ty, place, "record", p.work_item_id)
            .version(p.version)
            .changes(&changes)
            .payload(json!({ "collectionId": collection_id }));
        if let Some(actor) = task.actor {
            event = event.actor(actor);
        }
        super::emit(connection, event).await?;
    }
    // A message in a thing's comments is also a comment on that thing
    // (C1.28), heard by the comments' readers: rules can ask about it.
    if let Notice::MessageCreated(p) = &notice
        && let Some((kind, thing_id)) =
            crate::discussion::subject_of_conversation(connection, p.conversation_id).await?
    {
        super::emit(
            connection,
            NewEvent::thing(&catalog::COMMENT_CREATED, place, &kind, thing_id)
                .audience(Audience::ConversationOf(p.conversation_id))
                .actor(p.author_actor_id)
                .payload(json!({
                    "conversationId": p.conversation_id,
                    "messageId": p.message_id,
                    // What it is about, so an open view of that thing (a
                    // task's Attachments) refreshes only for it.
                    "subject": kind,
                    "subjectId": thing_id,
                })),
        )
        .await?;
    }
    Ok(staged)
}

/// What one transaction did to a task.
struct TaskChange {
    ty: &'static EventType,
    /// Keys of what changed.
    changes: Vec<String>,
    actor: Option<Uuid>,
}

/// What this transaction did to a task, from the activity it wrote: the
/// task's created or changed fact with the keys of what changed, or the
/// placement signal when it wrote no activity (a move, a comment). The
/// activity's actor is who acted when the edge didn't say.
async fn task_change(
    connection: &mut sqlx::PgConnection,
    project_id: Uuid,
    work_item_id: Uuid,
) -> Result<TaskChange, AppError> {
    let activities = sqlx::query_as::<_, (String, Option<serde_json::Value>, Uuid)>(
        "SELECT kind, payload -> 'changedFields', actor_id FROM work_item_activity \
         WHERE project_id = $1 AND work_item_id = $2 AND created_at = now() ORDER BY id",
    )
    .bind(project_id)
    .bind(work_item_id)
    .fetch_all(&mut *connection)
    .await?;
    let actor = activities.first().map(|(_, _, actor)| *actor);
    if activities
        .iter()
        .any(|(kind, _, _)| kind == "work_item_created")
    {
        return Ok(TaskChange {
            ty: &catalog::TASK_CREATED,
            changes: Vec::new(),
            actor,
        });
    }
    if activities.is_empty() {
        return Ok(TaskChange {
            ty: &catalog::TASK_PLACEMENT_CHANGED,
            changes: Vec::new(),
            actor: None,
        });
    }
    let mut changed = activities
        .iter()
        .filter_map(|(_, fields, _)| fields.as_ref().and_then(serde_json::Value::as_array))
        .flatten()
        .filter_map(serde_json::Value::as_str)
        .map(str::to_owned)
        .collect::<Vec<_>>();
    for (kind, _, _) in &activities {
        match kind.as_str() {
            "work_item_archived" => changed.push("archived".to_owned()),
            "work_item_restored" => changed.push("restored".to_owned()),
            _ => {}
        }
    }
    changed.sort();
    changed.dedup();
    changed.truncate(64);
    Ok(TaskChange {
        ty: &catalog::TASK_UPDATED,
        changes: changed,
        actor,
    })
}

/// A task changed, with its board placement as of this transaction. Every
/// task change goes through here.
pub async fn work_item_updated(
    transaction: &mut Transaction<'_, Postgres>,
    project_id: Uuid,
    work_item_id: Uuid,
    version: i64,
) -> Result<Uuid, AppError> {
    let placement = sqlx::query_as::<_, WorkItemPlacement>(
        r#"
        SELECT
            item.status_id,
            item.archived_at IS NOT NULL AS archived,
            (
                SELECT previous.id FROM task_rows previous
                WHERE previous.project_id = item.project_id
                  AND previous.status_id = item.status_id
                  AND (previous.archived_at IS NULL) = (item.archived_at IS NULL)
                  AND (previous.board_rank, previous.id) < (item.board_rank, item.id)
                ORDER BY previous.board_rank DESC, previous.id DESC
                LIMIT 1
            ) AS after_id,
            (
                SELECT following.id FROM task_rows following
                WHERE following.project_id = item.project_id
                  AND following.status_id = item.status_id
                  AND (following.archived_at IS NULL) = (item.archived_at IS NULL)
                  AND (following.board_rank, following.id) > (item.board_rank, item.id)
                ORDER BY following.board_rank, following.id
                LIMIT 1
            ) AS before_id
        FROM task_rows item
        WHERE item.project_id = $1 AND item.id = $2
        "#,
    )
    .bind(project_id)
    .bind(work_item_id)
    .fetch_optional(&mut **transaction)
    .await?;
    send(
        transaction,
        project_id,
        Notice::WorkItemUpdated(WorkItemUpdatedPayload {
            work_item_id,
            version,
            placement,
        }),
    )
    .await
}

/// `collection.updated` for a collection, naming the records that
/// changed (none for the collection itself; too many name none).
pub async fn collection_updated(
    transaction: &mut Transaction<'_, Postgres>,
    project_id: Uuid,
    collection_id: Uuid,
    record_ids: &[Uuid],
) -> Result<Uuid, AppError> {
    let mut record_ids = record_ids.to_vec();
    record_ids.sort_unstable();
    record_ids.dedup();
    if record_ids.len() > MAX_COLLECTION_EVENT_RECORDS {
        record_ids.clear();
    }
    send(
        transaction,
        project_id,
        Notice::CollectionUpdated(CollectionUpdatedPayload {
            collection_id,
            record_ids,
            cause: None,
        }),
    )
    .await
}

/// [`collection_updated`] on a connection inside the caller's
/// transaction, saying why (`cause`, such as "computed" or "paired").
pub async fn records_changed(
    connection: &mut sqlx::PgConnection,
    project_id: Uuid,
    collection_id: Uuid,
    record_ids: &[Uuid],
    cause: &str,
) -> Result<Uuid, AppError> {
    let mut record_ids = record_ids.to_vec();
    record_ids.sort_unstable();
    record_ids.dedup();
    if record_ids.len() > MAX_COLLECTION_EVENT_RECORDS {
        record_ids.clear();
    }
    send_on(
        connection,
        project_id,
        Notice::CollectionUpdated(CollectionUpdatedPayload {
            collection_id,
            record_ids,
            cause: Some(cause.to_owned()),
        }),
    )
    .await
}

/// `space.modules_changed`: a space's own module switches changed (module
/// id to on).
pub async fn project_modules_updated(
    transaction: &mut Transaction<'_, Postgres>,
    workspace_id: Uuid,
    project_id: Uuid,
    changed: std::collections::BTreeMap<String, bool>,
) -> Result<Uuid, AppError> {
    send(
        transaction,
        project_id,
        Notice::ProjectModulesUpdated(ProjectModulesUpdatedPayload {
            workspace_id,
            project_id,
            changed,
        }),
    )
    .await
}

/// `dashboard.updated` for a shared dashboard at its new version.
pub async fn dashboard_updated(
    transaction: &mut Transaction<'_, Postgres>,
    project_id: Uuid,
    dashboard_id: Uuid,
    version: i64,
) -> Result<Uuid, AppError> {
    send(
        transaction,
        project_id,
        Notice::DashboardUpdated(DashboardUpdatedPayload {
            dashboard_id,
            version,
        }),
    )
    .await
}

/// `sheet.updated` for a sheet at its new revision.
pub async fn sheet_updated(
    transaction: &mut Transaction<'_, Postgres>,
    project_id: Uuid,
    sheet_id: Uuid,
    revision: i64,
) -> Result<Uuid, AppError> {
    send(
        transaction,
        project_id,
        Notice::SheetUpdated(SheetUpdatedPayload { sheet_id, revision }),
    )
    .await
}

pub async fn message_created(
    transaction: &mut Transaction<'_, Postgres>,
    project_id: Uuid,
    conversation_id: Uuid,
    message_id: Uuid,
    sequence: i64,
    author_actor_id: Uuid,
) -> Result<Uuid, AppError> {
    send(
        transaction,
        project_id,
        Notice::MessageCreated(MessageCreatedPayload {
            conversation_id,
            message_id,
            sequence,
            author_actor_id,
            client_message_id: None,
        }),
    )
    .await
}

pub async fn agent_run_updated(
    transaction: &mut Transaction<'_, Postgres>,
    project_id: Uuid,
    conversation_id: Uuid,
    agent_run_id: Uuid,
) -> Result<Uuid, AppError> {
    let state =
        crate::runs::reads::builtin_state_in(transaction, agent_run_id, conversation_id).await?;
    let state = state.parse::<RunState>()?;
    send(
        transaction,
        project_id,
        Notice::AgentRunUpdated(AgentRunUpdatedPayload {
            conversation_id,
            agent_run_id,
            state: Some(state),
        }),
    )
    .await
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use uuid::Uuid;

    use super::*;

    fn id(value: u128) -> Uuid {
        Uuid::from_u128(value)
    }

    /// One of every notice, with every name it is emitted under.
    fn samples() -> Vec<(Notice, Vec<&'static str>)> {
        let account = |actor_id| actor_id;
        vec![
            (
                Notice::ConversationCreated(ConversationCreatedPayload {
                    conversation_id: id(2),
                    kind: NoticeConversationKind::Channel,
                    version: 1,
                }),
                vec!["conversation.created"],
            ),
            (
                Notice::ConversationUpdated(ConversationUpdatedPayload {
                    conversation_id: id(2),
                    version: 2,
                }),
                vec!["conversation.updated"],
            ),
            (
                Notice::ReplyRequestsUpdated(ReplyRequestsUpdatedPayload {
                    conversation_id: id(2),
                }),
                vec!["conversation.reply_requests_changed"],
            ),
            (
                Notice::ConversationArchived(ConversationArchivedPayload {
                    conversation_id: id(2),
                    version: 3,
                }),
                vec!["conversation.archived"],
            ),
            (
                Notice::MessageCreated(MessageCreatedPayload {
                    conversation_id: id(2),
                    message_id: id(3),
                    sequence: 7,
                    author_actor_id: id(4),
                    client_message_id: None,
                }),
                vec!["message.created"],
            ),
            (
                Notice::MessageUpdated(MessageUpdatedPayload {
                    conversation_id: id(2),
                    message_id: id(3),
                    revision: 2,
                    removed: false,
                }),
                vec!["message.edited"],
            ),
            (
                Notice::MessageUpdated(MessageUpdatedPayload {
                    conversation_id: id(2),
                    message_id: id(3),
                    revision: 3,
                    removed: true,
                }),
                vec!["message.removed"],
            ),
            (
                Notice::MessageReactionsUpdated(MessageReactionsUpdatedPayload {
                    conversation_id: id(2),
                    message_id: id(3),
                }),
                vec!["message.reactions_changed"],
            ),
            (
                Notice::ReadStateUpdated(ReadStateUpdatedPayload {
                    conversation_id: id(2),
                    actor_id: account(id(4)),
                    highest_seen_sequence: 9,
                    version: 2,
                }),
                vec!["conversation.read"],
            ),
            (
                Notice::ConversationMemberRemoved(ConversationMemberRemovedPayload {
                    conversation_id: id(2),
                    actor_id: id(4),
                    version: 3,
                }),
                vec!["conversation.member.removed"],
            ),
            (
                Notice::ConversationMemberAdded(ConversationMemberAddedPayload {
                    conversation_id: id(2),
                    actor_id: id(4),
                    version: 3,
                }),
                vec!["conversation.member.added"],
            ),
            (
                Notice::AgentRunUpdated(AgentRunUpdatedPayload {
                    conversation_id: id(2),
                    agent_run_id: id(5),
                    state: Some(RunState::Working),
                }),
                vec!["run.updated"],
            ),
            (
                Notice::AgentRunUpdated(AgentRunUpdatedPayload {
                    conversation_id: id(2),
                    agent_run_id: id(5),
                    state: Some(RunState::Completed),
                }),
                vec!["run.finished"],
            ),
            (
                Notice::RunChanged(RunChangedPayload {
                    run_id: id(5),
                    conversation_id: None,
                    change: "activity".to_owned(),
                    state: "working".to_owned(),
                    version: 2,
                }),
                vec!["run.updated"],
            ),
            (
                Notice::WorkItemUpdated(WorkItemUpdatedPayload {
                    work_item_id: id(6),
                    version: 3,
                    placement: Some(WorkItemPlacement {
                        status_id: id(7),
                        archived: false,
                        after_id: Some(id(8)),
                        before_id: None,
                    }),
                }),
                vec!["task.placement_changed", "task.created", "task.updated"],
            ),
            (
                Notice::ProjectMembershipUpdated(ProjectMembershipUpdatedPayload {
                    project_id: id(1),
                    actor_id: id(4),
                    version: 4,
                }),
                vec!["space.member.changed"],
            ),
            (
                Notice::NotificationsUpdated(NotificationsUpdatedPayload { actor_id: id(4) }),
                vec!["notification.changed"],
            ),
            (
                Notice::AccountManagersChanged(AccountManagersChangedPayload {
                    actor_id: id(4),
                    account_id: id(10),
                    workspace_id: id(9),
                    managing: true,
                }),
                vec!["account.managers_changed"],
            ),
            (
                Notice::AccountStatusChanged(AccountStatusChangedPayload {
                    account_id: id(4),
                    workspace_id: None,
                }),
                vec!["account.status_changed"],
            ),
            (
                Notice::AccountProfileChanged(AccountProfileChangedPayload {
                    account_id: id(4),
                    renamed: true,
                }),
                vec!["account.profile_changed"],
            ),
            (
                Notice::WhiteboardUpdated(WhiteboardUpdatedPayload {
                    whiteboard_id: id(11),
                    scene_seq: 4,
                    version: 2,
                }),
                vec!["whiteboard.scene_changed"],
            ),
            (
                Notice::PageUpdated(PageUpdatedPayload {
                    page_id: id(12),
                    version: 2,
                }),
                vec!["page.content_saved"],
            ),
            (
                Notice::PageDiscussionUpdated(PageDiscussionUpdatedPayload { page_id: id(12) }),
                vec!["page.discussion_changed"],
            ),
            (
                Notice::CollectionUpdated(CollectionUpdatedPayload {
                    collection_id: id(13),
                    record_ids: vec![id(14)],
                    cause: None,
                }),
                vec!["collection.updated"],
            ),
            (
                Notice::SheetUpdated(SheetUpdatedPayload {
                    sheet_id: id(15),
                    revision: 2,
                }),
                vec!["sheet.updated"],
            ),
            (
                Notice::DashboardUpdated(DashboardUpdatedPayload {
                    dashboard_id: id(16),
                    version: 2,
                }),
                vec!["dashboard.updated"],
            ),
            (
                Notice::ProjectModulesUpdated(ProjectModulesUpdatedPayload {
                    workspace_id: id(9),
                    project_id: id(1),
                    changed: BTreeMap::from([("pages".to_owned(), false)]),
                }),
                vec!["space.modules_changed"],
            ),
            (
                Notice::CustomEmojiChanged(CustomEmojiChangedPayload {
                    workspace_id: id(9),
                    project_id: id(1),
                    emoji_id: id(17),
                }),
                vec!["custom_emoji.changed"],
            ),
            (
                Notice::GuardsChanged(GuardsChangedPayload {
                    workspace_id: id(9),
                    project_id: id(1),
                }),
                vec!["guards.changed"],
            ),
            (
                Notice::BudgetsChanged(BudgetsChangedPayload {
                    workspace_id: id(9),
                    project_id: id(1),
                }),
                vec!["budgets.changed"],
            ),
            (
                Notice::MessageDraftChanged(MessageDraftChangedPayload { actor_id: id(4) }),
                vec!["message_draft.changed"],
            ),
            (
                Notice::NotificationKeywordsChanged(NotificationKeywordsChangedPayload {
                    actor_id: id(4),
                }),
                vec!["notification_keywords.changed"],
            ),
            (
                Notice::ServerFirstLookChanged(ServerFirstLookChangedPayload { actor_id: id(4) }),
                vec!["server_first_look.changed"],
            ),
            (
                Notice::ServerUpdateChanged(ServerUpdateChangedPayload { actor_id: id(4) }),
                vec!["server_update.changed"],
            ),
            (
                Notice::ThemeChanged(ThemeChangedPayload {
                    actor_id: id(4),
                    theme_id: id(18),
                }),
                vec!["theme.changed"],
            ),
            (
                Notice::WorkspaceThemesChanged(WorkspaceThemesChangedPayload {
                    workspace_id: id(9),
                    project_id: id(1),
                    theme_id: id(18),
                }),
                vec!["workspace_themes.changed"],
            ),
            (
                Notice::ModuleChanged(ModuleChangedPayload {
                    workspace_id: id(9),
                    project_id: id(1),
                    module_id: id(19),
                    change: ModuleChange::Switched,
                    whole_workspace: false,
                }),
                vec!["module.switched"],
            ),
            (
                Notice::SidebarChanged(SidebarChangedPayload { actor_id: id(4) }),
                vec!["sidebar.changed"],
            ),
            (
                Notice::SavedSearchesChanged(SavedSearchesChangedPayload { actor_id: id(4) }),
                vec!["saved_searches.changed"],
            ),
            (
                Notice::FollowsChanged(FollowsChangedPayload { actor_id: id(4) }),
                vec!["follows.changed"],
            ),
            (
                Notice::InboxViewsChanged(InboxViewsChangedPayload { actor_id: id(4) }),
                vec!["inbox_views.changed"],
            ),
            (
                Notice::DmRulesChanged(DmRulesChangedPayload { actor_id: id(4) }),
                vec!["dm_rules.changed"],
            ),
            (
                Notice::WorkspaceLifecycleChanged(WorkspaceLifecycleChangedPayload {
                    workspace_id: id(9),
                    project_id: id(1),
                    lifecycle: "suspended".to_owned(),
                }),
                vec!["workspace.lifecycle_changed"],
            ),
        ]
    }

    /// Every notice reads back, from each name it is emitted under, as
    /// itself: what a write sends is what the notifier and a browser's
    /// frame are built from.
    #[test]
    fn every_notice_reads_back_from_the_log_as_itself() {
        let samples = samples();
        for (notice, names) in &samples {
            let emitted = notice.types().iter().map(|ty| ty.name).collect::<Vec<_>>();
            assert_eq!(&emitted, names, "{notice:?}");
            let payload = notice.to_json().expect("payload");
            for name in names {
                assert_eq!(
                    Notice::decode(name, payload.clone()).as_ref(),
                    Ok(notice),
                    "{name}"
                );
            }
        }
        // Every kind of notice has a sample here.
        let kinds = samples
            .iter()
            .map(|(notice, _)| std::mem::discriminant(notice))
            .collect::<std::collections::HashSet<_>>();
        assert_eq!(kinds.len(), 40);
        // And every name a notice goes by is in the catalogue.
        for name in samples.iter().flat_map(|(_, names)| names) {
            assert!(
                catalog::catalog().iter().any(|ty| ty.name == *name),
                "{name} is not in the catalogue"
            );
        }
    }

    /// Who a notice is for and who the log files it for are one answer: a
    /// notice for one account is filed for that account, and no other is.
    #[test]
    fn a_notice_for_one_account_is_filed_for_that_account() {
        for (notice, _) in samples() {
            let described = notice.describe(None);
            match (notice.recipient(), described.audience) {
                (Some(recipient), Audience::Account(account)) => assert_eq!(recipient, account),
                (None, Audience::Account(_)) | (Some(_), _) => {
                    panic!("{notice:?} is filed for someone other than whom it names")
                }
                (None, _) => {}
            }
        }
    }

    #[test]
    fn an_event_of_another_shape_or_type_is_no_notice() {
        let message = serde_json::json!({
            "conversationId": id(2),
            "messageId": id(3),
            "sequence": 7,
            "authorActorId": id(4),
        });
        assert!(Notice::decode("message.created", message.clone()).is_ok());
        // A type no notice goes by, even one in the catalogue.
        assert_eq!(
            Notice::decode("page.updated", message.clone()),
            Err(NoticeError::UnknownEventType)
        );
        // Anything beside the ids a notice names: text never passes through.
        let mut with_text = message.clone();
        with_text["plainText"] = serde_json::json!("must not pass through");
        assert_eq!(
            Notice::decode("message.created", with_text),
            Err(NoticeError::MalformedPayload)
        );
        // The same type emitted by another writer with its own payload.
        assert_eq!(
            Notice::decode(
                "space.member.changed",
                serde_json::json!({ "groupId": id(5) })
            ),
            Err(NoticeError::MalformedPayload)
        );
        // A removed message is never an edit, nor a module's change another's.
        let removed = serde_json::json!({
            "conversationId": id(2), "messageId": id(3), "revision": 2, "removed": true,
        });
        assert_eq!(
            Notice::decode("message.edited", removed),
            Err(NoticeError::TypeMismatch)
        );
        let switched = serde_json::json!({
            "workspaceId": id(9), "projectId": id(1), "moduleId": id(19),
            "change": "switched", "wholeWorkspace": false,
        });
        assert_eq!(
            Notice::decode("module.removed", switched),
            Err(NoticeError::TypeMismatch)
        );
    }

    #[test]
    fn invalid_values_are_refused_before_they_are_sent_and_when_read() {
        let unsequenced = Notice::MessageCreated(MessageCreatedPayload {
            conversation_id: id(2),
            message_id: id(3),
            sequence: 0,
            author_actor_id: id(4),
            client_message_id: None,
        });
        assert_eq!(unsequenced.to_json(), Err(NoticeError::MalformedPayload));
        let unread = Notice::ReadStateUpdated(ReadStateUpdatedPayload {
            conversation_id: id(2),
            actor_id: id(4),
            highest_seen_sequence: -1,
            version: 1,
        });
        assert_eq!(unread.to_json(), Err(NoticeError::MalformedPayload));
        for refused in [
            serde_json::json!({"messageId": id(3)}),
            serde_json::json!({"conversationId": Uuid::nil(), "messageId": id(3)}),
        ] {
            assert_eq!(
                Notice::decode("message.reactions_changed", refused),
                Err(NoticeError::MalformedPayload)
            );
        }
        for refused in [
            serde_json::json!({"conversationId": id(2), "actorId": Uuid::nil(), "version": 3}),
            serde_json::json!({"conversationId": id(2), "actorId": id(4), "version": 0}),
        ] {
            assert_eq!(
                Notice::decode("conversation.member.removed", refused),
                Err(NoticeError::MalformedPayload)
            );
        }
    }

    #[test]
    fn a_run_notice_is_told_apart_by_what_it_names() {
        // The built-in host's turn, with or without its state.
        let turn = Notice::decode(
            "run.updated",
            serde_json::json!({ "conversationId": id(2), "agentRunId": id(5) }),
        )
        .expect("a turn's notice");
        assert!(matches!(turn, Notice::AgentRunUpdated(ref p) if p.state.is_none()));
        // Any run's record.
        let record = Notice::decode(
            "run.finished",
            serde_json::json!({
                "runId": id(5), "change": "finished", "state": "done", "version": 4,
            }),
        )
        .expect("a run record's notice");
        assert!(matches!(record, Notice::RunChanged(_)));
        assert_eq!(record.conversation_id(), None);
    }

    #[test]
    fn a_member_removed_is_told_alone_and_outside_the_conversation() {
        let removed = Notice::ConversationMemberRemoved(ConversationMemberRemovedPayload {
            conversation_id: id(2),
            actor_id: id(4),
            version: 3,
        });
        // They can no longer see the group, so the notice has no
        // conversation scope; its payload still names the group.
        assert_eq!(removed.conversation_id(), None);
        assert_eq!(removed.recipient(), Some(id(4)));
        assert_eq!(
            removed.to_json().expect("payload"),
            serde_json::json!({"conversationId": id(2), "actorId": id(4), "version": 3})
        );
    }
}
