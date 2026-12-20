//! The permission catalogue (K1 §3.3, K1.9): every permission a role can
//! hold, its module, where it applies, its built-in defaults, and its shape.
//!
//! Every entry is either a **level on a kind of thing** (`see` < `comment` <
//! `suggest` < `edit_own` < `edit` < `manage`; holding a level implies every
//! lower level on the same kind) or a **named capability** (a verb that is not
//! a level, such as `projects.create`). Stored keys keep their meaning
//! forever. The server's `policy` and `access::catalogue` re-export all of
//! this for the code that reads it from there. The SQL side is `permission_catalogue`, kept equal to this list
//! by `roles_and_access::catalogue_matches_sql_and_role_allows_holds_to_the_role`.

use crate::roles::MembershipRole;

/// The levels on a kind of thing, lowest first.
#[cfg_attr(kani, derive(kani::Arbitrary))]
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum Level {
    See,
    Comment,
    Suggest,
    EditOwn,
    Edit,
    Manage,
}

impl Level {
    pub const fn key(self) -> &'static str {
        match self {
            Self::See => "see",
            Self::Comment => "comment",
            Self::Suggest => "suggest",
            Self::EditOwn => "edit_own",
            Self::Edit => "edit",
            Self::Manage => "manage",
        }
    }
}

/// What a role lets its holders do, in the words people use. Each action
/// needs exactly one (`Action::permission`); a role holds a set of them.
///
/// Adding one: give it a line in `PERMISSIONS` with its default for every
/// built-in role (anything a role isn't given is denied), map the actions
/// that need it, and add its key to the web app's list
/// (`apps/web/src/settings/workspace/roles.ts`). Custom roles made before it
/// don't hold it until an admin gives it to them.
#[cfg_attr(kani, derive(kani::Arbitrary))]
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum Permission {
    ProjectsView,
    ProjectsCreate,
    ProjectsManage,
    TasksView,
    TasksCreate,
    TasksEdit,
    TasksDelete,
    TasksWorkflow,
    ChannelsPost,
    ChannelsCreate,
    ChannelsModerate,
    PagesEdit,
    WhiteboardsEdit,
    CollectionsEdit,
    CollectionsBuild,
    SheetsEdit,
    RunsLaunch,
    RunsApprove,
    RunsInterrupt,
    RunsAccounts,
    RunsReport,
    RequestsRaise,
    RequestsAnswer,
    CodeView,
    CodePublish,
    CodeManage,
    AgentsManage,
    AgentsManageAny,
    HostsManage,
    MembersView,
    DirectoryView,
    MembersInvite,
    MembersManage,
    RolesManage,
    SettingsManage,
    // K1.9: the levels and capabilities of K1 §3.3. Appended, so stored
    // bits and orderings of the keys above never move.
    SpacesBrowse,
    TasksComment,
    TasksSuggest,
    TasksEditOwn,
    ViewsShare,
    DashboardsView,
    DashboardsEdit,
    ConversationsSee,
    ConversationsMembers,
    DirectStart,
    RepliesSteer,
    PagesSee,
    PagesComment,
    PagesSuggest,
    PagesEditOwn,
    WhiteboardsComment,
    WhiteboardsSuggest,
    WhiteboardsEditOwn,
    CollectionsComment,
    CollectionsSuggest,
    DataConnect,
    DataShare,
    SheetsComment,
    SheetsSuggest,
    SheetsEditOwn,
    RunsEnvironments,
    RequestsAnswerSensitive,
    AgentsCreate,
    WebhooksManage,
    AutomationsManage,
    // M1.6: building built modules and switching them.
    ModulesBuild,
    ModulesManage,
    // H1.24: deleting the whole workspace.
    WorkspaceDelete,
    // K1.19: reading the workspace's audit log.
    SettingsAudit,
    // K1.27: groups, and chat's keys of K1 §3.3.
    MembersGroups,
    ChannelsBrowse,
    ChannelsCreatePrivate,
    ChannelsMentionEveryone,
    // H1.9: exporting the whole workspace as one archive.
    WorkspaceExport,
    // AWD-340: artifacts.
    ArtifactsEdit,
    ArtifactsUse,
    ArtifactsResponses,
    ArtifactsPublish,
}

/// Where a permission is checked: in a project (by the role someone has
/// there), in the workspace (by their workspace role), or both.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PermissionScope {
    Project,
    Workspace,
    Both,
}

impl PermissionScope {
    pub const fn key(self) -> &'static str {
        match self {
            Self::Project => "project",
            Self::Workspace => "workspace",
            Self::Both => "both",
        }
    }
}

/// One permission as the Roles page and agents read it.
#[derive(Clone, Copy, Debug)]
pub struct PermissionInfo {
    pub permission: Permission,
    /// Stable key, stored in custom roles: `tasks.edit`. The module whose
    /// manifest lists it owns it, and the Roles page groups it there (M1.3o).
    pub key: &'static str,
    pub label: &'static str,
    /// A short "what this means".
    pub meaning: &'static str,
    pub scope: PermissionScope,
    /// Whether owner, admin, member and viewer hold it, in that order.
    pub built_in: [bool; 4],
    /// The kind of thing and the level on it, for a level; `None` for a
    /// capability.
    pub level: Option<(&'static str, Level)>,
    /// Every role holds it: without it a role could see nothing at all.
    pub required: bool,
}

const fn permission(
    permission: Permission,
    key: &'static str,
    label: &'static str,
    meaning: &'static str,
    scope: PermissionScope,
    built_in: [bool; 4],
) -> PermissionInfo {
    PermissionInfo {
        permission,
        key,
        label,
        meaning,
        scope,
        built_in,
        level: None,
        required: false,
    }
}

/// A level on a kind of thing.
const fn on(kind: &'static str, level: Level, info: PermissionInfo) -> PermissionInfo {
    PermissionInfo {
        level: Some((kind, level)),
        ..info
    }
}

const fn required(info: PermissionInfo) -> PermissionInfo {
    PermissionInfo {
        required: true,
        ..info
    }
}

const ALL_ROLES: [bool; 4] = [true, true, true, true];
const WORKERS: [bool; 4] = [true, true, true, false];
const MANAGERS: [bool; 4] = [true, true, false, false];
const OWNERS: [bool; 4] = [true, false, false, false];

/// Every permission, in the order the Roles page shows them.
pub const PERMISSIONS: [PermissionInfo; 78] = [
    on(
        "space",
        Level::See,
        required(permission(
            Permission::ProjectsView,
            "projects.view",
            "Open projects they're in",
            "See a project, its channels, tasks and pages, and get its updates.",
            PermissionScope::Project,
            ALL_ROLES,
        )),
    ),
    permission(
        Permission::ProjectsCreate,
        "projects.create",
        "Create projects",
        "Start new projects in the workspace.",
        PermissionScope::Workspace,
        MANAGERS,
    ),
    on(
        "space",
        Level::Manage,
        permission(
            Permission::ProjectsManage,
            "projects.manage",
            "Change and archive projects",
            "Rename a project, change its details, archive it or bring it back.",
            PermissionScope::Project,
            MANAGERS,
        ),
    ),
    permission(
        Permission::SpacesBrowse,
        "spaces.browse",
        "Browse open projects",
        "Find and open projects that are open to the whole workspace without being in them. Guests don't.",
        PermissionScope::Workspace,
        ALL_ROLES,
    ),
    on(
        "task",
        Level::See,
        permission(
            Permission::TasksView,
            "tasks.view",
            "See tasks",
            "Read tasks, the board, milestones and views.",
            PermissionScope::Project,
            ALL_ROLES,
        ),
    ),
    on(
        "task",
        Level::Comment,
        permission(
            Permission::TasksComment,
            "tasks.comment",
            "Comment on tasks",
            "Write comments on tasks.",
            PermissionScope::Project,
            WORKERS,
        ),
    ),
    on(
        "task",
        Level::Suggest,
        permission(
            Permission::TasksSuggest,
            "tasks.suggest",
            "Suggest task changes",
            "Propose changes to tasks for someone who edits them to accept.",
            PermissionScope::Project,
            WORKERS,
        ),
    ),
    on(
        "task",
        Level::EditOwn,
        permission(
            Permission::TasksEditOwn,
            "tasks.edit_own",
            "Edit their own tasks",
            "Change tasks they created.",
            PermissionScope::Project,
            WORKERS,
        ),
    ),
    permission(
        Permission::TasksCreate,
        "tasks.create",
        "Create tasks",
        "Add tasks, import plans and use templates.",
        PermissionScope::Project,
        WORKERS,
    ),
    on(
        "task",
        Level::Edit,
        permission(
            Permission::TasksEdit,
            "tasks.edit",
            "Edit tasks",
            "Change tasks: status, fields, comments, labels and dependencies.",
            PermissionScope::Project,
            WORKERS,
        ),
    ),
    permission(
        Permission::TasksDelete,
        "tasks.delete",
        "Archive tasks",
        "Archive tasks, or bring archived ones back.",
        PermissionScope::Project,
        WORKERS,
    ),
    permission(
        Permission::TasksWorkflow,
        "tasks.workflow",
        "Change the workflow",
        "Add, rename and reorder the statuses tasks move through, and the fields every task has.",
        PermissionScope::Project,
        MANAGERS,
    ),
    permission(
        Permission::ViewsShare,
        "views.share",
        "Share views",
        "Save views of tasks and records for everyone in the project.",
        PermissionScope::Project,
        WORKERS,
    ),
    on(
        "dashboard",
        Level::See,
        permission(
            Permission::DashboardsView,
            "dashboards.view",
            "See dashboards",
            "Read the project's dashboards.",
            PermissionScope::Project,
            ALL_ROLES,
        ),
    ),
    on(
        "dashboard",
        Level::Edit,
        permission(
            Permission::DashboardsEdit,
            "dashboards.edit",
            "Edit dashboards",
            "Build and change the project's dashboards.",
            PermissionScope::Project,
            WORKERS,
        ),
    ),
    on(
        "conversation",
        Level::Comment,
        permission(
            Permission::ChannelsPost,
            "channels.post",
            "Post messages",
            "Write in channels and threads, and mention people and agents.",
            PermissionScope::Project,
            WORKERS,
        ),
    ),
    permission(
        Permission::ChannelsCreate,
        "channels.create",
        "Create channels",
        "Start channels, and archive or restore them.",
        PermissionScope::Project,
        WORKERS,
    ),
    permission(
        Permission::ChannelsCreatePrivate,
        "channels.create_private",
        "Create private channels",
        "Start channels only their members can find and read.",
        PermissionScope::Project,
        WORKERS,
    ),
    permission(
        Permission::ChannelsBrowse,
        "channels.browse",
        "Browse channels",
        "List the open channels of a project they haven't joined.",
        PermissionScope::Project,
        WORKERS,
    ),
    permission(
        Permission::ChannelsModerate,
        "channels.moderate",
        "Moderate",
        "Remove anyone's messages and comments.",
        PermissionScope::Project,
        MANAGERS,
    ),
    permission(
        Permission::ChannelsMentionEveryone,
        "channels.mention_everyone",
        "Notify everyone",
        "Reach everyone in a large conversation with @everyone or @here.",
        PermissionScope::Project,
        MANAGERS,
    ),
    on(
        "conversation",
        Level::See,
        required(permission(
            Permission::ConversationsSee,
            "conversations.see",
            "Read conversations they can reach",
            "Read the channels and threads of projects they are in.",
            PermissionScope::Project,
            ALL_ROLES,
        )),
    ),
    permission(
        Permission::ConversationsMembers,
        "conversations.members",
        "Change conversation members",
        "Add and remove people and agents in groups and private channels.",
        PermissionScope::Project,
        WORKERS,
    ),
    permission(
        Permission::DirectStart,
        "direct.start",
        "Start direct messages",
        "Start a direct message or group with someone they share the workspace with.",
        PermissionScope::Workspace,
        WORKERS,
    ),
    permission(
        Permission::RepliesSteer,
        "replies.steer",
        "Steer replies",
        "Stop or retry the reply an agent is writing in a conversation.",
        PermissionScope::Project,
        WORKERS,
    ),
    on(
        "page",
        Level::Edit,
        permission(
            Permission::PagesEdit,
            "pages.edit",
            "Edit pages and decisions",
            "Write pages and skills, and record decisions.",
            PermissionScope::Project,
            WORKERS,
        ),
    ),
    on(
        "page",
        Level::See,
        required(permission(
            Permission::PagesSee,
            "pages.see",
            "Read pages",
            "Read pages, skills and decisions.",
            PermissionScope::Project,
            ALL_ROLES,
        )),
    ),
    on(
        "page",
        Level::Comment,
        permission(
            Permission::PagesComment,
            "pages.comment",
            "Comment on pages",
            "Write comments on pages.",
            PermissionScope::Project,
            WORKERS,
        ),
    ),
    on(
        "page",
        Level::Suggest,
        permission(
            Permission::PagesSuggest,
            "pages.suggest",
            "Suggest page changes",
            "Propose changes to pages for someone who edits them to accept.",
            PermissionScope::Project,
            WORKERS,
        ),
    ),
    on(
        "page",
        Level::EditOwn,
        permission(
            Permission::PagesEditOwn,
            "pages.edit_own",
            "Edit their own pages",
            "Change pages they created.",
            PermissionScope::Project,
            WORKERS,
        ),
    ),
    on(
        "whiteboard",
        Level::Edit,
        permission(
            Permission::WhiteboardsEdit,
            "whiteboards.edit",
            "Draw on whiteboards",
            "Change a project's whiteboards. Anyone in the project can still look at them.",
            PermissionScope::Project,
            WORKERS,
        ),
    ),
    on(
        "whiteboard",
        Level::Comment,
        permission(
            Permission::WhiteboardsComment,
            "whiteboards.comment",
            "Comment on whiteboards",
            "Write comments on whiteboards.",
            PermissionScope::Project,
            WORKERS,
        ),
    ),
    on(
        "whiteboard",
        Level::Suggest,
        permission(
            Permission::WhiteboardsSuggest,
            "whiteboards.suggest",
            "Suggest whiteboard changes",
            "Propose changes to whiteboards for someone who edits them to accept.",
            PermissionScope::Project,
            WORKERS,
        ),
    ),
    on(
        "whiteboard",
        Level::EditOwn,
        permission(
            Permission::WhiteboardsEditOwn,
            "whiteboards.edit_own",
            "Draw on their own whiteboards",
            "Change whiteboards they created.",
            PermissionScope::Project,
            WORKERS,
        ),
    ),
    on(
        "record",
        Level::Edit,
        permission(
            Permission::CollectionsEdit,
            "collections.edit",
            "Edit records",
            "Add, change, archive and restore records in a project's collections. Anyone in the project can still read them.",
            PermissionScope::Project,
            WORKERS,
        ),
    ),
    on(
        "collection",
        Level::Manage,
        permission(
            Permission::CollectionsBuild,
            "collections.build",
            "Build collections",
            "Create collections and change their fields and views.",
            PermissionScope::Project,
            WORKERS,
        ),
    ),
    on(
        "record",
        Level::Comment,
        permission(
            Permission::CollectionsComment,
            "collections.comment",
            "Comment on records",
            "Write comments on records.",
            PermissionScope::Project,
            WORKERS,
        ),
    ),
    on(
        "record",
        Level::Suggest,
        permission(
            Permission::CollectionsSuggest,
            "collections.suggest",
            "Suggest record changes",
            "Propose changes to records for someone who edits them to accept.",
            PermissionScope::Project,
            WORKERS,
        ),
    ),
    permission(
        Permission::DataConnect,
        "data.connect",
        "Connect outside data",
        "Connect a collection to data kept somewhere else.",
        PermissionScope::Project,
        MANAGERS,
    ),
    permission(
        Permission::DataShare,
        "data.share",
        "Share data outside",
        "Share a collection with people or services outside the workspace.",
        PermissionScope::Project,
        MANAGERS,
    ),
    on(
        "sheet",
        Level::Edit,
        permission(
            Permission::SheetsEdit,
            "sheets.edit",
            "Edit sheets",
            "Create sheets and change their cells and tabs. Anyone in the project can still read them.",
            PermissionScope::Project,
            WORKERS,
        ),
    ),
    on(
        "sheet",
        Level::Comment,
        permission(
            Permission::SheetsComment,
            "sheets.comment",
            "Comment on sheets",
            "Write comments on sheets and their cells.",
            PermissionScope::Project,
            WORKERS,
        ),
    ),
    on(
        "sheet",
        Level::Suggest,
        permission(
            Permission::SheetsSuggest,
            "sheets.suggest",
            "Suggest sheet changes",
            "Propose changes to sheets for someone who edits them to accept.",
            PermissionScope::Project,
            WORKERS,
        ),
    ),
    on(
        "sheet",
        Level::EditOwn,
        permission(
            Permission::SheetsEditOwn,
            "sheets.edit_own",
            "Edit their own sheets",
            "Change sheets they created.",
            PermissionScope::Project,
            WORKERS,
        ),
    ),
    permission(
        Permission::RunsLaunch,
        "runs.launch",
        "Launch runs",
        "Start agents working on tasks.",
        PermissionScope::Project,
        WORKERS,
    ),
    permission(
        Permission::RunsApprove,
        "runs.approve",
        "Answer approvals",
        "Approve or turn down what a run asks to do.",
        PermissionScope::Project,
        WORKERS,
    ),
    permission(
        Permission::RunsInterrupt,
        "runs.interrupt",
        "Stop runs",
        "Interrupt or cancel a run that's working.",
        PermissionScope::Project,
        WORKERS,
    ),
    permission(
        Permission::RunsAccounts,
        "runs.accounts",
        "Use run accounts",
        "Set up and use their own accounts and environments for runs.",
        PermissionScope::Project,
        WORKERS,
    ),
    permission(
        Permission::RunsEnvironments,
        "runs.environments",
        "Manage environments",
        "Set up and change the environments runs work in.",
        PermissionScope::Project,
        MANAGERS,
    ),
    // A1: every account reports its own work the same way, person or agent.
    permission(
        Permission::RunsReport,
        "runs.report",
        "Report their own runs",
        "Open runs for their own work and report its steps, usage and results.",
        PermissionScope::Project,
        ALL_ROLES,
    ),
    permission(
        Permission::RequestsRaise,
        "requests.raise",
        "Raise requests",
        "Ask someone for an approval or an answer from a run.",
        PermissionScope::Project,
        ALL_ROLES,
    ),
    permission(
        Permission::RequestsAnswer,
        "requests.answer",
        "Answer requests",
        "Answer the questions and proposals people and agents raise.",
        PermissionScope::Project,
        ALL_ROLES,
    ),
    permission(
        Permission::RequestsAnswerSensitive,
        "requests.answer_sensitive",
        "Answer sensitive requests",
        "Answer approvals and questions marked sensitive.",
        PermissionScope::Project,
        WORKERS,
    ),
    on(
        "code",
        Level::See,
        permission(
            Permission::CodeView,
            "code.view",
            "See code",
            "See repositories and pull requests.",
            PermissionScope::Project,
            ALL_ROLES,
        ),
    ),
    permission(
        Permission::CodePublish,
        "code.publish",
        "Publish changes",
        "Push a run's work and open or refresh pull requests.",
        PermissionScope::Project,
        WORKERS,
    ),
    on(
        "code",
        Level::Manage,
        permission(
            Permission::CodeManage,
            "code.manage",
            "Manage repositories",
            "Connect GitHub, add or archive repositories, and merge pull requests.",
            PermissionScope::Project,
            MANAGERS,
        ),
    ),
    on(
        "agent",
        Level::Manage,
        permission(
            Permission::AgentsManage,
            "agents.manage",
            "Manage agents",
            "Connect agents to a project and change or remove them.",
            PermissionScope::Project,
            MANAGERS,
        ),
    ),
    permission(
        Permission::AgentsCreate,
        "agents.create",
        "Add agents",
        "Add new agents to the workspace.",
        PermissionScope::Workspace,
        MANAGERS,
    ),
    // K1.4: the owner starting role only, so a workspace never loses control
    // of an agent whose named managers left.
    permission(
        Permission::AgentsManageAny,
        "agents.manage_any",
        "Manage every agent the workspace owns",
        "Manage any agent or app the workspace owns, without being named as its manager.",
        PermissionScope::Workspace,
        OWNERS,
    ),
    permission(
        Permission::HostsManage,
        "hosts.manage",
        "Manage hosts",
        "Link machines and services that run agents for the workspace, choose which agents they run, and unlink them.",
        PermissionScope::Workspace,
        MANAGERS,
    ),
    permission(
        Permission::MembersView,
        "members.view",
        "See the member list",
        "See who's in a project and their roles.",
        PermissionScope::Both,
        MANAGERS,
    ),
    // Every built-in role holds it, so the workspace's member list stays as
    // it was for them. A custom role holds it only when given it: without
    // it, that list shows its holders only themselves. Projects' member
    // lists follow "See the member list" (members.view) instead.
    permission(
        Permission::DirectoryView,
        "directory.view",
        "See the workspace member directory",
        "See who's in the workspace on its Members page. Without it, only yourself.",
        PermissionScope::Workspace,
        ALL_ROLES,
    ),
    permission(
        Permission::MembersInvite,
        "members.invite",
        "Invite people",
        "Send and revoke invitations.",
        PermissionScope::Both,
        MANAGERS,
    ),
    permission(
        Permission::MembersManage,
        "members.manage",
        "Change roles and remove people",
        "Give people roles they hold themselves, and remove or bring people back.",
        PermissionScope::Both,
        MANAGERS,
    ),
    permission(
        Permission::MembersGroups,
        "members.groups",
        "Manage groups",
        "Make, change and archive groups, and choose who is in them.",
        PermissionScope::Workspace,
        MANAGERS,
    ),
    permission(
        Permission::RolesManage,
        "roles.manage",
        "Define roles",
        "Create, change and remove the workspace's roles.",
        PermissionScope::Workspace,
        MANAGERS,
    ),
    permission(
        Permission::SettingsManage,
        "settings.manage",
        "Manage settings",
        "Change workspace and project settings, keys and layouts.",
        PermissionScope::Both,
        MANAGERS,
    ),
    permission(
        Permission::SettingsAudit,
        "settings.audit",
        "Read the audit log",
        "See the workspace's audit log: who changed what, and when.",
        PermissionScope::Workspace,
        MANAGERS,
    ),
    permission(
        Permission::WebhooksManage,
        "webhooks.manage",
        "Manage webhooks",
        "Set up, change and remove outgoing webhooks.",
        PermissionScope::Both,
        MANAGERS,
    ),
    permission(
        Permission::AutomationsManage,
        "automations.manage",
        "Manage automations",
        "See and change every automation rule, not only their own.",
        PermissionScope::Project,
        MANAGERS,
    ),
    // M1.6: built modules.
    permission(
        Permission::ModulesBuild,
        "modules.build",
        "Build modules",
        "Make and change built modules: bundles of collections, forms, automations and navigation.",
        PermissionScope::Both,
        MANAGERS,
    ),
    permission(
        Permission::ModulesManage,
        "modules.manage",
        "Manage modules",
        "Switch built modules on and off, archive and restore them.",
        PermissionScope::Both,
        MANAGERS,
    ),
    // H1.24: deleting the whole workspace, after a 14-day grace period
    // anyone holding it can cancel.
    permission(
        Permission::WorkspaceDelete,
        "workspace.delete",
        "Delete the workspace",
        "Schedule the whole workspace for deletion, or cancel that within 14 days.",
        PermissionScope::Workspace,
        OWNERS,
    ),
    // H1.9: the whole workspace as one archive, to keep or to move.
    permission(
        Permission::WorkspaceExport,
        "workspace.export",
        "Export the workspace",
        "Download the whole workspace as one archive: its spaces, conversations, tasks, pages, files and history, never secrets.",
        PermissionScope::Workspace,
        OWNERS,
    ), // AWD-340: artifacts. Reading one needs nothing beyond reading its
    // space.
    on(
        "artifact",
        Level::Edit,
        permission(
            Permission::ArtifactsEdit,
            "artifacts.edit",
            "Edit artifacts",
            "Create artifacts, save new designs of them, and keep, move or archive them. Anyone in the space can still open them.",
            PermissionScope::Project,
            WORKERS,
        ),
    ),
    permission(
        Permission::ArtifactsUse,
        "artifacts.use",
        "Take part in artifacts",
        "Send a response and vote in an artifact that asks for them.",
        PermissionScope::Project,
        WORKERS,
    ),
    permission(
        Permission::ArtifactsResponses,
        "artifacts.responses",
        "Read artifact responses",
        "Read what people sent to an artifact, and who voted for what.",
        PermissionScope::Project,
        MANAGERS,
    ),
    permission(
        Permission::ArtifactsPublish,
        "artifacts.publish",
        "Publish artifacts",
        "Publish an artifact for people outside the space, and take it back.",
        PermissionScope::Project,
        MANAGERS,
    ),
];

impl Permission {
    pub fn info(self) -> &'static PermissionInfo {
        PERMISSIONS
            .iter()
            .find(|info| info.permission == self)
            .unwrap_or(&PERMISSIONS[0])
    }

    pub fn key(self) -> &'static str {
        self.info().key
    }

    /// Whether it only lets its holder see things: a "see" level, or a
    /// capability that only reads.
    pub fn only_sees(self) -> bool {
        matches!(self.info().level, Some((_, Level::See)))
            || matches!(
                self,
                Self::MembersView | Self::DirectoryView | Self::SpacesBrowse
            )
    }

    pub fn from_key(key: &str) -> Option<Self> {
        PERMISSIONS
            .iter()
            .find(|info| info.key == key)
            .map(|info| info.permission)
    }

    const fn bit(self) -> u128 {
        1 << (self as u8)
    }
}

/// A set of permissions.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct PermissionSet(u128);

/// Any bits at all, for proofs: more than the sets the server can build,
/// which only ever hold catalogue permissions.
#[cfg(kani)]
impl kani::Arbitrary for PermissionSet {
    fn any() -> Self {
        Self(kani::any())
    }
}

impl PermissionSet {
    pub const EMPTY: Self = Self(0);

    pub fn all() -> Self {
        PERMISSIONS
            .iter()
            .fold(Self::EMPTY, |set, info| set.with(info.permission))
    }

    /// What a built-in role holds. Workers hold nothing of their own: they
    /// act only within what a run delegates.
    pub fn built_in(role: MembershipRole) -> Self {
        let index = match role {
            MembershipRole::Owner => 0,
            MembershipRole::Admin => 1,
            MembershipRole::Member => 2,
            MembershipRole::Viewer => 3,
            MembershipRole::Worker => return Self::EMPTY,
        };
        PERMISSIONS
            .iter()
            .filter(|info| info.built_in[index])
            .fold(Self::EMPTY, |set, info| set.with(info.permission))
    }

    /// The permissions that act only on the workspace as a whole (members,
    /// roles, new spaces, deleting it): never reachable from inside one
    /// space.
    pub fn workspace_only() -> Self {
        PERMISSIONS
            .iter()
            .filter(|info| matches!(info.scope, PermissionScope::Workspace))
            .fold(Self::EMPTY, |set, info| set.with(info.permission))
    }

    /// The permissions every role holds.
    pub fn required() -> Self {
        PERMISSIONS
            .iter()
            .filter(|info| info.required)
            .fold(Self::EMPTY, |set, info| set.with(info.permission))
    }

    /// Stored keys; unknown ones (from a newer or older server) are skipped.
    pub fn from_keys<S: AsRef<str>>(keys: &[S]) -> Self {
        keys.iter()
            .filter_map(|key| Permission::from_key(key.as_ref()))
            .fold(Self::EMPTY, |set, permission| set.with(permission))
    }

    #[must_use]
    pub const fn with(self, permission: Permission) -> Self {
        Self(self.0 | permission.bit())
    }

    #[must_use]
    pub const fn without(self, permission: Permission) -> Self {
        Self(self.0 & !permission.bit())
    }

    pub const fn without_all(self, other: Self) -> Self {
        Self(self.0 & !other.0)
    }

    pub const fn contains(self, permission: Permission) -> bool {
        self.0 & permission.bit() != 0
    }

    #[must_use]
    pub const fn intersect(self, other: Self) -> Self {
        Self(self.0 & other.0)
    }

    #[must_use]
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    pub const fn is_subset_of(self, other: Self) -> bool {
        self.0 & !other.0 == 0
    }

    pub fn iter(self) -> impl Iterator<Item = Permission> {
        PERMISSIONS
            .iter()
            .map(|info| info.permission)
            .filter(move |permission| self.contains(*permission))
    }

    pub fn keys(self) -> Vec<&'static str> {
        self.iter().map(Permission::key).collect()
    }

    /// The set closed under level implication (K1.9): holding a level on a
    /// kind of thing holds every lower level on the same kind.
    #[must_use]
    pub const fn implied(self) -> Self {
        let mut bits = self.0;
        let mut index = 0;
        while index < PERMISSIONS.len() {
            if self.contains(PERMISSIONS[index].permission) {
                bits |= LOWER_LEVELS[index];
            }
            index += 1;
        }
        Self(bits)
    }

    /// The set with the lower writing levels a writing level implies, but
    /// no seeing it doesn't already hold: what a delegation limit allows.
    /// A limit naming edit on tasks allows suggesting and commenting too
    /// (lesser writes on what it may already change), while a limit that
    /// leaves out seeing still writes without reading.
    #[must_use]
    pub const fn implied_writes(self) -> Self {
        Self(self.implied().0 & !(SEE_LEVELS & !self.0))
    }
}

/// For each catalogue entry, in catalogue order: the lower levels on the
/// same kind of thing, which holding it implies (none for a capability).
/// Worked out from the catalogue when the crate is compiled, so `implied`
/// is a few dozen bit operations, small enough to prove things about for
/// every set (`proofs::levels`).
const LOWER_LEVELS: [u128; PERMISSIONS.len()] = {
    let mut lower = [0; PERMISSIONS.len()];
    let mut held = 0;
    while held < PERMISSIONS.len() {
        if let Some((kind, level)) = PERMISSIONS[held].level {
            let mut other = 0;
            while other < PERMISSIONS.len() {
                if let Some((other_kind, below)) = PERMISSIONS[other].level
                    && same_text(other_kind, kind)
                    && (below as u8) < (level as u8)
                {
                    lower[held] |= PERMISSIONS[other].permission.bit();
                }
                other += 1;
            }
        }
        held += 1;
    }
    lower
};

/// Every "see" level in the catalogue.
const SEE_LEVELS: u128 = {
    let mut sees = 0;
    let mut index = 0;
    while index < PERMISSIONS.len() {
        if let Some((_, Level::See)) = PERMISSIONS[index].level {
            sees |= PERMISSIONS[index].permission.bit();
        }
        index += 1;
    }
    sees
};

/// `left == right`, where the compiler can run it.
const fn same_text(left: &str, right: &str) -> bool {
    let (left, right) = (left.as_bytes(), right.as_bytes());
    if left.len() != right.len() {
        return false;
    }
    let mut at = 0;
    while at < left.len() {
        if left[at] != right[at] {
            return false;
        }
        at += 1;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::{Level, PERMISSIONS, Permission, PermissionScope, PermissionSet};
    use crate::roles::MembershipRole;

    /// Level implication as the catalogue defines it, one entry at a time:
    /// what `implied` and its compiled table must equal.
    fn implied_by_definition(held: PermissionSet) -> PermissionSet {
        PERMISSIONS
            .iter()
            .filter(|info| held.contains(info.permission))
            .filter_map(|info| info.level)
            .fold(held, |set, (kind, level)| {
                PERMISSIONS
                    .iter()
                    .filter(|lower| {
                        lower
                            .level
                            .is_some_and(|(other, below)| other == kind && below < level)
                    })
                    .fold(set, |set, lower| set.with(lower.permission))
            })
    }

    /// `implied` is a union over what is held (proved in `proofs::levels`),
    /// so checking it for each permission alone, and for none and all,
    /// checks it for every set.
    #[test]
    fn each_permission_implies_the_lower_levels_of_its_kind_and_nothing_else() {
        assert_eq!(PermissionSet::EMPTY.implied(), PermissionSet::EMPTY);
        assert_eq!(PermissionSet::all().implied(), PermissionSet::all());
        let mut some_level_implies_another = false;
        for info in PERMISSIONS {
            let alone = PermissionSet::EMPTY.with(info.permission);
            assert_eq!(
                alone.implied(),
                implied_by_definition(alone),
                "{}",
                info.key
            );
            if info.level.is_none() {
                assert_eq!(alone.implied(), alone, "{} is a capability", info.key);
            }
            some_level_implies_another |= alone.implied() != alone;
        }
        assert!(some_level_implies_another);
        // The table holds strictly lower levels: never the entry itself.
        for (index, info) in PERMISSIONS.iter().enumerate() {
            assert_eq!(
                super::LOWER_LEVELS[index] & info.permission.bit(),
                0,
                "{}",
                info.key
            );
        }
        // The order of the levels is the order they are declared in.
        let levels = [
            Level::See,
            Level::Comment,
            Level::Suggest,
            Level::EditOwn,
            Level::Edit,
            Level::Manage,
        ];
        assert!(levels.is_sorted());
        assert!(
            levels
                .windows(2)
                .all(|pair| (pair[0] as u8) < (pair[1] as u8))
        );
    }

    /// Stored and shown names: `permission_catalogue` in SQL and the Roles
    /// page read these.
    #[test]
    fn levels_and_scopes_have_stable_keys() {
        assert_eq!(
            [
                Level::See,
                Level::Comment,
                Level::Suggest,
                Level::EditOwn,
                Level::Edit,
                Level::Manage
            ]
            .map(Level::key),
            ["see", "comment", "suggest", "edit_own", "edit", "manage"]
        );
        assert_eq!(
            [
                PermissionScope::Project,
                PermissionScope::Workspace,
                PermissionScope::Both
            ]
            .map(PermissionScope::key),
            ["project", "workspace", "both"]
        );
    }

    #[test]
    fn only_seeing_is_a_see_level_or_a_capability_that_only_reads() {
        for info in PERMISSIONS {
            let sees_a_level = matches!(info.level, Some((_, Level::See)));
            let reads = matches!(
                info.permission,
                Permission::MembersView | Permission::DirectoryView | Permission::SpacesBrowse
            );
            assert_eq!(
                info.permission.only_sees(),
                sees_a_level || reads,
                "{}",
                info.key
            );
        }
        assert!(Permission::TasksView.only_sees());
        assert!(Permission::MembersView.only_sees());
        assert!(!Permission::TasksEdit.only_sees());
        assert!(!Permission::ProjectsCreate.only_sees());
    }

    #[test]
    fn a_limit_keeps_only_the_seeing_it_names() {
        let edit = PermissionSet::EMPTY.with(Permission::PagesEdit);
        let widened = edit.implied_writes();
        assert!(widened.contains(Permission::PagesEdit));
        assert!(widened.contains(Permission::PagesSuggest));
        for info in PERMISSIONS {
            if matches!(info.level, Some((_, Level::See))) {
                assert!(!widened.contains(info.permission), "{}", info.key);
            }
        }
        assert_eq!(PermissionSet::all().implied_writes(), PermissionSet::all());
    }

    /// The keys and built-in defaults that existed before K1.9, which stored
    /// custom roles and every built-in role still mean the same by.
    const BEFORE_K1_9: [(&str, [bool; 4]); 35] = [
        ("projects.view", [true, true, true, true]),
        ("projects.create", [true, true, false, false]),
        ("projects.manage", [true, true, false, false]),
        ("tasks.view", [true, true, true, true]),
        ("tasks.create", [true, true, true, false]),
        ("tasks.edit", [true, true, true, false]),
        ("tasks.delete", [true, true, true, false]),
        ("tasks.workflow", [true, true, false, false]),
        ("channels.post", [true, true, true, false]),
        ("channels.create", [true, true, true, false]),
        ("channels.moderate", [true, true, false, false]),
        ("pages.edit", [true, true, true, false]),
        ("whiteboards.edit", [true, true, true, false]),
        ("collections.edit", [true, true, true, false]),
        ("collections.build", [true, true, true, false]),
        ("sheets.edit", [true, true, true, false]),
        ("runs.launch", [true, true, true, false]),
        ("runs.approve", [true, true, true, false]),
        ("runs.interrupt", [true, true, true, false]),
        ("runs.accounts", [true, true, true, false]),
        ("runs.report", [true, true, true, true]),
        ("requests.raise", [true, true, true, true]),
        ("requests.answer", [true, true, true, true]),
        ("code.view", [true, true, true, true]),
        ("code.publish", [true, true, true, false]),
        ("code.manage", [true, true, false, false]),
        ("agents.manage", [true, true, false, false]),
        ("agents.manage_any", [true, false, false, false]),
        ("hosts.manage", [true, true, false, false]),
        ("members.view", [true, true, false, false]),
        ("directory.view", [true, true, true, true]),
        ("members.invite", [true, true, false, false]),
        ("members.manage", [true, true, false, false]),
        ("roles.manage", [true, true, false, false]),
        ("settings.manage", [true, true, false, false]),
    ];

    #[test]
    fn every_existing_key_keeps_its_built_in_defaults() {
        for (key, built_in) in BEFORE_K1_9 {
            let permission = Permission::from_key(key).unwrap_or_else(|| panic!("{key} is gone"));
            assert_eq!(permission.info().built_in, built_in, "{key}");
        }
    }

    #[test]
    fn every_level_implies_the_lower_ones() {
        for info in PERMISSIONS {
            let Some((kind, level)) = info.level else {
                continue;
            };
            let implied = PermissionSet::EMPTY.with(info.permission).implied();
            for lower in PERMISSIONS {
                let Some((other, below)) = lower.level else {
                    continue;
                };
                assert_eq!(
                    implied.contains(lower.permission),
                    other == kind && below <= level,
                    "{} and {}",
                    info.key,
                    lower.key
                );
            }
        }
        // A capability implies nothing.
        assert_eq!(
            PermissionSet::EMPTY
                .with(Permission::ProjectsCreate)
                .implied(),
            PermissionSet::EMPTY.with(Permission::ProjectsCreate)
        );
        // Built-in roles are already closed, so implication changes nothing
        // for them.
        for role in MembershipRole::ALL {
            let held = PermissionSet::built_in(role);
            assert_eq!(held.implied(), held, "{}", role.key());
        }
    }

    #[test]
    fn each_kind_has_one_permission_per_level_and_keys_say_their_level() {
        let mut seen = std::collections::BTreeSet::new();
        for info in PERMISSIONS {
            if let Some((kind, level)) = info.level {
                assert!(seen.insert((kind, level)), "{kind} {level:?} twice");
                // Keys from before K1.9 keep their names (`channels.post`).
                let new_key = !BEFORE_K1_9.iter().any(|(key, _)| *key == info.key);
                if new_key && matches!(level, Level::Comment | Level::Suggest | Level::EditOwn) {
                    assert!(
                        info.key.ends_with(level.key()),
                        "{} should end with {}",
                        info.key,
                        level.key()
                    );
                }
            }
        }
    }
}
