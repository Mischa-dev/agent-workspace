//! Link attachments as operations (AWD-339): add a link to a task or a page,
//! list the links on a message, task, page or conversation, open one, and
//! remove one. Links sent with a message or comment go with the send
//! (`message_send`, `reply_send`, `task_comment_create`, `comment_create`
//! take `links`).
//!
//! The target is what the link is on, so the dispatcher finds it as the
//! caller may see it (a page by `page_visible_to`, a message by
//! `conversation_visible_to`). What each needs beyond seeing it is checked
//! here by what the link is on: editing the task or the page to add or
//! remove one, seeing tasks to read a task's, and having sent the message
//! to take a link off it.

use rmcp::schemars::{self, JsonSchema};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use super::{Holder, LinkAttachment, LinkAttachmentInput, Placed};
use crate::{
    error::AppError,
    events::{Audience, NewEvent, catalog},
    ops::{
        Idempotency, OpCall, OpError, OpKind, Operation, Perm, Registry, Target, Targeted,
        refs::{IdRef, MessageRef},
    },
    policy::{Action, Decision},
    work_item_commands::{authorize_mutation, lock_membership},
};

pub fn register_ops(registry: &mut Registry) {
    registry
        .add::<LinkAttachmentAdd>()
        .add::<LinkAttachmentList>()
        .add::<LinkAttachmentGet>()
        .add::<LinkAttachmentRemove>();
}

/// The most links one list answers with.
const LIST_LIMIT: i64 = 200;

/// Checks the caller holds `permission` where the target is, for a read:
/// anything they can't is `not_found`, so a list says nothing it shouldn't.
async fn may_see(
    call: &mut OpCall<'_>,
    permission: Perm,
    what: &'static str,
) -> Result<(), OpError> {
    let caller = &call.ctx.caller;
    let at = call.ctx.lands();
    let tx = call.tx().await?;
    crate::access::check(tx, caller, crate::access::Need::permission(permission), at)
        .await?
        .map(drop)
        .map_err(|_| OpError::not_found(what))
}

/// Checks the caller may edit the task now: their role there, the space
/// and the task open.
async fn may_edit_task(call: &mut OpCall<'_>, task_id: Uuid) -> Result<(), OpError> {
    let actor = crate::work_item_commands::CommandActor::from(call.ctx);
    let tx = call.tx().await?;
    let project_id = sqlx::query_as::<_, (Uuid, bool)>(
        "SELECT project_id, archived_at IS NULL FROM task_rows WHERE id = $1",
    )
    .bind(task_id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(AppError::from)?
    .ok_or(OpError::not_found("That task"))?;
    let membership = lock_membership(tx, actor.actor_id, project_id.0)
        .await?
        .ok_or(OpError::not_found("That task"))?;
    if authorize_mutation(&actor, &membership, Action::WorkItemEdit, Some(task_id))?
        != Decision::Allow
    {
        return Err(OpError::Denied {
            reason: crate::ops::DenyReason::Role {
                permission: Perm::TasksEdit,
            },
            message: "Your role here doesn't let you edit this task's links.".into(),
        });
    }
    if membership.project_archived_at.is_some() {
        return Err(AppError::ProjectArchived.into());
    }
    if !project_id.1 {
        return Err(OpError::invalid(
            "taskId",
            "That task is archived. Restore it to change its links.",
        ));
    }
    let caller = &call.ctx.caller;
    let at = call.ctx.lands();
    crate::ops::also_needs(
        call.tx().await?,
        caller,
        at,
        Perm::TasksEdit,
        "link_attachment",
    )
    .await
}

/// Checks the caller may edit the page now, and that it is open.
async fn may_edit_page(call: &mut OpCall<'_>, page_id: Uuid) -> Result<(), OpError> {
    let caller = &call.ctx.caller;
    let at = call.ctx.lands();
    crate::ops::also_needs(
        call.tx().await?,
        caller,
        at,
        Perm::PagesEdit,
        "link_attachment",
    )
    .await?;
    let open = sqlx::query_scalar::<_, bool>(
        "-- visibility: the target found the page through page_visible_to\n\
         SELECT archived_at IS NULL FROM project_pages WHERE id = $1",
    )
    .bind(page_id)
    .fetch_optional(&mut **call.tx().await?)
    .await
    .map_err(AppError::from)?
    .ok_or(OpError::not_found("That page"))?;
    if !open {
        return Err(OpError::invalid(
            "pageId",
            "That page is archived. Restore it to change its links.",
        ));
    }
    Ok(())
}

/// Stages the event for a task's or page's links changing.
async fn emit(
    call: &mut OpCall<'_>,
    ty: &'static crate::events::EventType,
    holder: Holder,
    link_id: Uuid,
) -> Result<(), OpError> {
    let Some(space) = call.ctx.space_id else {
        return Ok(());
    };
    let actor = call.account_id();
    let tx = call.tx().await?;
    crate::events::emit(
        tx,
        NewEvent::thing(ty, space, holder.thing_kind(), holder.id())
            .access_thing(holder.id())
            .audience(Audience::Space)
            .actor(actor)
            .payload({
                let mut payload = json!({ "linkId": link_id });
                payload[holder.payload_key()] = json!(holder.id());
                payload
            }),
    )
    .await?;
    Ok(())
}

impl Holder {
    fn payload_key(self) -> &'static str {
        match self {
            Self::Task(_) => "taskId",
            Self::Page(_) => "pageId",
        }
    }
}

// ---------------------------------------------------------------------------
// link_attachment_add

pub struct LinkAttachmentAdd;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LinkAttachmentAddInput {
    /// The task to attach it to: its ID, link, or key such as AW-12.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<IdRef>,
    /// Or the page to attach it to: its ID or link.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page_id: Option<IdRef>,
    /// The address: an http or https URL, kept with its query and fragment.
    /// Without a scheme, https is assumed. It is never opened or fetched.
    pub url: String,
    /// A title to show instead of the address (up to 300 characters).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

impl LinkAttachmentAddInput {
    fn holder(&self) -> Result<Holder, OpError> {
        match (self.task_id, self.page_id) {
            (Some(task), None) => Ok(Holder::Task(task.id())),
            (None, Some(page)) => Ok(Holder::Page(page.id())),
            _ => Err(OpError::invalid(
                "taskId",
                "Pass either taskId or pageId. To send a link in a message, pass links to \
                 message_send or reply_send.",
            )),
        }
    }
}

impl Targeted for LinkAttachmentAddInput {
    fn target(&self) -> Target {
        match (self.task_id, self.page_id) {
            (Some(task), _) => Target::thing("task", task.id()),
            (None, Some(page)) => Target::thing("page", page.id()),
            (None, None) => Target::Account,
        }
    }
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct LinkAttached {
    pub link: LinkAttachment,
    /// True when the address was on it already: that link is answered, and
    /// nothing was added.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub already_attached: bool,
}

impl Operation for LinkAttachmentAdd {
    const NAME: &'static str = "link_attachment_add";
    const KIND: OpKind = OpKind::Change;
    const MODULE: &'static str = "workspace";
    // Editing the task or the page, checked by which it is.
    const PERMISSION: Option<Perm> = None;
    const IDEMPOTENCY: Idempotency = Idempotency::Dispatcher;
    const TITLE: &'static str = "Attach a link";
    const DESCRIPTION: &'static str = "Attach an external link (an http or https URL, with an \
        optional title) to a task or a page, beside its files. It is kept as given, query and \
        fragment included, and never fetched, so links behind a sign-in work too; attaching \
        it changes nothing at the destination. The same address already there answers with \
        that link. To send links with a message or comment, pass links to message_send, \
        reply_send, task_comment_create or comment_create instead.";
    const EMITS: &'static [&'static str] = &["link_attachment.added"];

    type Input = LinkAttachmentAddInput;
    type Output = LinkAttached;

    async fn run(
        call: &mut OpCall<'_>,
        input: LinkAttachmentAddInput,
    ) -> Result<LinkAttached, OpError> {
        let holder = input.holder()?;
        let link = super::clean(&LinkAttachmentInput {
            url: input.url,
            title: input.title,
        })
        .map_err(|message| OpError::invalid("url", message))?;
        match holder {
            Holder::Task(id) => may_edit_task(call, id).await?,
            Holder::Page(id) => may_edit_page(call, id).await?,
        }
        let actor = call.account_id();
        let added = super::add(call.tx().await?, holder, actor, &link).await?;
        if !added.existed {
            emit(call, &catalog::LINK_ATTACHMENT_ADDED, holder, added.link.id).await?;
        }
        call.audit_target(
            "link_attachment",
            added.link.id,
            json!({ "on": holder.thing_kind(), "onId": holder.id() }),
        );
        Ok(LinkAttached {
            link: added.link,
            already_attached: added.existed,
        })
    }
}

// ---------------------------------------------------------------------------
// link_attachment_list

pub struct LinkAttachmentList;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LinkAttachmentListInput {
    /// A task: its own links and its comments', oldest first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<IdRef>,
    /// Or a page: its links, oldest first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page_id: Option<IdRef>,
    /// Or a message: the links sent with it, in order.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message_id: Option<MessageRef>,
    /// Or a channel, thread, DM or group: every link sent there, newest
    /// first, up to 200.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conversation_id: Option<IdRef>,
}

enum Listed {
    Task(Uuid),
    Page(Uuid),
    Message(Uuid),
    Conversation(Uuid),
}

impl LinkAttachmentListInput {
    fn listed(&self) -> Option<Listed> {
        match (
            self.task_id,
            self.page_id,
            self.message_id,
            self.conversation_id,
        ) {
            (Some(task), None, None, None) => Some(Listed::Task(task.id())),
            (None, Some(page), None, None) => Some(Listed::Page(page.id())),
            (None, None, Some(message), None) => Some(Listed::Message(message.id())),
            (None, None, None, Some(conversation)) => Some(Listed::Conversation(conversation.id())),
            _ => None,
        }
    }
}

impl Targeted for LinkAttachmentListInput {
    fn target(&self) -> Target {
        match self.listed() {
            Some(Listed::Task(id)) => Target::thing("task", id),
            Some(Listed::Page(id)) => Target::thing("page", id),
            Some(Listed::Message(id)) => Target::thing("message", id),
            Some(Listed::Conversation(id)) => Target::thing("conversation", id),
            None => Target::Account,
        }
    }
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct LinkAttachmentListing {
    pub links: Vec<LinkAttachment>,
}

impl Operation for LinkAttachmentList {
    const NAME: &'static str = "link_attachment_list";
    const KIND: OpKind = OpKind::Query;
    const MODULE: &'static str = "workspace";
    // Seeing what they are on, checked by which it is.
    const PERMISSION: Option<Perm> = None;
    const IDEMPOTENCY: Idempotency = Idempotency::None;
    const TITLE: &'static str = "List attached links";
    const DESCRIPTION: &'static str = "List the external links attached to a task (with its \
        comments'), a page, a message, or sent in a conversation. Each has its url, the host \
        it really goes to, and its title. Pass exactly one of taskId, pageId, messageId or \
        conversationId.";

    type Input = LinkAttachmentListInput;
    type Output = LinkAttachmentListing;

    async fn run(
        call: &mut OpCall<'_>,
        input: LinkAttachmentListInput,
    ) -> Result<LinkAttachmentListing, OpError> {
        let Some(listed) = input.listed() else {
            return Err(OpError::invalid(
                "taskId",
                "Pass exactly one of taskId, pageId, messageId or conversationId.",
            ));
        };
        let reader = call.account_id();
        let links = match listed {
            Listed::Task(id) => {
                may_see(call, Perm::TasksView, "That task").await?;
                super::for_task(call.tx().await?, id, reader).await?
            }
            Listed::Page(id) => super::for_page(call.tx().await?, id).await?,
            Listed::Message(id) => {
                let tx = call.tx().await?;
                if message_hidden(tx, reader, id).await? {
                    return Err(OpError::not_found("That message"));
                }
                super::for_messages(tx, &[id])
                    .await?
                    .remove(&id)
                    .unwrap_or_default()
            }
            Listed::Conversation(id) => {
                let tx = call.tx().await?;
                if crate::conversations::task_discussion_hidden(tx, reader, id).await? {
                    return Err(OpError::not_found("That conversation"));
                }
                super::for_conversation(tx, id, reader, LIST_LIMIT).await?
            }
        };
        Ok(LinkAttachmentListing { links })
    }
}

/// Whether a message in a task's discussion is hidden from a reader who
/// can't see tasks there (C1.4): its links are, like its files.
async fn message_hidden(
    connection: &mut sqlx::PgConnection,
    reader: Uuid,
    message_id: Uuid,
) -> Result<bool, AppError> {
    let conversation = sqlx::query_scalar::<_, Uuid>(
        "-- visibility: the target found the message through conversation_visible_to\n\
         SELECT conversation_id FROM messages WHERE id = $1",
    )
    .bind(message_id)
    .fetch_optional(&mut *connection)
    .await?;
    match conversation {
        Some(conversation) => {
            crate::conversations::task_discussion_hidden(connection, reader, conversation).await
        }
        None => Ok(true),
    }
}

/// Checks the reader may see the link's own place beyond the target's
/// check: seeing tasks for a task's link, the task discussion rule for a
/// comment's.
async fn may_read(call: &mut OpCall<'_>, placed: &Placed) -> Result<(), OpError> {
    if placed.work_item_id.is_some() {
        may_see(call, Perm::TasksView, "That link").await?;
    }
    let reader = call.account_id();
    if let Some(message) = placed.message_id
        && message_hidden(call.tx().await?, reader, message).await?
    {
        return Err(OpError::not_found("That link"));
    }
    Ok(())
}

async fn placed(call: &mut OpCall<'_>, id: Uuid) -> Result<(Placed, LinkAttachment), OpError> {
    super::placed(call.tx().await?, id)
        .await?
        .ok_or(OpError::not_found("That link"))
}

// ---------------------------------------------------------------------------
// link_attachment_get

pub struct LinkAttachmentGet;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LinkAttachmentGetInput {
    /// The link's ID, from a message, task or page, or link_attachment_list.
    pub link_id: IdRef,
}

impl Targeted for LinkAttachmentGetInput {
    fn target(&self) -> Target {
        Target::thing("link_attachment", self.link_id.id())
    }
}

impl Operation for LinkAttachmentGet {
    const NAME: &'static str = "link_attachment_get";
    const KIND: OpKind = OpKind::Describe;
    const MODULE: &'static str = "workspace";
    // Seeing what it is on, checked by which it is.
    const PERMISSION: Option<Perm> = None;
    const IDEMPOTENCY: Idempotency = Idempotency::None;
    const TITLE: &'static str = "Open an attached link";
    const DESCRIPTION: &'static str = "One attached link by its ID: its url, the host it really \
        goes to, its title, who added it and what it is on (messageId, taskId or pageId). The \
        server never fetches the address.";

    type Input = LinkAttachmentGetInput;
    type Output = LinkAttachment;

    async fn run(
        call: &mut OpCall<'_>,
        input: LinkAttachmentGetInput,
    ) -> Result<LinkAttachment, OpError> {
        let (placed, view) = placed(call, input.link_id.id()).await?;
        may_read(call, &placed).await?;
        Ok(view)
    }
}

// ---------------------------------------------------------------------------
// link_attachment_remove

pub struct LinkAttachmentRemove;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LinkAttachmentRemoveInput {
    /// The link's ID.
    pub link_id: IdRef,
}

impl Targeted for LinkAttachmentRemoveInput {
    fn target(&self) -> Target {
        Target::thing("link_attachment", self.link_id.id())
    }
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct LinkRemoved {
    #[schemars(with = "String")]
    pub link_id: Uuid,
    pub removed: bool,
}

impl Operation for LinkAttachmentRemove {
    const NAME: &'static str = "link_attachment_remove";
    const KIND: OpKind = OpKind::Change;
    const MODULE: &'static str = "workspace";
    // Editing the task or page, or having sent the message.
    const PERMISSION: Option<Perm> = None;
    const IDEMPOTENCY: Idempotency = Idempotency::Dispatcher;
    const TITLE: &'static str = "Remove an attached link";
    const DESCRIPTION: &'static str = "Take an attached link off its task, page or message, for \
        everyone. Anyone who can edit the task or page may; a link sent with a message only by \
        whoever sent it. Nothing changes at the destination.";
    const EMITS: &'static [&'static str] = &["link_attachment.removed"];

    type Input = LinkAttachmentRemoveInput;
    type Output = LinkRemoved;

    async fn run(
        call: &mut OpCall<'_>,
        input: LinkAttachmentRemoveInput,
    ) -> Result<LinkRemoved, OpError> {
        let (placed, _) = placed(call, input.link_id.id()).await?;
        may_read(call, &placed).await?;
        let holder = match (placed.work_item_id, placed.page_id) {
            (Some(task), _) => {
                may_edit_task(call, task).await?;
                Some(Holder::Task(task))
            }
            (None, Some(page)) => {
                may_edit_page(call, page).await?;
                Some(Holder::Page(page))
            }
            (None, None) => {
                // A message's link is its sender's, as the message is.
                if placed.added_by != call.account_id() {
                    return Err(OpError::Denied {
                        reason: crate::ops::DenyReason::Role {
                            permission: Perm::ChannelsPost,
                        },
                        message: "Only whoever sent the message can take its links off.".into(),
                    });
                }
                // As sending does: in a thing's discussion that is the
                // thing's "comment on" permission, not posting in channels.
                let subject = match placed.conversation_id {
                    Some(conversation) => {
                        crate::discussion::subject_kind_of(call.tx().await?, conversation).await?
                    }
                    None => None,
                };
                let permission =
                    subject.map_or(Perm::ChannelsPost, |kind| kind.comment_permission());
                // A page shared with them to comment (C1.27) lets them as well.
                let shared = match (subject, placed.conversation_id) {
                    (Some(_), Some(conversation)) => {
                        sqlx::query_scalar::<_, bool>("SELECT page_discussion_shared($1, $2)")
                            .bind(conversation)
                            .bind(call.account_id())
                            .fetch_one(&mut **call.tx().await?)
                            .await
                            .map_err(AppError::from)?
                    }
                    _ => false,
                };
                if !shared {
                    let caller = &call.ctx.caller;
                    let at = call.ctx.lands();
                    crate::ops::also_needs(
                        call.tx().await?,
                        caller,
                        at,
                        permission,
                        "link_attachment",
                    )
                    .await?;
                }
                None
            }
        };
        let actor = call.account_id();
        let removed = super::remove(call.tx().await?, placed.id, actor).await?;
        if removed {
            match holder {
                Some(holder) => {
                    emit(call, &catalog::LINK_ATTACHMENT_REMOVED, holder, placed.id).await?;
                }
                None => {
                    if let (Some(message), Some(conversation)) =
                        (placed.message_id, placed.conversation_id)
                    {
                        let place = placed.space_id.unwrap_or(crate::spaces::DIRECT);
                        let tx = call.tx().await?;
                        crate::events::emit(
                            tx,
                            NewEvent::thing(
                                &catalog::LINK_ATTACHMENT_REMOVED,
                                place,
                                "message",
                                message,
                            )
                            .access_thing(conversation)
                            .audience(Audience::ConversationOf(conversation))
                            .actor(actor)
                            .payload(json!({
                                "linkId": placed.id,
                                "messageId": message,
                                "conversationId": conversation,
                            })),
                        )
                        .await?;
                    }
                }
            }
        }
        call.audit_target("link_attachment", placed.id, json!({}));
        Ok(LinkRemoved {
            link_id: placed.id,
            removed,
        })
    }
}
