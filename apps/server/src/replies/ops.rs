//! Reply requests as operations (K2.9): an agent claims a request, reports
//! progress, replies, passes or releases it; a person stops one or asks the
//! agent again. Each runs the transition the hand-written tool ran
//! (`mcp::replies`, over `replies.rs`), with its generation fence, lease and
//! own audit row, as the caller the dispatcher checked. The web gets the
//! same operations (claim and release included), so people can see and use
//! them. The inbox is a read over the same requests.

use rmcp::schemars::{self, JsonSchema};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{
    mcp::{
        replies::{
            self, ClaimProjection, ProgressProjection, ReplyClaimArguments, ReplyPassArguments,
            ReplyProgressArguments, ReplyReleaseArguments, ReplyRetryArguments, ReplySendArguments,
            ReplyStopArguments, ReplyStreamArguments, ResolutionProjection, RetryProjection,
            StopProjection,
        },
        task_commands::{principal_for, tool_answer},
    },
    ops::{
        Idempotency, OpCall, OpError, OpKind, Operation, Perm, Registry, Target, Targeted,
        refs::{IdRef, parse_id},
    },
};

pub fn register_ops(registry: &mut Registry) {
    registry
        .add::<InboxList>()
        .add::<ReplyClaim>()
        .add::<ReplySend>()
        .add::<ReplyProgressReport>()
        .add::<ReplyStream>()
        .add::<ReplyWorkGet>()
        .add::<super::working::WorkingList>()
        .add::<ReplyPass>()
        .add::<ReplyRelease>()
        .add::<ReplyStop>()
        .add::<ReplyStopAll>()
        .add::<ReplyRetry>()
        .add::<super::agents::ReplyReasonGet>()
        .add::<super::chains::WakeChainGet>()
        .add::<super::chains::WakeChainList>()
        .add::<super::chains::WakeList>()
        .add::<super::chains::WakeChainStop>()
        .add::<super::chains::WakeChainResume>();
}

/// The caller's own reply request (the agent it asks).
fn request(id: &str) -> Target {
    Target::thing("reply_request", parse_id(id).unwrap_or_else(Uuid::nil))
}

/// A reply request in a conversation the caller sees.
fn request_seen(id: &str) -> Target {
    Target::thing("reply_request_seen", parse_id(id).unwrap_or_else(Uuid::nil))
}

/// One operation over a reply transition that audits itself and is
/// retried through the dispatcher's request ids.
macro_rules! reply_op {
    (
        $op:ident {
            name: $name:literal,
            kind: $kind:ident,
            found: $found:ident,
            title: $title:literal,
            description: $description:expr,
            emits: $emits:literal,
            input: $input:ty,
            output: $output:ty,
            run: $command:path
        }
    ) => {
        pub(crate) struct $op;

        impl Targeted for $input {
            fn target(&self) -> Target {
                $found(&self.request_id)
            }
        }

        impl Operation for $op {
            const NAME: &'static str = $name;
            const KIND: OpKind = OpKind::$kind;
            const MODULE: &'static str = "messages";
            const PERMISSION: Option<Perm> = Some(Perm::ChannelsPost);
            const IDEMPOTENCY: Idempotency = Idempotency::Dispatcher;
            const TITLE: &'static str = $title;
            const DESCRIPTION: &'static str = $description;
            const EMITS: &'static [&'static str] = &[$emits];

            type Input = $input;
            type Output = $output;

            async fn run(call: &mut OpCall<'_>, input: $input) -> Result<$output, OpError> {
                let principal = principal_for(call.ctx, None);
                // A2.15: answering a request is made for its asker.
                let acting = crate::replies::asker::acting_for_request(
                    call.state,
                    call.ctx.caller.account_id,
                    &input.request_id,
                )
                .await;
                let answer = tool_answer(
                    crate::access::acting::within(acting, $command(call.state, &principal, input))
                        .await
                        .into_tool(),
                )?;
                call.audited_by_command();
                Ok(answer)
            }
        }
    };
}

// reply_claim shows the pictures of the message it is about (AWD-369), so an
// agent asked about a screenshot sees it without fetching it.

pub(crate) struct ReplyClaim;

/// The most pictures a claim shows, and their size together: what a model
/// looks at in one go. The rest are listed, for file_get.
const PICTURES: usize = 4;
const PICTURE_BYTES: i64 = 3 * 1024 * 1024;

impl Targeted for ReplyClaimArguments {
    fn target(&self) -> Target {
        request(&self.request_id)
    }
}

impl Operation for ReplyClaim {
    const NAME: &'static str = "reply_claim";
    const KIND: OpKind = OpKind::Change;
    const MODULE: &'static str = "messages";
    const PERMISSION: Option<Perm> = Some(Perm::ChannelsPost);
    const IDEMPOTENCY: Idempotency = Idempotency::Dispatcher;
    const TITLE: &'static str = "Claim reply request";
    const DESCRIPTION: &'static str = "Claim a reply request before answering it. Returns the \
        conversation, recent messages and the pictures sent with the message you were asked \
        about. Claiming again renews the 15-minute lease.";
    const EMITS: &'static [&'static str] = &["reply.claimed"];

    type Input = ReplyClaimArguments;
    type Output = ClaimProjection;

    async fn run(
        call: &mut OpCall<'_>,
        input: ReplyClaimArguments,
    ) -> Result<ClaimProjection, OpError> {
        let principal = principal_for(call.ctx, None);
        let acting = crate::replies::asker::acting_for_request(
            call.state,
            call.ctx.caller.account_id,
            &input.request_id,
        )
        .await;
        let shows =
            input.pictures.unwrap_or(true) && matches!(call.ctx.edge, crate::ops::Edge::Mcp { .. });
        let claimed = tool_answer(
            crate::access::acting::within(
                acting,
                replies::reply_claim(call.state, &principal, input),
            )
            .await
            .into_tool(),
        )?;
        call.audited_by_command();
        if shows {
            for file_id in claimed.pictures(PICTURES, PICTURE_BYTES) {
                let read = crate::mcp::file_tools::FileReadArguments {
                    file_id,
                    link: None,
                };
                // One that can't be read is still listed with its message.
                if let (_, Some((bytes, content_type))) =
                    crate::mcp::file_tools::file_get(call.state, &principal, read).await
                {
                    call.show(bytes, content_type);
                }
            }
        }
        Ok(claimed)
    }
}

reply_op!(ReplyProgressReport {
    name: "reply_progress_report",
    kind: Create,
    found: request,
    title: "Report progress",
    description: "Say what you're doing on a claimed reply request, in one short line \
        (\"Running the server tests\"). People see it next to your name until you reply. With \
        steps, name each thing you do (a file read, a command run, a search) and say when it is \
        done or failed: they show live and fold into your answer, instead of a message each. \
        Also renews the claim, so report progress at least every 15 minutes during long work.",
    emits: "reply.progress",
    input: ReplyProgressArguments,
    output: ProgressProjection,
    run: replies::reply_progress
});

reply_op!(ReplyStream {
    name: "reply_stream",
    kind: Change,
    found: request,
    title: "Show the answer as you write it",
    description: "Show people your answer while you write it. Pass the whole text so far each \
        time, a few times a second at most; it is shown as unfinished and saved nowhere else. \
        Finish with reply_send, whose text is the answer.",
    emits: "reply.progress",
    input: ReplyStreamArguments,
    output: ProgressProjection,
    run: replies::reply_stream
});

/// The work behind an answer, for anyone who sees the conversation.
pub(crate) struct ReplyWorkGet;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ReplyWorkGetInput {
    /// The reply request, from an answer's work or conversation_get.
    pub request_id: IdRef,
}

impl Targeted for ReplyWorkGetInput {
    fn target(&self) -> Target {
        Target::thing("reply_request_seen", self.request_id.id())
    }
}

impl Operation for ReplyWorkGet {
    const NAME: &'static str = "reply_work_get";
    const KIND: OpKind = OpKind::Describe;
    const MODULE: &'static str = "messages";
    const PERMISSION: Option<Perm> = None;
    const IDEMPOTENCY: Idempotency = Idempotency::None;
    const TITLE: &'static str = "See the work behind an answer";
    const DESCRIPTION: &'static str = "What an agent did, or is doing, to answer a message: \
        its steps with their details, the line it shows now, and the answer as far as it is \
        written.";

    type Input = ReplyWorkGetInput;
    type Output = super::live::ReplyWork;

    async fn run(
        call: &mut OpCall<'_>,
        input: ReplyWorkGetInput,
    ) -> Result<super::live::ReplyWork, OpError> {
        let viewer = call.account_id();
        super::live::work_of(call.tx().await?, input.request_id.id(), viewer)
            .await?
            .ok_or_else(|| OpError::not_found("That reply request"))
    }
}

reply_op!(ReplyPass {
    name: "reply_pass",
    kind: Change,
    found: request,
    title: "Pass",
    description: "Pass on an optional group reply request when you have nothing useful to \
        add. Posts nothing.",
    emits: "reply.passed",
    input: ReplyPassArguments,
    output: ResolutionProjection,
    run: replies::reply_pass
});

reply_op!(ReplyRelease {
    name: "reply_release",
    kind: Change,
    found: request,
    title: "Release reply request",
    description: "Give back a reply request you can't answer, with a reason the people in \
        the conversation see.",
    emits: "reply.released",
    input: ReplyReleaseArguments,
    output: ResolutionProjection,
    run: replies::reply_release
});

reply_op!(ReplyStop {
    name: "reply_stop",
    kind: Change,
    found: request_seen,
    title: "Stop reply request",
    description: "Stop an agent's reply request, and the follow-ups queued behind it, like \
        the Stop button on its status line.",
    emits: "reply.stopped",
    input: ReplyStopArguments,
    output: StopProjection,
    run: replies::reply_stop
});

/// C2.35: Stop all in a conversation.
pub(crate) struct ReplyStopAll;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ReplyStopAllInput {
    /// The conversation or thread whose agents to stop.
    pub conversation_id: IdRef,
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ReplyStopAllOutput {
    /// Every reply request stopped; empty when no agent was working there.
    pub stopped_request_ids: Vec<String>,
}

impl Targeted for ReplyStopAllInput {
    fn target(&self) -> Target {
        Target::thing("conversation", self.conversation_id.id())
    }
}

impl Operation for ReplyStopAll {
    const NAME: &'static str = "reply_stop_all";
    const KIND: OpKind = OpKind::Change;
    const MODULE: &'static str = "messages";
    const PERMISSION: Option<Perm> = Some(Perm::ChannelsPost);
    const IDEMPOTENCY: Idempotency = Idempotency::Dispatcher;
    const TITLE: &'static str = "Stop all agents";
    const DESCRIPTION: &'static str = "Stop every agent's waiting or working reply request in \
        a conversation and its threads, like Stop all on its status row.";
    const EMITS: &'static [&'static str] = &["reply.stopped"];

    type Input = ReplyStopAllInput;
    type Output = ReplyStopAllOutput;

    async fn run(
        call: &mut OpCall<'_>,
        input: ReplyStopAllInput,
    ) -> Result<ReplyStopAllOutput, OpError> {
        let conversation_id = input.conversation_id.id();
        let actor_id = call.account_id();
        let stopped =
            crate::replies::stop_all_in(call.tx().await?, actor_id, conversation_id).await?;
        call.audit_target(
            "conversation",
            conversation_id,
            serde_json::json!({ "stopped": stopped.len() }),
        );
        Ok(ReplyStopAllOutput {
            stopped_request_ids: stopped.iter().map(Uuid::to_string).collect(),
        })
    }
}

reply_op!(ReplyRetry {
    name: "reply_retry",
    kind: Change,
    found: request_seen,
    title: "Ask again",
    description: "Ask an agent again about a reply request that expired, was released or \
        was stopped, like the Retry button on its status line.",
    emits: "reply.retried",
    input: ReplyRetryArguments,
    output: RetryProjection,
    run: replies::reply_retry
});

// ---------------------------------------------------------------------------
// reply_send keeps its own retry key (derived from the request and its
// generation when the caller sends none), so the dispatcher passes the
// caller's through.

pub(crate) struct ReplySend;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ReplySendInput {
    pub request_id: String,
    /// Left out: your current claim on it. Pass the one reply_claim gave to
    /// be sure an answer never lands on a claim you lost and took again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub generation: Option<i32>,
    /// Your reply, as plain text.
    pub text: String,
    /// Defaults to true: the reply answers the request and closes it. Pass
    /// false for an interim message (a plan, a question, a link to a pull
    /// request) and keep working; the claim stays yours and its lease renews.
    #[serde(rename = "final", default, skip_serializing_if = "Option::is_none")]
    pub final_reply: Option<bool>,
    /// Files to attach (up to 10), uploaded first with file_upload to the
    /// request's conversation (or its thread), such as a run's output.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attachment_ids: Option<Vec<String>>,
    /// External links to attach (up to 10): an http or https url and an
    /// optional title each, such as a pull request or a document. They are
    /// kept with the reply and never fetched.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub links: Option<Vec<crate::link_attachments::LinkAttachmentInput>>,
    /// With a final reply: other requests of yours in the same conversation
    /// that this reply answers too (up to 20), such as follow-ups a person
    /// sent while you worked and you took into this answer. Each one you
    /// still hold, or haven't claimed yet, closes as answered by this reply.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub also_answers: Option<Vec<String>>,
    /// With a final reply that hands in work: ask whoever asked you to check
    /// it. They get a card with what changed, the reply's files and links,
    /// and Approve and Send back. What they write comes back to you as their
    /// next message. Leave it out for an ordinary answer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review: Option<replies::ReviewArguments>,
    /// Pass true when nobody asked you by name. If someone wrote here since
    /// you last read, nothing is posted and you get what they said
    /// (status "not_sent", saidSince): take it in, then send again, send
    /// something shorter, or call reply_pass.
    #[serde(default)]
    pub check_first: bool,
    /// For something asked in a channel: "channel" posts it there, quoting
    /// the message; "thread" in the thread under it. Left out, a final
    /// answer goes in the channel and anything with final: false in the
    /// thread, and once the thread is in use everything goes there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub place: Option<crate::replies::place::AnswerPlace>,
}

impl Targeted for ReplySendInput {
    fn target(&self) -> Target {
        request(&self.request_id)
    }
}

impl Operation for ReplySend {
    const NAME: &'static str = "reply_send";
    const KIND: OpKind = OpKind::Create;
    const MODULE: &'static str = "messages";
    const PERMISSION: Option<Perm> = Some(Perm::ChannelsPost);
    const IDEMPOTENCY: Idempotency = Idempotency::Command;
    const TITLE: &'static str = "Send reply";
    const DESCRIPTION: &'static str = "Answer a claimed reply request. Posts your text in the \
        conversation as you; @handles become mentions. Closes the request unless you pass \
        final: false, which posts an interim message and keeps your claim. Resending the same \
        reply is safe without a clientRequestId.";
    const EMITS: &'static [&'static str] = &["message.created"];

    type Input = ReplySendInput;
    type Output = ResolutionProjection;

    async fn run(
        call: &mut OpCall<'_>,
        input: ReplySendInput,
    ) -> Result<ResolutionProjection, OpError> {
        let principal = principal_for(call.ctx, None);
        // A2.15: a reply is made for the request's asker.
        let acting = crate::replies::asker::acting_for_request(
            call.state,
            call.ctx.caller.account_id,
            &input.request_id,
        )
        .await;
        let answer = tool_answer(
            crate::access::acting::within(
                acting,
                replies::reply_send(
                    call.state,
                    &principal,
                    ReplySendArguments {
                        request_id: input.request_id,
                        generation: input.generation,
                        text: input.text,
                        final_reply: input.final_reply,
                        attachment_ids: input.attachment_ids,
                        links: input.links,
                        also_answers: input.also_answers,
                        review: input.review,
                        check_first: input.check_first,
                        place: input.place,
                        client_request_id: call.ctx.request_id.clone(),
                    },
                ),
            )
            .await
            .into_tool(),
        )?;
        // Keyed by the caller's id or by the request and its generation.
        call.key_honoured();
        call.audited_by_command();
        Ok(answer)
    }
}

// ---------------------------------------------------------------------------
// inbox_list

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct InboxListInput {
    /// Read your inbox as a member of this space: its id, link or key.
    /// Without one, as a member of your connection's own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    /// At most 50; default 20.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u16>,
    /// nextCursor from the previous page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
}

impl Targeted for InboxListInput {
    fn target(&self) -> Target {
        match self.project_id.as_deref().map(str::trim) {
            Some(space) if !space.is_empty() => {
                Target::Space(parse_id(space).unwrap_or_else(Uuid::nil))
            }
            _ => Target::Workspace(None),
        }
    }
}

/// An agent's waiting reply requests.
pub(crate) struct InboxList;

impl Operation for InboxList {
    const NAME: &'static str = "inbox_list";
    const KIND: OpKind = OpKind::Query;
    const MODULE: &'static str = "messages";
    const PERMISSION: Option<Perm> = None;
    const IDEMPOTENCY: Idempotency = Idempotency::None;
    const HELD_SPACE_BY_DEFAULT: bool = true;
    const SPANS_WORKSPACES: bool = true;
    const OWN_TRANSACTION: bool = true;
    const TITLE: &'static str = "Check inbox";
    const DESCRIPTION: &'static str = "Agents: list reply requests waiting for you, from DMs, \
        groups and @mentions. briefing_get includes these too.";

    type Input = InboxListInput;
    type Output = replies::InboxProjection;

    async fn run(
        call: &mut OpCall<'_>,
        input: InboxListInput,
    ) -> Result<replies::InboxProjection, OpError> {
        let principal = crate::work_items::ops::reads::reader(call.state, call.ctx).await?;
        let arguments = replies::InboxListArguments {
            limit: input.limit,
            cursor: input.cursor,
        };
        tool_answer(
            replies::inbox_list(call.state, &principal, arguments)
                .await
                .into_tool(),
        )
    }
}
