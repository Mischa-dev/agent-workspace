//! The operation layer (K2): every thing the app can do, written once.
//!
//! An operation has a name (`<thing>_<verb>`), an input type, the permission
//! it needs, whether it can arrive as a proposal, and one function that does
//! the work in one transaction. The web route, the agent tool, the public
//! API endpoint, the automation action and the audit row all come from that
//! one definition (`ops::web`, `ops::mcp`, `ops::automation`), so a person
//! and an agent asking for the same thing run the same code and get the
//! same answer, with the same errors, retry safety and audit row.
//!
//! A module owns `src/<module>/ops.rs` with its operation structs and a
//! `register_ops(&mut Registry)`; `registry::registry()` collects them. The
//! `add-operation` skill walks through adding one.
//!
//! The pieces:
//! - `Operation` (this file): the trait an operation implements.
//! - `context`: who is calling (`Caller`), through which edge (`Edge`), and
//!   what `run` sees (`OpContext`, `OpCall`).
//! - `target`: what an input acts on, and where that lives.
//! - `error` and `envelope`: one error list and one result shape for every
//!   edge.
//! - `dispatch`: the pipeline every call goes through. It asks the access
//!   module (`access::check`) whether the caller may run the operation
//!   where it lands; an operation that needs one more permission than its
//!   own asks the same way (`also_needs`).
//! - `registry`: the list of operations, built once.
//! - `long`: long calls answered `started` and finished by a job (K2.21).
//! - `web` and `mcp`: the generated edges (the v2 route for the web app and
//!   scripts, and the agent tools).
//! - `codegen`: the web app's types and client, the catalogue and the v2
//!   OpenAPI document, generated from the registry and checked for drift.

use std::future::Future;

use rmcp::schemars::JsonSchema;
use serde::{Serialize, de::DeserializeOwned};

pub mod codegen;
pub mod context;
pub mod conventions;
pub(crate) mod decode_words;
pub mod dispatch;
pub mod envelope;
pub mod error;
pub mod long;
pub mod mcp;
pub mod refs;
pub mod registry;
pub mod retired;
pub mod target;
pub mod web;
pub mod wrapped;

pub use context::{Caller, Edge, OpCall, OpContext};
pub use dispatch::{Answer, DispatchRequest, Unkeyed, also_needs, dispatch, may_run};
pub use envelope::Envelope;
pub use error::{ConflictReason, DenyReason, OpError, RetryCategory};
pub use registry::{OpEntry, OpMeta, Registry, registry};
pub use target::{Located, Target, Targeted};

/// The permission an operation needs: K1's catalogue key. Until K1.2 lands
/// this is today's `policy::Permission`; K1.2 changes the alias.
pub type Perm = crate::policy::Permission;

/// The five kinds of operation (END-STATE section 5). Agents learn a new
/// module from an old one by them; the verbs each kind may use are in
/// `conventions`.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum OpKind {
    /// One thing, with what it links to.
    Describe,
    /// Many things, paged.
    Query,
    /// A new thing.
    Create,
    /// An existing thing changes.
    Change,
    /// Something to accept (a draft, an analysis); never changes the thing.
    Suggest,
}

impl OpKind {
    pub const fn key(self) -> &'static str {
        match self {
            Self::Describe => "describe",
            Self::Query => "query",
            Self::Create => "create",
            Self::Change => "change",
            Self::Suggest => "suggest",
        }
    }

    /// Whether operations of this kind change anything.
    pub const fn writes(self) -> bool {
        matches!(self, Self::Create | Self::Change | Self::Suggest)
    }
}

/// Who makes a retried write safe.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Idempotency {
    /// The dispatcher reserves the request id in its transaction before
    /// `run`, and replays the stored envelope on a retry.
    Dispatcher,
    /// The wrapped command reserves it itself (message send); the dispatcher
    /// passes `ctx.request_id` through and never reserves twice.
    Command,
    /// Reads.
    None,
}

/// Where a describe operation's thing reads as an MCP resource (K2.20).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ResourceAddress {
    /// Under the server's scheme, naming the one input field in braces:
    /// `pages/{pageId}`.
    pub path: &'static str,
    pub mime_type: &'static str,
    /// Where the value keeps the text served (a JSON pointer); without one
    /// the whole value is served as JSON.
    pub text_at: Option<&'static str>,
}

/// One operation. A unit struct implements it; `registry::entry::<O>()`
/// erases it into the registry.
pub trait Operation: Send + Sync + 'static {
    /// `<thing>_<verb>`, such as `decision_record`.
    const NAME: &'static str;
    const KIND: OpKind;
    /// The module it belongs to (a manifest id), which must be on where the
    /// call acts.
    const MODULE: &'static str;
    /// The permission it needs where it acts; `None` means anyone who can
    /// see the target.
    const PERMISSION: Option<Perm>;
    /// A permission the caller holds somewhere if the operation is theirs
    /// to use at all, for one whose command says where it is needed (it
    /// acts across the caller's spaces, or in none). A caller who holds it
    /// nowhere isn't offered the operation; the command checks where it
    /// acts.
    const NEEDS_SOMEWHERE: Option<Perm> = None;
    /// May arrive as a proposal (C1) when access says "suggest only".
    const PROPOSABLE: bool = false;
    const IDEMPOTENCY: Idempotency;
    /// Fields of the value shown once (a new secret): kept out of the stored
    /// answer a retry replays, which says null for them instead.
    const SHOWN_ONCE: &'static [&'static str] = &[];
    /// May run as a job (MCP Tasks extension, K2.21): an MCP call whose
    /// input `runs_long` is answered `started` and finished by a job.
    const LONG: bool = false;
    /// Accepts `preview: true`: runs and rolls back.
    const PREVIEW: bool = false;
    /// A call that names no space acts in the space a space-held
    /// credential is held to, and is authorized there (not against the
    /// workspace).
    const HELD_SPACE_BY_DEFAULT: bool = false;
    /// A read that, naming no workspace for a caller who reaches several,
    /// lists across all of them (each filtered by the caller's access
    /// there) instead of asking which. Only reads may span.
    const SPANS_WORKSPACES: bool = false;
    /// A call that names no workspace, from a caller who reaches several,
    /// acts in the one its credential was made in (as the hand-written tool
    /// it replaced did), when it was made in one of them.
    const HOME_WORKSPACE_BY_DEFAULT: bool = false;
    /// Reads as an MCP resource at this address (a describe operation
    /// whose input is one id).
    const RESOURCE: Option<ResourceAddress> = None;
    /// Removes or overwrites something a person would miss.
    const DESTRUCTIVE: bool = false;
    /// Offered as an automation action. Writes are by default.
    const AUTOMATION: bool = Self::KIND.writes();
    /// The largest request body the HTTP edge takes for it.
    const MAX_BODY_BYTES: usize = 1024 * 1024;
    /// "Record a decision".
    const TITLE: &'static str;
    /// For agents and docs. Vendor-free and kind-free (K2.1).
    const DESCRIPTION: &'static str;
    /// Event kinds a write emits (K3), for triggers and docs.
    const EMITS: &'static [&'static str] = &[];
    /// Reads or writes the caller's other workspaces too (an account's own
    /// standing across them, such as joining another one): its
    /// transaction's scope is every workspace the caller belongs to, not
    /// only the one it is called in.
    const ACROSS_WORKSPACES: bool = false;
    /// Its `run` keeps its own transactions (a wrapped tool command): the
    /// dispatcher reserves its request id, and keeps the answer, in short
    /// transactions of their own around it rather than one held across it.
    const OWN_TRANSACTION: bool = false;
    /// It removes the thing its input names as its target, for good: a
    /// retry can't find the thing, so the dispatcher gives it the first
    /// call's kept answer instead of "not found" (`answered_before`). Only
    /// where a finished call means the thing is gone: not an archive or a
    /// move to the trash, which leave something to find or to restore.
    const REMOVES_TARGET: bool = false;
    /// The kind of thing the workspace's guards see it change, when its
    /// target is wider than what it writes (a bulk record write aimed at
    /// its space is still a change to records).
    const GUARD_KIND: Option<&'static str> = None;
    /// A change to something no role may read, such as a private note. Only
    /// whoever makes the call is to know of it or to have written it, so:
    /// the workspace's guards don't see it (an admin sets them, and a review
    /// shows its reviewers the call's words), it leaves no row in the audit
    /// log (admins read that, and an export carries it), and no button or
    /// rule may run it (someone else wrote those).
    const PRIVATE: bool = false;
    /// Arguments its input type has that this operation doesn't take (a
    /// create and an update sharing one argument list, AWD-228 2.11): left
    /// out of its schema and refused when sent.
    const LEFT_OUT: &'static [&'static str] = &[];
    /// Arguments its input type leaves optional that this operation needs:
    /// marked required in its schema.
    const REQUIRES: &'static [&'static str] = &[];

    type Input: DeserializeOwned + Serialize + JsonSchema + Targeted + Send + 'static;
    type Output: Serialize + JsonSchema + Send + 'static;

    /// Whether this call runs as a job (only for `LONG` operations): a big
    /// batch, say, where a small one answers at once. Never a preview.
    fn runs_long(_input: &Self::Input) -> bool {
        Self::LONG
    }

    /// Turns what the input names by something other than its id (a link,
    /// say) into the id, before the call is located and checked, so a
    /// reference by link is checked exactly as one by id. `workspace` is
    /// the one the call named, if any. Leaves anything it can't find (or
    /// the caller can't see) as written, which then isn't found.
    fn resolve_refs(
        _state: &crate::AppState,
        _caller: &Caller,
        _workspace: Option<uuid::Uuid>,
        _input: &mut serde_json::Value,
    ) -> impl Future<Output = Result<(), OpError>> + Send {
        async { Ok(()) }
    }

    /// Does the work. Writes run inside the dispatcher's transaction
    /// (`call.tx()`); the dispatcher commits after the audit row.
    fn run(
        call: &mut OpCall<'_>,
        input: Self::Input,
    ) -> impl Future<Output = Result<Self::Output, OpError>> + Send;
}
