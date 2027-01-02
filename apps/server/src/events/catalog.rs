//! The typed catalogue of event types (K3 3.3.3). Every event in the log
//! names one of these, never a free string: `events::emit` takes a
//! `&'static EventType`. Each module lists its own; `catalog()` puts them
//! together, and the modules guard checks that every module's manifest
//! (`modules/<id>.json`, `events.emits`) lists exactly its entries.
//!
//! Classes: a *fact* is kept for the workspace's event retention (400 days
//! by default) and feeds audit and activity; a *signal* (a live save, a read
//! mark, a board's scene counter) is kept 7 days and is for live updates and
//! routing only.

/// Whether an event is kept as history or only for a short while.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EventClass {
    Fact,
    Signal,
}

impl EventClass {
    pub const fn key(self) -> &'static str {
        match self {
            Self::Fact => "fact",
            Self::Signal => "signal",
        }
    }
}

/// One kind of event.
#[derive(Debug)]
pub struct EventType {
    /// Dotted, such as `page.updated`.
    pub name: &'static str,
    /// The module (manifest id) that emits it; its manifest lists it.
    pub module: &'static str,
    /// The kind of thing it is about, when it is about one.
    pub thing_kind: Option<&'static str>,
    pub class: EventClass,
    /// "A page changed": for webhook and rule builder copy.
    pub summary: &'static str,
    /// Shows in the audit trail.
    pub audited: bool,
    /// Can be a rule's trigger (webhooks and automations hear it).
    pub automatable: bool,
}

const fn fact(
    name: &'static str,
    module: &'static str,
    thing_kind: Option<&'static str>,
    summary: &'static str,
) -> EventType {
    EventType {
        name,
        module,
        thing_kind,
        class: EventClass::Fact,
        summary,
        audited: true,
        automatable: false,
    }
}

const fn signal(
    name: &'static str,
    module: &'static str,
    thing_kind: Option<&'static str>,
    summary: &'static str,
) -> EventType {
    EventType {
        name,
        module,
        thing_kind,
        class: EventClass::Signal,
        summary,
        audited: false,
        automatable: false,
    }
}

/// A fact addressed to one account (a wake-up for it, A2): kept, never in
/// the audit trail (the change it is about is), never a rule's trigger.
const fn addressed(
    name: &'static str,
    module: &'static str,
    thing_kind: Option<&'static str>,
    summary: &'static str,
) -> EventType {
    EventType {
        name,
        module,
        thing_kind,
        class: EventClass::Fact,
        summary,
        audited: false,
        automatable: false,
    }
}

impl EventType {
    /// Webhooks and rules can hear it.
    const fn automatable(mut self) -> Self {
        self.automatable = true;
        self
    }
}

// --- messages: conversations and their messages ---------------------------
pub static CONVERSATION_CREATED: EventType = fact(
    "conversation.created",
    "messages",
    Some("conversation"),
    "A conversation was started",
);
pub static CONVERSATION_UPDATED: EventType = fact(
    "conversation.updated",
    "messages",
    Some("conversation"),
    "A conversation's details changed",
);
pub static CONVERSATION_ARCHIVED: EventType = fact(
    "conversation.archived",
    "messages",
    Some("conversation"),
    "A conversation was archived",
);
pub static CONVERSATION_MEMBER_REMOVED: EventType = fact(
    "conversation.member.removed",
    "messages",
    Some("conversation"),
    "Someone left or was removed from a conversation",
);
pub static CONVERSATION_MEMBER_ADDED: EventType = fact(
    "conversation.member.added",
    "messages",
    Some("conversation"),
    "Someone was added to a conversation",
);
pub static CONVERSATION_REPLY_REQUESTS_CHANGED: EventType = signal(
    "conversation.reply_requests_changed",
    "messages",
    Some("conversation"),
    "Who is answering in a conversation changed",
);
pub static CONVERSATION_READ: EventType = signal(
    "conversation.read",
    "messages",
    Some("conversation"),
    "Someone read a conversation",
);
pub static MESSAGE_CREATED: EventType = fact(
    "message.created",
    "messages",
    Some("message"),
    "A message was posted",
)
.automatable();
pub static MESSAGE_MENTIONED: EventType = addressed(
    "message.mentioned",
    "messages",
    Some("message"),
    "You were mentioned in a message",
);
pub static MESSAGE_EDITED: EventType = fact(
    "message.edited",
    "messages",
    Some("message"),
    "A message was edited",
);
pub static MESSAGE_REMOVED: EventType = fact(
    "message.removed",
    "messages",
    Some("message"),
    "A message was removed",
);
pub static MESSAGE_REACTED: EventType = addressed(
    "message.reacted",
    "messages",
    Some("message"),
    "Someone reacted to your message",
);
pub static MESSAGE_REACTIONS_CHANGED: EventType = signal(
    "message.reactions_changed",
    "messages",
    Some("message"),
    "Reactions on a message changed",
);

pub static CONVERSATION_PINS_CHANGED: EventType = fact(
    "conversation.pins_changed",
    "messages",
    Some("conversation"),
    "Something was pinned to or unpinned from a conversation",
);

// --- channels ----------------------------------------------------------
pub static MESSAGE_DRAFT_CHANGED: EventType = signal(
    "message_draft.changed",
    "messages",
    None,
    "Someone's draft was saved or cleared",
);
pub static NOTIFICATION_KEYWORDS_CHANGED: EventType = signal(
    "notification_keywords.changed",
    "messages",
    None,
    "Someone's keyword alerts changed",
);
pub static SERVER_FIRST_LOOK_CHANGED: EventType = signal(
    "server_first_look.changed",
    "workspace",
    None,
    "Who looks at problems with the server first changed",
);
pub static SIDEBAR_CHANGED: EventType = signal(
    "sidebar.changed",
    "messages",
    None,
    "Someone's sidebar sections changed",
);
pub static SAVED_SEARCHES_CHANGED: EventType = signal(
    "saved_searches.changed",
    "workspace",
    None,
    "Someone's saved searches changed",
);
pub static FOLLOWS_CHANGED: EventType = signal(
    "follows.changed",
    "workspace",
    None,
    "What someone follows changed",
);
pub static INBOX_VIEWS_CHANGED: EventType = signal(
    "inbox_views.changed",
    "inbox",
    None,
    "Someone's saved inbox views changed",
);
pub static DM_RULES_CHANGED: EventType = signal(
    "dm_rules.changed",
    "messages",
    None,
    "Who may message someone changed for them",
);
pub static THREAD_STATUS_CHANGED: EventType = fact(
    "thread.status_changed",
    "channels",
    Some("thread"),
    "A thread's status or outcome changed",
);

// --- runs ------------------------------------------------------------------
pub static RUN_UPDATED: EventType =
    fact("run.updated", "runs", Some("run"), "A run changed state").automatable();
pub static RUN_FINISHED: EventType = fact(
    "run.finished",
    "runs",
    Some("run"),
    "A run finished, failed or was stopped",
)
.automatable();
pub static RUN_START_ASKED: EventType = addressed(
    "run.start",
    "runs",
    Some("run"),
    "The agent was asked to start a run it was given",
);
pub static RUN_CANCEL_ASKED: EventType = addressed(
    "run.cancel",
    "runs",
    Some("run"),
    "Someone asked the agent doing a run to stop it",
);
pub static REQUEST_RAISED: EventType = fact(
    "request.raised",
    "messages",
    Some("request"),
    "Someone asked for an answer or an approval",
)
.automatable();
pub static REQUEST_ANSWERED: EventType = fact(
    "request.answered",
    "messages",
    Some("request"),
    "A request was answered",
)
.automatable();
pub static REQUEST_CANCELLED: EventType = fact(
    "request.cancelled",
    "messages",
    Some("request"),
    "A request was withdrawn",
);
pub static REQUEST_EXPIRED: EventType = fact(
    "request.expired",
    "messages",
    Some("request"),
    "A request went unanswered until it expired",
);

// --- tasks -----------------------------------------------------------------
pub static TASK_CREATED: EventType =
    fact("task.created", "tasks", Some("task"), "A task was created").automatable();
pub static TASK_UPDATED: EventType =
    fact("task.updated", "tasks", Some("task"), "A task changed").automatable();
pub static TASK_ASSIGNED: EventType = addressed(
    "task.assigned",
    "tasks",
    Some("task"),
    "A task was assigned to you",
);
pub static TASK_DELEGATED: EventType = addressed(
    "task.delegated",
    "tasks",
    Some("task"),
    "A task was handed to you to do",
);
pub static TASK_PROPOSALS_CHANGED: EventType = fact(
    "task.proposals_changed",
    "tasks",
    Some("task"),
    "A change to a task was proposed, or a proposal on it decided",
);
pub static TASK_TRIAGED: EventType = fact(
    "task.triaged",
    "tasks",
    Some("task"),
    "A task was accepted, declined, marked a duplicate or snoozed in triage",
)
.automatable();
pub static TRIAGE_RULES_CHANGED: EventType = fact(
    "triage.rules_changed",
    "tasks",
    None,
    "A space's triage rules were added, changed, moved or removed",
);
pub static CYCLES_CHANGED: EventType = fact(
    "cycles.changed",
    "tasks",
    None,
    "A space's cycle settings changed, or a cycle was renamed",
);
pub static SPACE_STATUS_CHANGED: EventType = fact(
    "space.status_changed",
    "tasks",
    None,
    "A space's health, target date or lead changed, or someone posted an update",
);
pub static CYCLE_STARTED: EventType = fact(
    "cycle.started",
    "tasks",
    None,
    "A space's next cycle started",
);
pub static CYCLE_ENDED: EventType = fact(
    "cycle.ended",
    "tasks",
    None,
    "A space's cycle ended, its unfinished tasks rolled into the next",
);
pub static TASK_SNOOZE_ENDED: EventType = addressed(
    "task.snooze_ended",
    "tasks",
    Some("task"),
    "A task you snoozed is back in triage",
);
pub static COMMENT_MENTIONED: EventType = addressed(
    "comment.mentioned",
    "tasks",
    Some("task"),
    "You were mentioned in a comment",
);
pub static TASK_PLACEMENT_CHANGED: EventType = signal(
    "task.placement_changed",
    "tasks",
    Some("task"),
    "A task changed or moved on its board",
);
pub static TASK_COMMENTED: EventType = fact(
    "task.commented",
    "tasks",
    Some("task"),
    "Someone commented on a task",
);
pub static TASK_COMMENT_CHANGED: EventType = fact(
    "task.comment_changed",
    "tasks",
    Some("task"),
    "A comment on a task was edited or removed",
);
pub static MILESTONE_CREATED: EventType = fact(
    "milestone.created",
    "tasks",
    Some("milestone"),
    "A milestone was added",
);
pub static MILESTONE_UPDATED: EventType = fact(
    "milestone.updated",
    "tasks",
    Some("milestone"),
    "A milestone changed or was archived",
);
pub static LABEL_CHANGED: EventType = fact(
    "label.changed",
    "tasks",
    Some("label"),
    "A label was added, changed or archived",
);
pub static VIEW_CHANGED: EventType = fact(
    "view.changed",
    "collections",
    Some("view"),
    "A view of a collection was added, changed or removed",
);
pub static FIELD_CHANGED: EventType = fact(
    "field.changed",
    "tasks",
    Some("field"),
    "A task field was added, changed or archived",
);

// --- pages -----------------------------------------------------------------
pub static PAGE_CONTENT_SAVED: EventType = signal(
    "page.content_saved",
    "pages",
    Some("page"),
    "A page's content or details were saved",
);
/// A page's content was kept as a new version: quick saves merged into one
/// version are one fact, which rules and webhooks hear (K3.5).
pub static PAGE_UPDATED: EventType = fact(
    "page.updated",
    "pages",
    Some("page"),
    "A page was saved as a new version",
)
.automatable();
pub static PAGE_DISCUSSION_CHANGED: EventType = signal(
    "page.discussion_changed",
    "pages",
    Some("page"),
    "A page's comments or suggestions changed",
);
// --- comments, proposals and changes on documents (C1.28) ------------------
/// A comment on a task, page, sheet, board or record: about the thing, with
/// the message's id (never its text).
pub static COMMENT_CREATED: EventType = fact(
    "comment.created",
    "messages",
    None,
    "Someone commented on a task, page, sheet, whiteboard or record",
)
.automatable();
/// Someone proposed a change to a page, sheet or board.
pub static PROPOSAL_CREATED: EventType = fact(
    "proposal.created",
    "workspace",
    None,
    "Someone proposed a change to a page, sheet or whiteboard",
)
.automatable();
pub static PROPOSAL_DECIDED: EventType = fact(
    "proposal.decided",
    "workspace",
    None,
    "A proposed change was accepted, rejected or withdrawn",
);
/// A change to a page, sheet or board was undone in a step.
pub static CHANGE_UNDONE: EventType = fact(
    "change.undone",
    "pages",
    None,
    "A change to a page, sheet or whiteboard was undone",
);

pub static PAGE_COMMENTED: EventType = fact(
    "page.commented",
    "pages",
    Some("page"),
    "Someone commented on a page",
);
pub static PAGE_COMMENT_CHANGED: EventType = fact(
    "page.comment_changed",
    "pages",
    Some("page"),
    "A comment on a page was edited, resolved or deleted",
);
pub static PAGE_VERSION_RESTORED: EventType = fact(
    "page.version_restored",
    "pages",
    Some("page"),
    "An earlier version of a page was put back",
);
pub static DECISION_RECORDED: EventType = fact(
    "decision.recorded",
    "pages",
    Some("decision"),
    "A decision was recorded",
);
pub static DECISION_UPDATED: EventType = fact(
    "decision.updated",
    "pages",
    Some("decision"),
    "A decision changed or was superseded",
);

// --- sheets ----------------------------------------------------------------
pub static SHEET_UPDATED: EventType = fact(
    "sheet.updated",
    "sheets",
    Some("sheet"),
    "A sheet's cells, tabs or name changed",
)
.automatable();
// --- artifacts -------------------------------------------------------------
pub static ARTIFACT_CREATED: EventType = fact(
    "artifact.created",
    "artifacts",
    Some("artifact"),
    "An artifact was made",
);
pub static ARTIFACT_REVISED: EventType = fact(
    "artifact.revised",
    "artifacts",
    Some("artifact"),
    "A new design of an artifact was saved",
);
pub static ARTIFACT_UPDATED: EventType = fact(
    "artifact.updated",
    "artifacts",
    Some("artifact"),
    "An artifact's title, how long it lasts or where it lives changed, it was put on a pull request, or it was archived or restored",
);
pub static ARTIFACT_RESPONSE_RECEIVED: EventType = fact(
    "artifact.response_received",
    "artifacts",
    Some("artifact"),
    "Someone sent a response to an artifact",
)
.automatable();
pub static ARTIFACT_RESPONSE_REVIEWED: EventType = fact(
    "artifact.response_reviewed",
    "artifacts",
    Some("artifact"),
    "Someone approved or declined a response to an artifact, or took the decision back",
)
.automatable();
pub static ARTIFACT_VOTES_CHANGED: EventType = fact(
    "artifact.votes_changed",
    "artifacts",
    Some("artifact"),
    "Someone voted in an artifact's poll",
);
pub static ARTIFACT_VIEWED: EventType = fact(
    "artifact.viewed",
    "artifacts",
    Some("artifact"),
    "Someone opened an artifact's design in a viewer",
);
pub static ARTIFACT_STATE_CHANGED: EventType = fact(
    "artifact.state_changed",
    "artifacts",
    Some("artifact"),
    "What an artifact keeps for one viewer changed",
);
pub static SHEET_VERSION_RESTORED: EventType = fact(
    "sheet.version_restored",
    "sheets",
    Some("sheet"),
    "An earlier revision of a sheet was put back",
);
pub static SHEET_VIEWS_CHANGED: EventType = fact(
    "sheet.views_changed",
    "sheets",
    Some("sheet"),
    "A sheet's filter views were added, changed or removed",
);
pub static SHEET_RANGES_CHANGED: EventType = fact(
    "sheet.ranges_changed",
    "sheets",
    Some("sheet"),
    "A sheet's named ranges were added, changed or removed",
);
pub static SHEET_CHARTS_CHANGED: EventType = fact(
    "sheet.charts_changed",
    "sheets",
    Some("sheet"),
    "A sheet's charts were added, changed or removed",
);
pub static SHEET_PROPOSALS_CHANGED: EventType = fact(
    "sheet.proposals_changed",
    "sheets",
    Some("sheet"),
    "A change to a sheet was proposed, or a proposal on it decided",
);

// --- dashboards ------------------------------------------------------------
pub static DASHBOARD_UPDATED: EventType = fact(
    "dashboard.updated",
    "dashboards",
    Some("dashboard"),
    "A shared dashboard's name or tiles changed, or it was removed",
);

// --- opportunities ---------------------------------------------------------
pub static OPPORTUNITY_RECORDED: EventType = fact(
    "opportunity.recorded",
    "opportunities",
    Some("opportunity"),
    "An opportunity was noticed or taught",
)
.automatable();
pub static OPPORTUNITY_UPDATED: EventType = fact(
    "opportunity.updated",
    "opportunities",
    Some("opportunity"),
    "An opportunity moved on, changed, expired or became a task",
)
.automatable();
pub static OPPORTUNITY_RESPONDED: EventType = fact(
    "opportunity.responded",
    "opportunities",
    Some("opportunity"),
    "Someone gave feedback on an opportunity",
)
.automatable();
pub static OPPORTUNITY_TAUGHT: EventType = addressed(
    "opportunity.taught",
    "opportunities",
    Some("opportunity"),
    "Someone taught you with an opportunity",
);
pub static OPPORTUNITY_DUE: EventType = addressed(
    "opportunity.due",
    "opportunities",
    Some("opportunity"),
    "An opportunity on your agenda stopped waiting",
);

// --- outside data (T1.34) ---------------------------------------------------
pub static DATA_CONNECTION_CHANGED: EventType = fact(
    "data_connection.changed",
    "collections",
    Some("data_connection"),
    "An outside data connection was made, changed or removed",
);
pub static DATA_QUERY_CHANGED: EventType = fact(
    "data_query.changed",
    "collections",
    Some("data_query"),
    "A saved outside data query was made, changed, reviewed, shared or removed, or a run of \
     it stored its answer",
);

// --- whiteboards -----------------------------------------------------------
pub static WHITEBOARD_SCENE_CHANGED: EventType = signal(
    "whiteboard.scene_changed",
    "whiteboards",
    Some("whiteboard"),
    "A whiteboard's scene or details changed",
);

/// A whiteboard's scene was kept as a new version (its revision cadence),
/// which rules and webhooks hear (K3.5).
pub static WHITEBOARD_UPDATED: EventType = fact(
    "whiteboard.updated",
    "whiteboards",
    Some("whiteboard"),
    "A whiteboard was saved as a new version",
)
.automatable();
pub static WHITEBOARD_VERSION_RESTORED: EventType = fact(
    "whiteboard.version_restored",
    "whiteboards",
    Some("whiteboard"),
    "An earlier version of a whiteboard was put back",
);
pub static WHITEBOARD_PROPOSALS_CHANGED: EventType = fact(
    "whiteboard.proposals_changed",
    "whiteboards",
    Some("whiteboard"),
    "A change to a whiteboard was proposed, or a proposal on it decided",
);
/// A board's voting session started, took or lost a vote, or ended
/// (AWD-340). It names the board alone: who voted for what is in no event.
pub static WHITEBOARD_VOTING_CHANGED: EventType = fact(
    "whiteboard.voting_changed",
    "whiteboards",
    Some("whiteboard"),
    "Voting on a whiteboard started, changed or ended",
);
pub static WHITEBOARD_TIMER_CHANGED: EventType = fact(
    "whiteboard.timer_changed",
    "whiteboards",
    Some("whiteboard"),
    "A whiteboard's timer was started or stopped",
);
pub static WHITEBOARD_PURGED: EventType = fact(
    "whiteboard.purged",
    "whiteboards",
    Some("whiteboard"),
    "A whiteboard in the trash was deleted for good",
);

// --- collections -----------------------------------------------------------
pub static COLLECTION_UPDATED: EventType = fact(
    "collection.updated",
    "collections",
    Some("collection"),
    "A collection, its fields, views or records changed",
);
pub static RECORD_CREATED: EventType = fact(
    "record.created",
    "collections",
    Some("record"),
    "A record was added to a collection",
)
.automatable();
pub static RECORD_UPDATED: EventType = fact(
    "record.updated",
    "collections",
    Some("record"),
    "A record in a collection changed",
)
.automatable();

pub static RECORD_PROPOSALS_CHANGED: EventType = fact(
    "record.proposals_changed",
    "collections",
    Some("record"),
    "A change to a record was proposed, or a proposal on it decided",
);

pub static RECORD_VERSION_RESTORED: EventType = fact(
    "record.version_restored",
    "collections",
    Some("record"),
    "An earlier version of a record was put back",
);

// --- code ------------------------------------------------------------------
pub static PULL_REQUEST_CHECKS_FAILED: EventType = fact(
    "pull_request.checks_failed",
    "code",
    Some("pull_request"),
    "Checks failed on a linked pull request",
)
.automatable();
pub static PULL_REQUEST_CHECKS_PASSED: EventType = fact(
    "pull_request.checks_passed",
    "code",
    Some("pull_request"),
    "Checks passed on a linked pull request",
)
.automatable();
pub static PULL_REQUEST_MERGED: EventType = fact(
    "pull_request.merged",
    "code",
    Some("pull_request"),
    "A linked pull request was merged",
)
.automatable();
pub static PULL_REQUEST_CLOSED: EventType = fact(
    "pull_request.closed",
    "code",
    Some("pull_request"),
    "A linked pull request was closed",
)
.automatable();
/// AWD-281: a wake for one account that watches the pull request's
/// repository. It says the checks' result changed on a head, which is not
/// the same as every check having finished.
pub static PULL_REQUEST_CHECKS_CHANGED: EventType = addressed(
    "pull_request.checks_changed",
    "code",
    Some("pull_request"),
    "Checks changed on a linked pull request you watch",
);
/// AWD-282: a wake for one account that watches the workflow: one attempt
/// of one run ended, read again from the code host before anybody is told.
pub static WORKFLOW_RUN_COMPLETED: EventType = addressed(
    "workflow_run.completed",
    "code",
    Some("workflow_run"),
    "A workflow you watch finished",
);
/// An account set or ended one of its own repository watches: for that
/// account alone, so its other sessions read its watches again.
pub static CODE_WATCH_CHANGED: EventType = signal(
    "code_watch.changed",
    "code",
    Some("code_watch"),
    "Someone's repository watches changed",
);

/// A version of a space's code went live (AWD-353), read from its address
/// or reported. The payload names the release; its tasks are read from it.
pub static RELEASE_RECORDED: EventType = fact(
    "release.recorded",
    "code",
    Some("release"),
    "A new version went live",
)
.automatable();
/// When finished tasks close, or where the running version is read, changed.
pub static RELEASE_SETTINGS_CHANGED: EventType = signal(
    "release.settings_changed",
    "code",
    None,
    "How a space tells what is live changed",
);

// --- automations -----------------------------------------------------------
/// An outside service's delivery to an incoming hook checked out (K3.26).
/// The payload holds the delivery's id; the body stays in its record.
pub static INCOMING_HOOK_RECEIVED: EventType = fact(
    "incoming_hook.received",
    "automations",
    Some("incoming_hook"),
    "An incoming hook received a delivery",
)
.automatable();

// --- links (K3.15) ---------------------------------------------------------
pub static LINK_CREATED: EventType = fact(
    "link.created",
    "workspace",
    None,
    "Someone linked two things",
);
pub static LINK_DELETED: EventType = fact(
    "link.deleted",
    "workspace",
    None,
    "Someone took a link away",
);

// --- spaces (today's projects) ---------------------------------------------
pub static SPACE_CREATED: EventType = fact(
    "space.created",
    "workspace",
    Some("space"),
    "A space was made",
);
pub static SPACE_UPDATED: EventType = fact(
    "space.updated",
    "workspace",
    Some("space"),
    "A space's name, description, icon or visibility changed",
);
pub static SPACE_ARCHIVED: EventType = fact(
    "space.archived",
    "workspace",
    Some("space"),
    "A space was archived",
);
pub static SPACE_RESTORED: EventType = fact(
    "space.restored",
    "workspace",
    Some("space"),
    "An archived space was brought back",
);
pub static SPACE_MEMBER_CHANGED: EventType = fact(
    "space.member.changed",
    "workspace",
    Some("space"),
    "Someone joined, left or changed role in a space",
);

pub static SPACE_MODULES_CHANGED: EventType = fact(
    "space.modules_changed",
    "projects",
    Some("space"),
    "A space's own module switches changed",
);

pub static SETTING_CHANGED: EventType = fact(
    "setting.changed",
    "workspace",
    None,
    "A setting was changed or reset for the workspace, a space or someone",
);
pub static ROLE_CHANGED: EventType = fact(
    "role.changed",
    "workspace",
    Some("role"),
    "A workspace role was made, changed or removed",
);
pub static WORKSPACE_MEMBER_CHANGED: EventType = fact(
    "workspace.member_changed",
    "workspace",
    Some("account"),
    "Someone's workspace role or the cap on their apps changed",
);

pub static WORKSPACE_LIFECYCLE_CHANGED: EventType = fact(
    "workspace.lifecycle_changed",
    "workspace",
    Some("workspace"),
    "A workspace was suspended, resumed, scheduled for deletion or kept",
);

// --- workspace -------------------------------------------------------------
pub static FILE_ATTACHED: EventType = fact(
    "file.attached",
    "workspace",
    Some("file"),
    "A file was attached to a message, a task or a page",
);
pub static FILE_REMOVED: EventType = fact(
    "file.removed",
    "workspace",
    Some("file"),
    "A file was removed",
);
pub static LINK_ATTACHMENT_ADDED: EventType = fact(
    "link_attachment.added",
    "workspace",
    Some("link_attachment"),
    "A link was attached to a task or a page",
);
pub static LINK_ATTACHMENT_REMOVED: EventType = fact(
    "link_attachment.removed",
    "workspace",
    Some("link_attachment"),
    "An attached link was removed",
);
pub static FILE_UPLOAD_STARTED: EventType = signal(
    "file.upload_started",
    "workspace",
    None,
    "Someone started a direct upload to the file store",
);
pub static WORKSPACE_FILE_STORE_CHANGED: EventType = fact(
    "workspace.file_store_changed",
    "workspace",
    None,
    "The workspace's own file bucket was set or stopped",
);
pub static WORKSPACE_TRANSFER_CHANGED: EventType = fact(
    "workspace.transfer_changed",
    "workspace",
    Some("workspace_transfer"),
    "A workspace export or import moved on",
);
pub static ACCOUNT_STATUS_CHANGED: EventType = signal(
    "account.status_changed",
    "workspace",
    None,
    "Someone's status changed",
);
pub static ACCOUNT_PROFILE_CHANGED: EventType = signal(
    "account.profile_changed",
    "workspace",
    None,
    "Someone's profile or avatar changed",
);
pub static CUSTOM_EMOJI_CHANGED: EventType = signal(
    "custom_emoji.changed",
    "workspace",
    None,
    "A workspace's custom emoji changed",
);
pub static THEME_CHANGED: EventType = signal(
    "theme.changed",
    "workspace",
    None,
    "Someone's theme was made, changed, offered or deleted",
);
// A connected module's things and the events it sends in (M1.13). Their
// kinds and types are the module's own, so the thing names them; the
// declared type rides in the payload.
pub static CONNECTED_THING_CHANGED: EventType = fact(
    "connected_thing.changed",
    "workspace",
    None,
    "A connected module added or changed one of its things",
);
pub static MODULE_OPERATION_RAN: EventType = fact(
    "module.operation_ran",
    "workspace",
    None,
    "Someone ran an operation a connected module declares",
);
pub static MODULE_PANEL_PRESSED: EventType = fact(
    "module.panel_pressed",
    "workspace",
    None,
    "Someone pressed a button or sent a form in a connected module's panel",
);
pub static MODULE_CONNECTED: EventType = signal(
    "module.connected",
    "workspace",
    None,
    "A connected module was installed, re-read, approved or revoked",
);
// A built module (M1.6) was made, changed, switched or archived: the
// sidebar's module entries and settings read `module_list` again.
pub static MODULE_CREATED: EventType = signal(
    "module.created",
    "workspace",
    None,
    "A built module was made",
);
pub static MODULE_UPDATED: EventType = signal(
    "module.updated",
    "workspace",
    None,
    "A built module's name, parts or navigation changed, or it was restored",
);
pub static MODULE_SWITCHED: EventType = signal(
    "module.switched",
    "workspace",
    None,
    "A built module was switched on or off",
);
pub static MODULE_REMOVED: EventType = signal(
    "module.removed",
    "workspace",
    None,
    "A built module was archived",
);
pub static MODULE_EVENT: EventType = fact(
    "module.event",
    "workspace",
    None,
    "A connected module sent an event it declares",
)
.automatable();
pub static WORKSPACE_THEMES_CHANGED: EventType = signal(
    "workspace_themes.changed",
    "workspace",
    None,
    "A theme the workspace offers changed",
);
pub static GUARDS_CHANGED: EventType = signal(
    "guards.changed",
    "agents",
    None,
    "A workspace's guards changed",
);
pub static BUDGETS_CHANGED: EventType = signal(
    "budgets.changed",
    "workspace",
    None,
    "A workspace's budgets changed",
);
pub static USUAL_MEMBERS_CHANGED: EventType = signal(
    "usual_members.changed",
    "workspace",
    None,
    "Who a workspace's new projects start with changed",
);

// --- agent homes ---------------------------------------------------------
pub static AGENT_HOME_PINS_CHANGED: EventType = signal(
    "agent_home.pins_changed",
    "agent_home",
    None,
    "Someone's pinned agents changed",
);
pub static AGENT_HOME_VIEWS_CHANGED: EventType = fact(
    "agent_home.views_changed",
    "agent_home",
    None,
    "An agent changed the views in its home",
);

// --- inbox -----------------------------------------------------------------
pub static NOTIFICATION_CHANGED: EventType = signal(
    "notification.changed",
    "inbox",
    None,
    "Someone's notifications changed",
);
pub static REPLY_REQUESTED: EventType = addressed(
    "reply.requested",
    "agents",
    Some("reply_request"),
    "You were asked to reply",
);
pub static REPLY_FOLLOWUP: EventType = addressed(
    "reply.followup",
    "agents",
    Some("reply_request"),
    "Someone followed up where you are working",
);
pub static REPLY_CANCELLED: EventType = addressed(
    "reply.cancelled",
    "agents",
    Some("reply_request"),
    "Someone stopped a reply you were asked for",
);
pub static SCHEDULE_DUE: EventType =
    addressed("schedule.due", "agents", None, "A follow-up you set is due");
pub static AGENT_PAUSED: EventType = addressed("agent.paused", "agents", None, "You were paused");
pub static AGENT_RESUMED: EventType =
    addressed("agent.resumed", "agents", None, "You were resumed");
pub static SCHEDULE_CHANGED: EventType = signal(
    "schedule.changed",
    "agents",
    Some("schedule"),
    "A follow-up of yours was set, changed or cancelled",
);
pub static CONNECTION_PUSH_DISABLED: EventType = addressed(
    "connection.push_disabled",
    "agents",
    None,
    "Pushes to a connection's webhook were turned off after failing",
);
pub static CONNECTION_CHANGED: EventType = signal(
    "connection.changed",
    "agents",
    Some("connection"),
    "A connection of yours was added, changed or removed",
);
/// What an agent's setup in a space is checked against changed, or the
/// agent reported what it can reach (AWD-284): ids only, for the space.
pub static AGENT_SETUP_CHANGED: EventType = signal(
    "agent_setup.changed",
    "agents",
    Some("agent_setup"),
    "An agent's setup in a space was changed or checked",
);
/// An agent reported a machine it runs on, or one was forgotten (the
/// Machine view of its home): ids only, the report stays in its row.
pub static MACHINE_CHANGED: EventType = signal(
    "machine.changed",
    "agent_home",
    None,
    "An agent's machine report arrived or was forgotten",
);
pub static CONNECTED_APP_AGENTS_CHANGED: EventType = signal(
    "connected_app.agents_changed",
    "agents",
    None,
    "Which agents one of your connected apps may also act as changed",
);
pub static ACCOUNT_MANAGERS_CHANGED: EventType = signal(
    "account.managers_changed",
    "agents",
    None,
    "Who manages an agent or app changed",
);
/// Who may read what changed for an account (K5.8): staged by triggers
/// on memberships, whatever wrote them, so live connections work out what
/// they hear again.
pub static ACCOUNT_ACCESS_CHANGED: EventType = signal(
    "account.access_changed",
    "workspace",
    None,
    "What someone may see changed",
);
/// A session was signed out (H1.63 follow-up): staged by a trigger on
/// `sessions`, whatever revoked it, so a live connection that opens later
/// on any instance with one of its tickets is refused. The payload names
/// the session; the account is the audience.
pub static SESSION_REVOKED: EventType = signal(
    "session.revoked",
    "workspace",
    None,
    "Someone signed out of a session",
);
pub static ACCOUNT_REF_CHANGED: EventType = signal(
    "account.ref_changed",
    "agents",
    None,
    "Which agent elsewhere an agent account is changed, or a rebind waits",
);
pub static GROUP_CHANGED: EventType = fact(
    "group.changed",
    "workspace",
    None,
    "A group was made, changed, archived or brought back, or its members changed",
);
pub static THING_SHARE_CHANGED: EventType = signal(
    "thing.share_changed",
    "pages",
    None,
    "One thing was shared, or a share or link was revoked",
);
/// The Docs tree changed (AWD-223): a folder was made, renamed or removed,
/// something moved, or who may see something changed. Ids only.
pub static DOC_TREE_CHANGED: EventType = signal(
    "doc.tree_changed",
    "workspace",
    None,
    "A folder changed, a document moved, or who may see one changed",
);
// --- knowledge: notes an account keeps about itself ------------------------

/// Someone's private notes changed (a note saved or forgotten, or who reads
/// them). Heard by the account they are about and each account it let in,
/// one by one; it carries ids only, never a note's words. A signal: it is
/// there so their open screens read the list again, and is no history.
pub static KNOWLEDGE_CHANGED: EventType = signal(
    "knowledge.changed",
    "knowledge",
    None,
    "Private notes you keep or read changed",
);

// --- suggestions: drafts and analyses from the workspace's model ----------

/// Someone had a task written up from their words (AWD-231): nothing was
/// made, so only they hear it, and it carries no words.
pub static TASK_DRAFTED: EventType = signal(
    "task.drafted",
    "suggestions",
    Some("space"),
    "A task was written up from someone's words",
);

/// Every event type, in module order.
pub fn catalog() -> &'static [&'static EventType] {
    static CATALOG: &[&EventType] = &[
        &CONVERSATION_CREATED,
        &CONVERSATION_UPDATED,
        &CONVERSATION_ARCHIVED,
        &CONVERSATION_MEMBER_REMOVED,
        &CONVERSATION_MEMBER_ADDED,
        &CONVERSATION_REPLY_REQUESTS_CHANGED,
        &CONVERSATION_READ,
        &MESSAGE_CREATED,
        &COMMENT_CREATED,
        &PROPOSAL_CREATED,
        &PROPOSAL_DECIDED,
        &CHANGE_UNDONE,
        &MESSAGE_MENTIONED,
        &MESSAGE_EDITED,
        &MESSAGE_REMOVED,
        &MESSAGE_REACTED,
        &MESSAGE_REACTIONS_CHANGED,
        &CONVERSATION_PINS_CHANGED,
        &MESSAGE_DRAFT_CHANGED,
        &NOTIFICATION_KEYWORDS_CHANGED,
        &SERVER_FIRST_LOOK_CHANGED,
        &SIDEBAR_CHANGED,
        &AGENT_HOME_PINS_CHANGED,
        &AGENT_HOME_VIEWS_CHANGED,
        &SAVED_SEARCHES_CHANGED,
        &FOLLOWS_CHANGED,
        &INBOX_VIEWS_CHANGED,
        &DM_RULES_CHANGED,
        &THREAD_STATUS_CHANGED,
        &RUN_UPDATED,
        &RUN_FINISHED,
        &RUN_START_ASKED,
        &RUN_CANCEL_ASKED,
        &REQUEST_RAISED,
        &REQUEST_ANSWERED,
        &REQUEST_CANCELLED,
        &REQUEST_EXPIRED,
        &TASK_CREATED,
        &TASK_UPDATED,
        &TASK_ASSIGNED,
        &TASK_DELEGATED,
        &TASK_PROPOSALS_CHANGED,
        &TASK_TRIAGED,
        &TASK_SNOOZE_ENDED,
        &TRIAGE_RULES_CHANGED,
        &CYCLES_CHANGED,
        &SPACE_STATUS_CHANGED,
        &CYCLE_STARTED,
        &CYCLE_ENDED,
        &COMMENT_MENTIONED,
        &TASK_PLACEMENT_CHANGED,
        &TASK_COMMENTED,
        &TASK_COMMENT_CHANGED,
        &MILESTONE_CREATED,
        &MILESTONE_UPDATED,
        &LABEL_CHANGED,
        &VIEW_CHANGED,
        &FIELD_CHANGED,
        &PAGE_CONTENT_SAVED,
        &PAGE_UPDATED,
        &PAGE_DISCUSSION_CHANGED,
        &PAGE_COMMENTED,
        &PAGE_COMMENT_CHANGED,
        &PAGE_VERSION_RESTORED,
        &DECISION_RECORDED,
        &DECISION_UPDATED,
        &SHEET_UPDATED,
        &SHEET_VERSION_RESTORED,
        &SHEET_VIEWS_CHANGED,
        &SHEET_RANGES_CHANGED,
        &SHEET_CHARTS_CHANGED,
        &SHEET_PROPOSALS_CHANGED,
        &ARTIFACT_CREATED,
        &ARTIFACT_REVISED,
        &ARTIFACT_UPDATED,
        &ARTIFACT_RESPONSE_RECEIVED,
        &ARTIFACT_RESPONSE_REVIEWED,
        &ARTIFACT_VOTES_CHANGED,
        &ARTIFACT_VIEWED,
        &ARTIFACT_STATE_CHANGED,
        &DASHBOARD_UPDATED,
        &OPPORTUNITY_RECORDED,
        &OPPORTUNITY_UPDATED,
        &OPPORTUNITY_RESPONDED,
        &OPPORTUNITY_TAUGHT,
        &OPPORTUNITY_DUE,
        &DATA_CONNECTION_CHANGED,
        &DATA_QUERY_CHANGED,
        &WHITEBOARD_SCENE_CHANGED,
        &WHITEBOARD_UPDATED,
        &WHITEBOARD_VERSION_RESTORED,
        &WHITEBOARD_PROPOSALS_CHANGED,
        &WHITEBOARD_VOTING_CHANGED,
        &WHITEBOARD_TIMER_CHANGED,
        &WHITEBOARD_PURGED,
        &COLLECTION_UPDATED,
        &RECORD_CREATED,
        &RECORD_UPDATED,
        &RECORD_PROPOSALS_CHANGED,
        &RECORD_VERSION_RESTORED,
        &PULL_REQUEST_CHECKS_FAILED,
        &PULL_REQUEST_CHECKS_PASSED,
        &PULL_REQUEST_MERGED,
        &PULL_REQUEST_CLOSED,
        &PULL_REQUEST_CHECKS_CHANGED,
        &WORKFLOW_RUN_COMPLETED,
        &CODE_WATCH_CHANGED,
        &RELEASE_RECORDED,
        &RELEASE_SETTINGS_CHANGED,
        &INCOMING_HOOK_RECEIVED,
        &LINK_CREATED,
        &LINK_DELETED,
        &SPACE_CREATED,
        &SPACE_UPDATED,
        &SPACE_ARCHIVED,
        &SPACE_RESTORED,
        &SPACE_MEMBER_CHANGED,
        &SPACE_MODULES_CHANGED,
        &SETTING_CHANGED,
        &ROLE_CHANGED,
        &WORKSPACE_MEMBER_CHANGED,
        &WORKSPACE_LIFECYCLE_CHANGED,
        &CONNECTED_THING_CHANGED,
        &MODULE_OPERATION_RAN,
        &MODULE_PANEL_PRESSED,
        &MODULE_CONNECTED,
        &MODULE_CREATED,
        &MODULE_UPDATED,
        &MODULE_SWITCHED,
        &MODULE_REMOVED,
        &MODULE_EVENT,
        &FILE_ATTACHED,
        &FILE_REMOVED,
        &LINK_ATTACHMENT_ADDED,
        &LINK_ATTACHMENT_REMOVED,
        &FILE_UPLOAD_STARTED,
        &WORKSPACE_FILE_STORE_CHANGED,
        &WORKSPACE_TRANSFER_CHANGED,
        &ACCOUNT_STATUS_CHANGED,
        &ACCOUNT_PROFILE_CHANGED,
        &CUSTOM_EMOJI_CHANGED,
        &THEME_CHANGED,
        &WORKSPACE_THEMES_CHANGED,
        &GUARDS_CHANGED,
        &BUDGETS_CHANGED,
        &USUAL_MEMBERS_CHANGED,
        &NOTIFICATION_CHANGED,
        &REPLY_REQUESTED,
        &REPLY_FOLLOWUP,
        &REPLY_CANCELLED,
        &SCHEDULE_DUE,
        &KNOWLEDGE_CHANGED,
        &AGENT_PAUSED,
        &AGENT_RESUMED,
        &SCHEDULE_CHANGED,
        &CONNECTION_PUSH_DISABLED,
        &CONNECTION_CHANGED,
        &AGENT_SETUP_CHANGED,
        &MACHINE_CHANGED,
        &CONNECTED_APP_AGENTS_CHANGED,
        &ACCOUNT_MANAGERS_CHANGED,
        &ACCOUNT_ACCESS_CHANGED,
        &SESSION_REVOKED,
        &ACCOUNT_REF_CHANGED,
        &THING_SHARE_CHANGED,
        &DOC_TREE_CHANGED,
        &TASK_DRAFTED,
        &GROUP_CHANGED,
    ];
    CATALOG
}

/// The catalogue entry called `name`.
pub fn get(name: &str) -> Option<&'static EventType> {
    catalog().iter().copied().find(|ty| ty.name == name)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    #[test]
    fn every_name_is_dotted_unique_and_well_formed() {
        let mut seen = BTreeSet::new();
        for ty in catalog() {
            assert!(seen.insert(ty.name), "{} is listed twice", ty.name);
            let parts = ty.name.split('.').collect::<Vec<_>>();
            assert!(parts.len() >= 2, "{} is not dotted", ty.name);
            for part in parts {
                assert!(
                    part.starts_with(|c: char| c.is_ascii_lowercase())
                        && part
                            .chars()
                            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_'),
                    "{} breaks the name rule",
                    ty.name
                );
            }
            assert!(ty.name.len() <= 80);
            assert!(!ty.summary.is_empty(), "{} has no summary", ty.name);
            if let Some(kind) = ty.thing_kind {
                assert!(kind.len() >= 2 && kind.len() <= 40, "{kind}");
            }
            // A signal is never part of the audit trail.
            assert!(
                !(ty.audited && ty.class == EventClass::Signal),
                "{}",
                ty.name
            );
        }
    }

    /// The triggers of K3.8 stage events by name in SQL; each is here.
    #[test]
    fn every_type_a_trigger_stages_is_in_the_catalogue() {
        let sql = concat!(
            include_str!("../../migrations/20261114194000_events_for_quiet_writes.sql"),
            include_str!("../../migrations/20261117140000_access_changed_signal.sql"),
        );
        let mut found = 0;
        for piece in sql.split('\'') {
            let dotted = piece.split('.').count() >= 2
                && piece
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c == '.' || c == '_');
            // Questions became requests (A1.8), whose events are staged
            // from Rust; their trigger went with person_questions.
            let retired = matches!(piece, "question.asked" | "question.answered");
            if dotted && !retired && !piece.starts_with("aw.") {
                assert!(
                    get(piece).is_some(),
                    "{piece} is staged but not in the catalogue"
                );
                found += 1;
            }
        }
        assert!(found >= 15, "{found}");
    }

    #[test]
    fn every_webhook_type_is_in_the_catalogue_and_automatable() {
        for (name, _) in crate::events::EVENT_TYPES {
            let ty = get(name).unwrap_or_else(|| panic!("{name} is not in the catalogue"));
            assert!(ty.automatable, "{name}");
        }
    }
}
