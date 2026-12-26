//! Worlds for the visibility oracle (`awd243_visibility_oracle.rs`).
//!
//! `seed` puts two workspaces into an empty migrated database with plain
//! SQL: people in every standing (an owner, an admin, members, a guest,
//! someone under a narrowed role, someone in both workspaces, someone in
//! neither), spaces of every kind, channels, threads, DMs, groups, comments
//! on each kind of thing, a doc tree with restricted folders and shares, an
//! agent a person owns, and knowledge notes with the readers let in to them.
//!
//! `Worlds::check` then makes one world: inside a transaction it applies a
//! handful of random changes to those rows (each in a savepoint, so one the
//! schema refuses is skipped and what remains is a state the schema
//! allows), reads the rows back into the kernel's `visibility::World`, and
//! asks PostgreSQL and the model the same questions. The transaction is
//! rolled back, so every world starts from the seed and a world is its
//! number: the same seed and number give the same changes.

use std::collections::{BTreeMap, BTreeSet};

use agent_workspace_kernel::{
    permissions::PermissionSet,
    roles::MembershipRole,
    visibility::{
        Account, Collection, Conversation, ConversationKind, DIRECT, Grant, GroupRole, Id,
        KnowledgeReader, Owner, Page, Place, Reach, Record, Role, Row, Seat, Sheet, Space,
        SpaceKind, SpaceMember, Subject, Task, Whiteboard, WorkspaceMember, World,
    },
};
use sqlx::{Executor, PgConnection, PgPool, Postgres, Transaction};
use uuid::Uuid;

/// Ids the seed gives out: `kind` says what, `number` which.
fn id(kind: u16, number: u32) -> Uuid {
    Uuid::from_u128(
        0x0000_0000_0000_4000_8000_0000_0000_0000 | (u128::from(kind) << 32) | u128::from(number),
    )
}

const ACCOUNT: u16 = 0xa;
const WORKSPACE: u16 = 0xb;
const ROLE: u16 = 0xc;
const SPACE: u16 = 0xd;
const CONVERSATION: u16 = 0xe;
const THING: u16 = 0xf;
const GROUP: u16 = 0x11;
/// Rows a world adds.
const ADDED: u16 = 0x10;

const ACCOUNTS: u32 = 10;
/// How many of them each world is asked about.
const VIEWERS: usize = 3;

fn account(number: u32) -> Uuid {
    id(ACCOUNT, number)
}

fn workspace(number: u32) -> Uuid {
    id(WORKSPACE, number)
}

fn direct() -> Uuid {
    Uuid::from_u128(DIRECT)
}

/// The permissions a role's row is given in a world: the two the access
/// functions ask about, and some they don't.
const TICKABLE: [&str; 6] = [
    "spaces.browse",
    "tasks.view",
    "channels.post",
    "pages.edit",
    "tasks.edit",
    "directory.view",
];

/// Puts the seed's rows in. Statements run one at a time so a failure
/// names the statement.
pub(crate) async fn seed(pool: &PgPool) {
    let mut connection = pool.acquire().await.expect("a connection");
    for statement in seed_statements() {
        connection
            .execute(statement.as_str())
            .await
            .unwrap_or_else(|error| panic!("seed statement failed: {error}\n{statement}"));
    }
}

#[allow(clippy::too_many_lines)]
fn seed_statements() -> Vec<String> {
    let mut sql = Vec::new();
    let one = workspace(1);
    let two = workspace(2);
    let owner = account(0);

    // Accounts 0 to 9, and the two workspaces. Making a workspace makes its
    // built-in roles and its own space.
    for number in 0..ACCOUNTS {
        sql.push(format!(
            "INSERT INTO actors (id, kind, account_kind) VALUES ('{}', 'human', 'person')",
            account(number)
        ));
    }
    for (workspace, slug) in [(one, "oracle-one"), (two, "oracle-two")] {
        sql.push(format!(
            "INSERT INTO organizations (id, name, slug) VALUES ('{workspace}', '{slug}', '{slug}')"
        ));
    }

    // Narrowed roles: a member who neither browses spaces nor sees tasks, a
    // viewer who browses, and one in the other workspace.
    for (number, workspace, key, base, permissions) in [
        (
            1,
            one,
            "limited",
            "member",
            "'conversations.see','channels.post'",
        ),
        (2, one, "browser", "viewer", "'spaces.browse'"),
        (3, two, "helper", "member", "'tasks.view'"),
    ] {
        sql.push(format!(
            "INSERT INTO workspace_roles (id, organization_id, key, base_role, name, permissions) \
             VALUES ('{}', '{workspace}', '{key}', '{base}', '{key}', ARRAY[{permissions}])",
            id(ROLE, number)
        ));
    }

    // Who is in which workspace: 0 owns the first, 1 runs it, 2, 3 and 6 are
    // members, 4 is a guest, 5 holds the narrowed role; 7 owns the second;
    // 8 is in both; 6 is a guest of the second, where guests may browse
    // spaces (so they read its open projects, and still not its own
    // space); 9 is in neither.
    let built_in = |workspace: Uuid, key: &str| {
        format!(
            "(SELECT id FROM workspace_roles WHERE organization_id = '{workspace}' AND key = '{key}')"
        )
    };
    sql.push(format!(
        "UPDATE workspace_roles SET customized = true, \
                permissions = array_append(permissions, 'spaces.browse') \
         WHERE organization_id = '{two}' AND key = 'guest'"
    ));
    for (workspace, number, role, role_id) in [
        (one, 0, "owner", None),
        (one, 1, "admin", None),
        (one, 2, "member", None),
        (one, 3, "member", None),
        (one, 4, "member", Some(built_in(one, "guest"))),
        (one, 5, "member", Some(format!("'{}'", id(ROLE, 1)))),
        (one, 6, "member", None),
        (one, 8, "member", None),
        (two, 7, "owner", None),
        (two, 8, "member", Some(format!("'{}'", id(ROLE, 3)))),
        (two, 6, "member", Some(built_in(two, "guest"))),
    ] {
        sql.push(format!(
            "INSERT INTO organization_memberships (organization_id, actor_id, role, role_id) \
             VALUES ('{workspace}', '{}', '{role}', {})",
            account(number),
            role_id.unwrap_or_else(|| "NULL".to_owned())
        ));
    }

    // Spaces: a project for its members, an open project, an open team
    // space, an archived open project, a personal space; and a project in
    // the other workspace. Each workspace's own space is already there.
    for (number, workspace, key, kind, visibility, personal) in [
        (1, one, "WORK", "standard", "members", None),
        (2, one, "OPEN", "standard", "workspace", None),
        (3, one, "TEAM", "team", "workspace", None),
        (4, one, "OLD", "standard", "workspace", None),
        (5, one, "MINE", "personal", "members", Some(account(2))),
        (6, two, "OTHER", "standard", "members", None),
    ] {
        sql.push(format!(
            "INSERT INTO projects (id, organization_id, project_key, name, kind, visibility, owner_actor_id) \
             VALUES ('{}', '{workspace}', '{key}', '{key}', '{kind}', '{visibility}', {})",
            id(SPACE, number),
            personal.map_or_else(|| "NULL".to_owned(), |owner| format!("'{owner}'"))
        ));
    }
    let home = |workspace: Uuid| {
        format!(
            "(SELECT id FROM projects WHERE organization_id = '{workspace}' AND kind = 'workspace')"
        )
    };
    let space = |number: u32| format!("'{}'", id(SPACE, number));

    // Seats in spaces.
    let mut seat = |space: &str, number: u32, role: &str, role_id: Option<String>| {
        sql.push(format!(
            "INSERT INTO project_memberships (id, project_id, actor_id, role, role_id, display_name, handle) \
             VALUES (gen_random_uuid(), {space}, '{}', '{role}', {}, 'Account {number}', 'account{number}') \
             ON CONFLICT (project_id, actor_id) DO NOTHING",
            account(number),
            role_id.unwrap_or_else(|| "NULL".to_owned())
        ));
    };
    seat(&space(1), 0, "owner", None);
    seat(&space(1), 1, "admin", None);
    seat(&space(1), 2, "member", None);
    seat(&space(1), 3, "viewer", None);
    seat(&space(1), 4, "member", None);
    seat(&space(1), 5, "member", Some(format!("'{}'", id(ROLE, 1))));
    seat(&space(2), 0, "owner", None);
    seat(&space(2), 2, "member", None);
    seat(&space(3), 0, "owner", None);
    seat(&space(3), 3, "member", None);
    seat(&space(4), 0, "owner", None);
    seat(&space(4), 2, "member", None);
    seat(&space(5), 2, "owner", None);
    seat(&space(6), 7, "owner", None);
    seat(&space(6), 8, "member", None);
    seat(&home(one), 0, "owner", None);
    seat(&home(one), 2, "member", None);
    seat(&home(one), 4, "member", None);
    seat(&home(two), 7, "owner", None);
    // Two groups, each given a role in a project: in the first, 5, whose own
    // role doesn't see tasks, and 2, whose does; in the other, 8.
    for (number, workspace, space_number, members) in
        [(1, one, 1, &[2, 5][..]), (2, two, 6, &[8][..])]
    {
        let group = id(GROUP, number);
        sql.push(format!(
            "INSERT INTO account_groups (id, workspace_id, handle, name) \
             VALUES ('{group}', '{workspace}', 'group{number}', 'Group {number}')"
        ));
        for member in members {
            sql.push(format!(
                "INSERT INTO account_group_members (group_id, workspace_id, account_id) \
                 VALUES ('{group}', '{workspace}', '{}')",
                account(*member)
            ));
        }
        sql.push(format!(
            "INSERT INTO role_grants (id, workspace_id, space_id, group_id, role_id) \
             VALUES (gen_random_uuid(), '{workspace}', {}, '{group}', {})",
            space(space_number),
            built_in(workspace, "member")
        ));
    }
    // The open project is archived once it has its seats.
    sql.push(format!(
        "UPDATE projects SET archived_at = now(), archived_by_actor_id = '{owner}' WHERE id = {}",
        space(4)
    ));

    // What tasks need: a type, a status and a counter in each space that
    // has them.
    for (number, workspace) in [(1, one), (2, one), (6, two)] {
        let space = id(SPACE, number);
        sql.push(format!(
            "INSERT INTO work_item_types (id, project_id, workspace_id, name, position, is_default) \
             VALUES (gen_random_uuid(), '{space}', '{workspace}', 'Task', 1, true)"
        ));
        sql.push(format!(
            "INSERT INTO work_item_statuses (id, project_id, workspace_id, name, semantic_category, position, is_default) \
             VALUES (gen_random_uuid(), '{space}', '{workspace}', 'Backlog', 'backlog', 1, true)"
        ));
        sql.push(format!(
            "INSERT INTO project_counters (project_id, workspace_id, next_work_item_number) \
             VALUES ('{space}', '{workspace}', 2) ON CONFLICT DO NOTHING"
        ));
    }
    let author = |number: u32| if number == 6 { account(7) } else { owner };
    // Things 1 to 3: a task in each of those spaces, written after its
    // record in the space's Tasks collection, in one transaction.
    for (thing, number) in [(1, 1), (2, 2), (3, 6)] {
        let space = id(SPACE, number);
        sql.push(format!(
            "INSERT INTO collection_records (id, project_id, collection_id, number, created_by_actor_id, updated_by_actor_id) \
             VALUES ('{0}', '{space}', ensure_tasks_collection('{space}', '{1}'), 1, '{1}', '{1}'); \
             INSERT INTO work_items (id, project_id, number, type_id, status_id, created_by_actor_id, board_rank) \
             SELECT '{0}', '{space}', 1, type.id, status.id, '{1}', 1000 \
             FROM work_item_types type, work_item_statuses status \
             WHERE type.project_id = '{space}' AND status.project_id = '{space}'",
            id(THING, thing),
            author(number)
        ));
    }
    // Things 10 to 15: pages.
    for (thing, number) in [(10, 1), (11, 1), (12, 1), (13, 2), (14, 6), (15, 1)] {
        sql.push(format!(
            "INSERT INTO project_pages (id, project_id, title, created_by_actor_id, updated_by_actor_id) \
             VALUES ('{}', '{}', 'Page {thing}', '{2}', '{2}')",
            id(THING, thing),
            id(SPACE, number),
            author(number)
        ));
    }
    // Things 20 and 21: sheets. 30 and 31: whiteboards. 40: a collection,
    // with records 50 and 51. 60 to 63: folders.
    for (thing, number) in [(20, 1), (21, 2)] {
        sql.push(format!(
            "INSERT INTO sheets (id, project_id, name, created_by_actor_id, updated_by_actor_id) \
             VALUES ('{}', '{}', 'Sheet {thing}', '{owner}', '{owner}')",
            id(THING, thing),
            id(SPACE, number)
        ));
    }
    for (thing, number) in [(30, 1), (31, 3)] {
        sql.push(format!(
            "INSERT INTO whiteboards (id, organization_id, project_id, title, created_by_actor_id) \
             VALUES ('{}', '{one}', '{}', 'Board {thing}', '{owner}')",
            id(THING, thing),
            id(SPACE, number)
        ));
    }
    sql.push(format!(
        "INSERT INTO collections (id, project_id, name, created_by_actor_id) \
         VALUES ('{}', '{}', 'Suppliers', '{owner}')",
        id(THING, 40),
        id(SPACE, 1)
    ));
    for (thing, number) in [(50, 1), (51, 2)] {
        sql.push(format!(
            "INSERT INTO collection_records (id, project_id, collection_id, number, created_by_actor_id, updated_by_actor_id) \
             VALUES ('{}', '{}', '{}', {number}, '{owner}', '{owner}')",
            id(THING, thing),
            id(SPACE, 1),
            id(THING, 40)
        ));
    }
    for thing in 60..=63 {
        sql.push(format!(
            "INSERT INTO doc_folders (id, workspace_id, space_id, title, created_by_account_id, updated_by_account_id) \
             VALUES ('{}', '{one}', '{}', 'Folder {thing}', '{owner}', '{owner}')",
            id(THING, thing),
            id(SPACE, 1)
        ));
    }
    // Where they sit: folder 60 is restricted and holds page 11 and folder
    // 61, which holds sheet 20; folder 62 is open and holds board 30 and
    // the restricted folder 63, which holds the collection.
    for (thing, kind, parent, restricted) in [
        (60, "folder", None, true),
        (61, "folder", Some(60), false),
        (62, "folder", None, false),
        (63, "folder", Some(62), true),
        (11, "page", Some(60), false),
        (20, "sheet", Some(61), false),
        (30, "whiteboard", Some(62), false),
        (40, "collection", Some(63), false),
    ] {
        sql.push(format!(
            "INSERT INTO doc_places (thing_id, thing_kind, workspace_id, space_id, parent_id, restricted) \
             VALUES ('{}', '{kind}', '{one}', '{}', {}, {restricted}) \
             ON CONFLICT (thing_id) DO UPDATE SET parent_id = EXCLUDED.parent_id, restricted = EXCLUDED.restricted",
            id(THING, thing),
            id(SPACE, 1),
            parent.map_or_else(|| "NULL".to_owned(), |parent| format!("'{}'", id(THING, parent)))
        ));
    }
    // Shares: the restricted folder with 2, the page in it with 3, the
    // sheet under it with 3, the collection with 2; page 10 to comment with
    // 6, who has no seat in its space, and page 13 with 8.
    for (number, thing, kind, grantee, level, space) in [
        (1, 60, "folder", 2, "see", 1),
        (2, 11, "page", 3, "see", 1),
        (3, 20, "sheet", 3, "edit", 1),
        (4, 40, "collection", 2, "edit", 1),
        (5, 10, "page", 6, "comment", 1),
        (6, 13, "page", 8, "edit", 2),
    ] {
        sql.push(format!(
            "INSERT INTO thing_grants (id, workspace_id, space_id, thing_kind, thing_id, grantee_account_id, level, granted_by_account_id) \
             VALUES ('{}', '{one}', '{}', '{kind}', '{}', '{}', '{level}', '{owner}')",
            id(ADDED, 0xf000 + number),
            id(SPACE, space),
            id(THING, thing),
            account(grantee)
        ));
    }

    // Conversations. Channels and their threads first.
    let conversation = |number: u32| id(CONVERSATION, number);
    for (number, space_sql, reach) in [
        (1, space(1), "project"),
        (2, space(1), "members"),
        (5, space(2), "project"),
        (6, space(3), "project"),
        (7, home(one), "project"),
        (8, home(one), "members"),
        (9, space(4), "project"),
        (10, space(6), "project"),
        (24, space(5), "project"),
    ] {
        sql.push(format!(
            "INSERT INTO conversations (id, project_id, kind, name, visibility) \
             VALUES ('{}', {space_sql}, 'channel', 'channel-{number}', '{reach}')",
            conversation(number)
        ));
    }
    // DMs and groups belong to nobody's workspace; 14 is one the first
    // workspace keeps.
    for (number, kind, workspace, kept) in [
        (11, "dm", direct(), false),
        (12, "dm", direct(), false),
        (13, "group", direct(), false),
        (14, "dm", one, true),
    ] {
        sql.push(format!(
            "INSERT INTO conversations (id, workspace_id, kind, name, visibility, dm_key, kept) \
             VALUES ('{}', '{workspace}', '{kind}', '{kind}-{number}', 'members', {}, {kept})",
            conversation(number),
            if kind == "dm" {
                format!("'seed-{number}'")
            } else {
                "NULL".to_owned()
            }
        ));
    }
    // Comments on a task, a page in the restricted folder, a sheet, a
    // record, a whiteboard, and a kind of thing nobody knows.
    for (number, kind, thing) in [
        (17, "task", 1),
        (18, "page", 11),
        (19, "sheet", 20),
        (20, "record", 50),
        (21, "whiteboard", 30),
        (22, "file", 10),
    ] {
        sql.push(format!(
            "INSERT INTO conversations (id, project_id, kind, name, visibility, subject_kind, subject_id) \
             VALUES ('{}', {}, 'comments', 'comments-{number}', 'subject', '{kind}', '{}')",
            conversation(number),
            space(1),
            id(THING, thing)
        ));
    }
    // The archived space's channel went in while it was live; so did its
    // seats. Threads hang off channels, a DM, the kept DM and comments.
    for (number, parent) in [(3, 1), (4, 2), (15, 11), (16, 14), (23, 18)] {
        sql.push(format!(
            "INSERT INTO conversations (id, project_id, workspace_id, kind, parent_channel_id, name) \
             SELECT '{}', parent.project_id, parent.workspace_id, 'thread', parent.id, 'thread-{number}' \
             FROM conversations parent WHERE parent.id = '{}'",
            conversation(number),
            conversation(parent)
        ));
    }
    // Who is in them.
    for (number, accounts) in [
        (2, &[2, 4][..]),
        (8, &[2, 4]),
        (11, &[2, 3]),
        (12, &[2, 7]),
        (13, &[1, 2, 4]),
        (14, &[2, 8]),
    ] {
        for member in accounts {
            sql.push(format!(
                "INSERT INTO conversation_members (project_id, workspace_id, conversation_id, actor_id, added_by_actor_id) \
                 SELECT project_id, workspace_id, id, '{0}', '{0}' FROM conversations WHERE id = '{1}'",
                account(*member),
                conversation(number)
            ));
        }
    }
    // Page 12 is the memory of the private channel, page 15 of a DM.
    for (thing, number) in [(12, 2), (15, 11)] {
        sql.push(format!(
            "UPDATE project_pages SET memory_for_kind = 'conversation', memory_for_id = '{}' WHERE id = '{}'",
            conversation(number),
            id(THING, thing)
        ));
    }
    // Account 3 is an agent account 2 owns.
    sql.push(format!(
        "UPDATE actors SET account_kind = 'agent', owner_account_id = '{}' WHERE id = '{}'",
        account(2),
        account(3)
    ));
    // Knowledge notes (things 70 to 75) and who was let in to them: 2's,
    // read by the guest 4; the agent 3's, read by the owner 0; 8's in each
    // workspace, read by 5 in one and 6 in the other; 7's, read by 8; the
    // guest's own.
    for (thing, workspace, owner) in [
        (70, one, 2),
        (71, one, 3),
        (72, one, 8),
        (73, two, 8),
        (74, two, 7),
        (75, one, 4),
    ] {
        sql.push(format!(
            "INSERT INTO knowledge_notes (id, workspace_id, owner_id, topic, body) \
             VALUES ('{}', '{workspace}', '{}', 'Note {thing}', 'Known')",
            id(THING, thing),
            account(owner)
        ));
    }
    for (workspace, owner, reader) in [
        (one, 2, 4),
        (one, 3, 0),
        (one, 8, 5),
        (two, 8, 6),
        (two, 7, 8),
    ] {
        sql.push(format!(
            "INSERT INTO knowledge_readers (workspace_id, owner_id, reader_id) \
             VALUES ('{workspace}', '{}', '{}')",
            account(owner),
            account(reader)
        ));
    }
    // A message in every conversation, so the row rules have rows to hide.
    sql.push(format!(
        "INSERT INTO messages (id, conversation_id, author_actor_id, content, plain_text) \
         SELECT gen_random_uuid(), conversation.id, '{owner}', \
                jsonb_build_object('version', 1, 'nodes', jsonb_build_array( \
                    jsonb_build_object('type', 'text', 'text', 'Hello'))), 'Hello' \
         FROM conversations conversation"
    ));
    sql
}

/// A small generator of repeatable numbers (SplitMix64).
#[derive(Clone)]
pub(crate) struct Random(u64);

impl Random {
    pub(crate) fn new(seed: u64) -> Self {
        Self(seed)
    }

    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut mixed = self.0;
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        mixed ^ (mixed >> 31)
    }

    fn below(&mut self, limit: usize) -> usize {
        usize::try_from(self.next() % u64::try_from(limit.max(1)).expect("a small limit"))
            .expect("below the limit")
    }

    fn flip(&mut self) -> bool {
        self.next() & 1 == 1
    }

    fn pick<T: Copy>(&mut self, from: &[T]) -> Option<T> {
        (!from.is_empty()).then(|| from[self.below(from.len())])
    }
}

/// What a world can change: the seed's rows by what they are, and what the
/// world itself has added so far.
#[derive(Clone, Debug, Default)]
struct Known {
    workspaces: Vec<Uuid>,
    /// A role's workspace and id.
    roles: Vec<(Uuid, Uuid)>,
    /// A space's workspace and id.
    spaces: Vec<(Uuid, Uuid)>,
    conversations: Vec<KnownConversation>,
    things: Vec<KnownThing>,
    grants: Vec<Uuid>,
    /// A knowledge note's id, workspace and owner.
    notes: Vec<(Uuid, Uuid, Uuid)>,
}

#[derive(Clone, Copy, Debug)]
struct KnownConversation {
    id: Uuid,
    workspace: Uuid,
    space: Option<Uuid>,
    kind: ConversationKind,
}

#[derive(Clone, Copy, Debug)]
struct KnownThing {
    id: Uuid,
    /// The name its table's rows go by in `subject_visible_to`, or `folder`
    /// and `collection` for the two only the doc tree knows.
    kind: &'static str,
    workspace: Uuid,
    space: Uuid,
}

/// One change to the rows, as the statement that makes it.
#[derive(Clone, Debug)]
pub(crate) struct Change {
    /// What kind of change, for counting which ones the schema takes.
    pub(crate) kind: &'static str,
    pub(crate) sql: String,
    /// What the change adds, known to later changes once it is taken.
    adds: Added,
}

/// Every kind of change a world can make, as `Change::kind` names them.
pub(crate) const CHANGES: [&str; 30] = [
    "DM kept or let go",
    "DM or group added",
    "account added to a conversation",
    "account switched on or off",
    "account taken out of a conversation",
    "agent given an owner or left to its workspace",
    "channel added",
    "comments added",
    "conversation opened to its space or closed to its members",
    "doc placed, moved or restricted",
    "group archived or restored",
    "group given a role in a space",
    "group joined or left",
    "knowledge note added",
    "knowledge reader let in or shut out",
    "page made a conversation's memory or a plain page",
    "role's permissions changed",
    "seat in a space added",
    "seat in a space given a role",
    "seat in a space switched on or off",
    "share revoked or restored",
    "space archived or restored",
    "space opened or closed to the workspace",
    "space's kind changed",
    "thing shared with an account",
    "thread added",
    "workspace membership added",
    "workspace membership given a built-in role",
    "workspace membership given a workspace role",
    "workspace membership switched on or off",
];

#[derive(Clone, Debug)]
enum Added {
    Nothing,
    Conversation(KnownConversation),
    Grant(Uuid),
    Note((Uuid, Uuid, Uuid)),
}

fn kind_of(name: &str) -> ConversationKind {
    match name {
        "channel" => ConversationKind::Channel,
        "thread" => ConversationKind::Thread,
        "dm" => ConversationKind::Dm,
        "group" => ConversationKind::Group,
        _ => ConversationKind::Comments,
    }
}

async fn known(connection: &mut PgConnection) -> Known {
    let workspaces = vec![workspace(1), workspace(2)];
    let roles = sqlx::query_as::<_, (Uuid, Uuid)>(
        "SELECT organization_id, id FROM workspace_roles WHERE organization_id = ANY($1) ORDER BY id",
    )
    .bind(&workspaces)
    .fetch_all(&mut *connection)
    .await
    .expect("roles");
    let spaces = sqlx::query_as::<_, (Uuid, Uuid)>(
        "SELECT organization_id, id FROM projects WHERE organization_id = ANY($1) ORDER BY id",
    )
    .bind(&workspaces)
    .fetch_all(&mut *connection)
    .await
    .expect("spaces");
    let conversations = sqlx::query_as::<_, (Uuid, Uuid, Option<Uuid>, String)>(
        "SELECT id, workspace_id, project_id, kind FROM conversations \
         WHERE workspace_id = ANY($1) OR workspace_id = $2 ORDER BY id",
    )
    .bind(&workspaces)
    .bind(direct())
    .fetch_all(&mut *connection)
    .await
    .expect("conversations")
    .into_iter()
    .map(|(id, workspace, space, kind)| KnownConversation {
        id,
        workspace,
        space,
        kind: kind_of(&kind),
    })
    .collect();
    let mut things = Vec::new();
    for (kind, query) in [
        (
            "task",
            "SELECT id, workspace_id, project_id FROM work_items WHERE workspace_id = ANY($1) ORDER BY id",
        ),
        (
            "page",
            "SELECT id, workspace_id, project_id FROM project_pages WHERE workspace_id = ANY($1) ORDER BY id",
        ),
        (
            "sheet",
            "SELECT id, workspace_id, project_id FROM sheets WHERE workspace_id = ANY($1) ORDER BY id",
        ),
        (
            "record",
            "SELECT id, workspace_id, project_id FROM collection_records WHERE workspace_id = ANY($1) ORDER BY id",
        ),
        (
            "whiteboard",
            "SELECT id, organization_id, project_id FROM whiteboards WHERE organization_id = ANY($1) ORDER BY id",
        ),
        (
            "collection",
            "SELECT id, workspace_id, project_id FROM collections WHERE workspace_id = ANY($1) ORDER BY id",
        ),
        (
            "folder",
            "SELECT id, workspace_id, space_id FROM doc_folders WHERE workspace_id = ANY($1) ORDER BY id",
        ),
    ] {
        let rows = sqlx::query_as::<_, (Uuid, Uuid, Uuid)>(query)
            .bind(&workspaces)
            .fetch_all(&mut *connection)
            .await
            .expect("things");
        things.extend(rows.into_iter().map(|(id, workspace, space)| KnownThing {
            id,
            kind,
            workspace,
            space,
        }));
    }
    let grants = sqlx::query_scalar::<_, Uuid>(
        "SELECT id FROM thing_grants WHERE workspace_id = ANY($1) ORDER BY id",
    )
    .bind(&workspaces)
    .fetch_all(&mut *connection)
    .await
    .expect("grants");
    let notes = sqlx::query_as::<_, (Uuid, Uuid, Uuid)>(
        "SELECT id, workspace_id, owner_id FROM knowledge_notes WHERE workspace_id = ANY($1) ORDER BY id",
    )
    .bind(&workspaces)
    .fetch_all(&mut *connection)
    .await
    .expect("notes");
    Known {
        workspaces,
        roles,
        spaces,
        conversations,
        things,
        grants,
        notes,
    }
}

impl Known {
    fn take(&mut self, added: &Added) {
        match added {
            Added::Nothing => {}
            Added::Conversation(conversation) => self.conversations.push(*conversation),
            Added::Grant(grant) => self.grants.push(*grant),
            Added::Note(note) => self.notes.push(*note),
        }
    }

    /// One change, picked by `random`. `fresh` is an id nothing else has.
    #[allow(clippy::too_many_lines)]
    fn change(&self, random: &mut Random, fresh: Uuid) -> Option<Change> {
        let plain = |kind, sql| {
            Some(Change {
                kind,
                sql,
                adds: Added::Nothing,
            })
        };
        let who = account(u32::try_from(random.below(ACCOUNTS as usize)).expect("an account"));
        let other = account(u32::try_from(random.below(ACCOUNTS as usize)).expect("an account"));
        let groups = [(workspace(1), id(GROUP, 1)), (workspace(2), id(GROUP, 2))];
        let workspace = random.pick(&self.workspaces)?;
        let (space_workspace, space) = random.pick(&self.spaces)?;
        let role_in = |random: &mut Random, workspace: Uuid| {
            let roles = self
                .roles
                .iter()
                .filter(|(of, _)| *of == workspace)
                .map(|(_, role)| *role)
                .collect::<Vec<_>>();
            random.pick(&roles)
        };
        let built_in = |random: &mut Random, seats: bool| {
            let roles: &[&str] = if seats {
                &["owner", "admin", "member", "viewer", "worker"]
            } else {
                &["owner", "admin", "member"]
            };
            random.pick(roles).expect("a role")
        };
        let on = random.flip();
        let (group_workspace, group) = random.pick(&groups)?;
        match random.below(36) {
            32 => plain(
                "knowledge reader let in or shut out",
                if on {
                    format!(
                        "INSERT INTO knowledge_readers (workspace_id, owner_id, reader_id) \
                         VALUES ('{workspace}', '{who}', '{other}') ON CONFLICT DO NOTHING"
                    )
                } else {
                    format!(
                        "DELETE FROM knowledge_readers \
                         WHERE workspace_id = '{workspace}' AND owner_id = '{who}' AND reader_id = '{other}'"
                    )
                },
            ),
            33 => Some(Change {
                kind: "knowledge note added",
                sql: format!(
                    "INSERT INTO knowledge_notes (id, workspace_id, owner_id, topic, body) \
                     VALUES ('{fresh}', '{workspace}', '{who}', 'Added', 'Known')"
                ),
                adds: Added::Note((fresh, workspace, who)),
            }),
            34 => plain(
                "agent given an owner or left to its workspace",
                if on {
                    format!(
                        "UPDATE actors SET owner_account_id = '{other}', owner_workspace_id = NULL \
                         WHERE id = '{}'",
                        account(3)
                    )
                } else {
                    format!(
                        "UPDATE actors SET owner_account_id = NULL, owner_workspace_id = '{workspace}' \
                         WHERE id = '{}'",
                        account(3)
                    )
                },
            ),
            0 => plain(
                "account switched on or off",
                format!(
                    "UPDATE actors SET status = '{}' WHERE id = '{who}'",
                    if on { "active" } else { "disabled" }
                ),
            ),
            1 | 2 => plain(
                "workspace membership switched on or off",
                format!(
                    "UPDATE organization_memberships SET enabled = {on} \
                     WHERE organization_id = '{workspace}' AND actor_id = '{who}'"
                ),
            ),
            3 => plain(
                "workspace membership given a workspace role",
                format!(
                    "UPDATE organization_memberships SET role_id = '{}' \
                     WHERE organization_id = '{workspace}' AND actor_id = '{who}'",
                    role_in(random, workspace)?
                ),
            ),
            4 => plain(
                "workspace membership given a built-in role",
                format!(
                    "UPDATE organization_memberships SET role = '{}' \
                     WHERE organization_id = '{workspace}' AND actor_id = '{who}'",
                    built_in(random, false)
                ),
            ),
            5 => plain(
                "workspace membership added",
                format!(
                    "INSERT INTO organization_memberships (organization_id, actor_id, role, enabled) \
                     VALUES ('{workspace}', '{who}', '{}', {on})",
                    built_in(random, false)
                ),
            ),
            6 | 7 => {
                let (_, role) = random.pick(&self.roles)?;
                let ticked = TICKABLE
                    .iter()
                    .filter(|_| random.flip())
                    .map(|key| format!("'{key}'"))
                    .collect::<Vec<_>>()
                    .join(",");
                plain(
                    "role's permissions changed",
                    format!(
                        "UPDATE workspace_roles SET customized = built_in, \
                         permissions = ARRAY[{ticked}]::text[] WHERE id = '{role}'"
                    ),
                )
            }
            8 => plain(
                "space archived or restored",
                if on {
                    format!(
                        "UPDATE projects SET archived_at = now(), archived_by_actor_id = '{}' WHERE id = '{space}'",
                        account(0)
                    )
                } else {
                    format!(
                        "UPDATE projects SET archived_at = NULL, archived_by_actor_id = NULL WHERE id = '{space}'"
                    )
                },
            ),
            9 => plain(
                "space opened or closed to the workspace",
                format!(
                    "UPDATE projects SET visibility = '{}' WHERE id = '{space}'",
                    if on { "workspace" } else { "members" }
                ),
            ),
            10 => plain(
                "space's kind changed",
                format!(
                    "UPDATE projects SET kind = '{}' WHERE id = '{space}'",
                    if on { "team" } else { "standard" }
                ),
            ),
            11 | 12 => {
                let role = built_in(random, true);
                let number = random.below(1_000_000);
                plain(
                    "seat in a space added",
                    format!(
                        "INSERT INTO project_memberships (id, project_id, actor_id, role, display_name, handle) \
                         VALUES ('{fresh}', '{space}', '{who}', '{role}', 'Added', 'added{number}')"
                    ),
                )
            }
            13 | 14 => plain(
                "seat in a space switched on or off",
                if on {
                    format!(
                        "UPDATE project_memberships SET enabled = true, disabled_at = NULL, disabled_by_actor_id = NULL \
                         WHERE project_id = '{space}' AND actor_id = '{who}'"
                    )
                } else {
                    format!(
                        "UPDATE project_memberships SET enabled = false, disabled_at = now() \
                         WHERE project_id = '{space}' AND actor_id = '{who}'"
                    )
                },
            ),
            15 => plain(
                "seat in a space given a role",
                if on {
                    format!(
                        "UPDATE project_memberships SET role_id = '{}' \
                         WHERE project_id = '{space}' AND actor_id = '{who}'",
                        role_in(random, space_workspace)?
                    )
                } else {
                    format!(
                        "UPDATE project_memberships SET role = '{}' \
                         WHERE project_id = '{space}' AND actor_id = '{who}'",
                        built_in(random, true)
                    )
                },
            ),
            16 => {
                let reach = if on { "project" } else { "members" };
                Some(Change {
                    kind: "channel added",
                    sql: format!(
                        "INSERT INTO conversations (id, project_id, kind, name, visibility) \
                         VALUES ('{fresh}', '{space}', 'channel', 'added', '{reach}'); {}",
                        message_in(fresh)
                    ),
                    adds: Added::Conversation(KnownConversation {
                        id: fresh,
                        workspace: space_workspace,
                        space: Some(space),
                        kind: ConversationKind::Channel,
                    }),
                })
            }
            17 => {
                let parent = random.pick(&self.conversations)?;
                Some(Change {
                    kind: "thread added",
                    sql: format!(
                        "INSERT INTO conversations (id, project_id, workspace_id, kind, parent_channel_id, name, visibility) \
                         VALUES ('{fresh}', {}, '{}', 'thread', '{}', 'added', '{}'); {}",
                        parent
                            .space
                            .map_or_else(|| "NULL".to_owned(), |space| format!("'{space}'")),
                        parent.workspace,
                        parent.id,
                        if on { "project" } else { "members" },
                        message_in(fresh)
                    ),
                    adds: Added::Conversation(KnownConversation {
                        id: fresh,
                        kind: ConversationKind::Thread,
                        ..parent
                    }),
                })
            }
            18 => {
                // A DM or a group, kept by a workspace or not, with two or
                // three accounts in it.
                let kept = random.below(3) == 0;
                let home = if kept { workspace } else { direct() };
                let (kind, key) = if on {
                    ("dm", format!("'added-{fresh}'"))
                } else {
                    ("group", "NULL".to_owned())
                };
                let third =
                    account(u32::try_from(random.below(ACCOUNTS as usize)).expect("an account"));
                let seats = [who, other, third]
                    .iter()
                    .map(|member| {
                        format!(
                            "INSERT INTO conversation_members (workspace_id, conversation_id, actor_id, added_by_actor_id) \
                             VALUES ('{home}', '{fresh}', '{member}', '{member}') ON CONFLICT DO NOTHING"
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("; ");
                Some(Change {
                    kind: "DM or group added",
                    sql: format!(
                        "INSERT INTO conversations (id, workspace_id, kind, name, visibility, dm_key, kept) \
                         VALUES ('{fresh}', '{home}', '{kind}', 'added', 'members', {key}, {kept}); {seats}; {}",
                        message_in(fresh)
                    ),
                    adds: Added::Conversation(KnownConversation {
                        id: fresh,
                        workspace: home,
                        space: None,
                        kind: kind_of(kind),
                    }),
                })
            }
            19 => {
                let about = random.pick(&self.things)?;
                // Now and then the kind and the thing don't match.
                let kind = if random.below(8) == 0 {
                    random.pick(&["page", "sheet", "task", "record", "whiteboard", "file"])?
                } else {
                    about.kind
                };
                Some(Change {
                    kind: "comments added",
                    sql: format!(
                        "INSERT INTO conversations (id, project_id, kind, name, visibility, subject_kind, subject_id) \
                         VALUES ('{fresh}', '{}', 'comments', 'added', 'subject', '{kind}', '{}'); {}",
                        about.space,
                        about.id,
                        message_in(fresh)
                    ),
                    adds: Added::Conversation(KnownConversation {
                        id: fresh,
                        workspace: about.workspace,
                        space: Some(about.space),
                        kind: ConversationKind::Comments,
                    }),
                })
            }
            20 => {
                let conversation = random.pick(&self.conversations)?;
                plain(
                    "conversation opened to its space or closed to its members",
                    format!(
                        "UPDATE conversations SET visibility = '{}' WHERE id = '{}'",
                        if on { "project" } else { "members" },
                        conversation.id
                    ),
                )
            }
            21 => {
                let conversation = random.pick(&self.conversations)?;
                plain(
                    "DM kept or let go",
                    format!(
                        "UPDATE conversations SET kept = {on} WHERE id = '{}'",
                        conversation.id
                    ),
                )
            }
            22 | 23 => {
                let conversation = random.pick(&self.conversations)?;
                // With its space named, the seat must be backed by a seat
                // in the space; without, it needn't be.
                let space = conversation
                    .space
                    .filter(|_| random.flip())
                    .map_or_else(|| "NULL".to_owned(), |space| format!("'{space}'"));
                plain(
                    "account added to a conversation",
                    format!(
                        "INSERT INTO conversation_members (project_id, workspace_id, conversation_id, actor_id, added_by_actor_id) \
                         VALUES ({space}, '{}', '{}', '{who}', '{who}')",
                        conversation.workspace, conversation.id
                    ),
                )
            }
            24 => {
                let conversation = random.pick(&self.conversations)?;
                plain(
                    "account taken out of a conversation",
                    format!(
                        "DELETE FROM conversation_members WHERE conversation_id = '{}' AND actor_id = '{who}'",
                        conversation.id
                    ),
                )
            }
            25 => {
                let thing = random.pick(&self.things)?;
                let parent = random.pick(&self.things)?;
                let kind = if matches!(thing.kind, "task" | "record") {
                    "page"
                } else {
                    thing.kind
                };
                plain(
                    "doc placed, moved or restricted",
                    match random.below(4) {
                        0 => format!(
                            "INSERT INTO doc_places (thing_id, thing_kind, workspace_id, space_id, parent_id, restricted) \
                             VALUES ('{}', '{kind}', '{}', '{}', NULL, {on}) \
                             ON CONFLICT (thing_id) DO UPDATE SET restricted = EXCLUDED.restricted",
                            thing.id, thing.workspace, thing.space
                        ),
                        1 => format!(
                            "INSERT INTO doc_places (thing_id, thing_kind, workspace_id, space_id, parent_id, restricted) \
                             VALUES ('{}', '{kind}', '{}', '{}', '{}', {on}) \
                             ON CONFLICT (thing_id) DO UPDATE SET parent_id = EXCLUDED.parent_id",
                            thing.id, thing.workspace, thing.space, parent.id
                        ),
                        2 => format!(
                            "UPDATE doc_places SET restricted = {on} WHERE thing_id = '{}'",
                            thing.id
                        ),
                        _ => format!(
                            "UPDATE doc_places SET parent_id = NULL WHERE thing_id = '{}'",
                            thing.id
                        ),
                    },
                )
            }
            26 | 27 => {
                let thing = random.pick(&self.things)?;
                let kind = if matches!(thing.kind, "task" | "record") {
                    "page"
                } else {
                    thing.kind
                };
                let level = random.pick(&["see", "comment", "edit"])?;
                // Now and then a share that has already run out.
                let expires = if random.below(6) == 0 {
                    "now() - interval '1 hour'"
                } else {
                    "NULL"
                };
                Some(Change {
                    kind: "thing shared with an account",
                    sql: format!(
                        "INSERT INTO thing_grants (id, workspace_id, space_id, thing_kind, thing_id, grantee_account_id, level, expires_at, granted_by_account_id) \
                         VALUES ('{fresh}', '{}', '{}', '{kind}', '{}', '{who}', '{level}', {expires}, '{}')",
                        thing.workspace,
                        thing.space,
                        thing.id,
                        account(0)
                    ),
                    adds: Added::Grant(fresh),
                })
            }
            29 => plain(
                "group archived or restored",
                format!(
                    "UPDATE account_groups SET archived_at = {} WHERE id = '{group}'",
                    if on { "now()" } else { "NULL" }
                ),
            ),
            30 => plain(
                "group joined or left",
                if on {
                    format!(
                        "INSERT INTO account_group_members (group_id, workspace_id, account_id) \
                         VALUES ('{group}', '{group_workspace}', '{who}')"
                    )
                } else {
                    format!(
                        "DELETE FROM account_group_members \
                         WHERE group_id = '{group}' AND account_id = '{who}'"
                    )
                },
            ),
            31 => plain(
                "group given a role in a space",
                format!(
                    "INSERT INTO role_grants (id, workspace_id, space_id, group_id, role_id) \
                     VALUES ('{fresh}', '{group_workspace}', '{space}', '{group}', '{}') \
                     ON CONFLICT (space_id, group_id) DO UPDATE SET role_id = EXCLUDED.role_id",
                    role_in(random, group_workspace)?
                ),
            ),
            28 => {
                let grant = random.pick(&self.grants)?;
                plain(
                    "share revoked or restored",
                    format!(
                        "UPDATE thing_grants SET revoked_at = {} WHERE id = '{grant}'",
                        if on { "now()" } else { "NULL" }
                    ),
                )
            }
            _ => {
                let pages = self
                    .things
                    .iter()
                    .filter(|thing| thing.kind == "page")
                    .copied()
                    .collect::<Vec<_>>();
                let page = random.pick(&pages)?;
                // Never the memory of comments: comments on that page would
                // then be read with themselves, and PostgreSQL would run
                // out of stack answering.
                let conversations = self
                    .conversations
                    .iter()
                    .filter(|conversation| {
                        matches!(
                            conversation.kind,
                            ConversationKind::Channel
                                | ConversationKind::Dm
                                | ConversationKind::Group
                        )
                    })
                    .copied()
                    .collect::<Vec<_>>();
                let conversation = random.pick(&conversations)?;
                plain(
                    "page made a conversation's memory or a plain page",
                    match random.below(3) {
                        0 => format!(
                            "UPDATE project_pages SET memory_for_kind = NULL, memory_for_id = NULL WHERE id = '{}'",
                            page.id
                        ),
                        1 => format!(
                            "UPDATE project_pages SET memory_for_kind = 'space', memory_for_id = '{}' WHERE id = '{}'",
                            page.space, page.id
                        ),
                        _ => format!(
                            "UPDATE project_pages SET memory_for_kind = 'conversation', memory_for_id = '{}' WHERE id = '{}'",
                            conversation.id, page.id
                        ),
                    },
                )
            }
        }
    }
}

fn message_in(conversation: Uuid) -> String {
    format!(
        "INSERT INTO messages (id, conversation_id, author_actor_id, content, plain_text) \
         VALUES (gen_random_uuid(), '{conversation}', '{}', \
                 jsonb_build_object('version', 1, 'nodes', jsonb_build_array( \
                     jsonb_build_object('type', 'text', 'text', 'Hello'))), 'Hello')",
        account(0)
    )
}

/// Where PostgreSQL and the model disagreed.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) struct Disagreement {
    /// The question, such as `conversation_visible_to`.
    pub(crate) asked: String,
    pub(crate) about: String,
    pub(crate) viewer: Uuid,
    pub(crate) database: bool,
    pub(crate) model: bool,
}

/// What a run has seen so far: enough to tell that the questions were real
/// ones, answered both ways.
#[derive(Debug, Default)]
pub(crate) struct Tally {
    pub(crate) worlds: usize,
    /// For each kind of change, how many the schema took and refused.
    pub(crate) changes: BTreeMap<&'static str, (usize, usize)>,
    /// For each question, how often the answer was yes and no.
    pub(crate) answers: BTreeMap<String, (usize, usize)>,
}

impl Tally {
    fn answer(&mut self, asked: &str, answer: bool) {
        let counts = self.answers.entry(asked.to_owned()).or_default();
        if answer {
            counts.0 += 1;
        } else {
            counts.1 += 1;
        }
    }
}

/// The worlds of one seed.
pub(crate) struct Worlds {
    pool: PgPool,
    /// The role bound by row rules, where the connecting role isn't.
    plain_role: Option<&'static str>,
    seed: u64,
    known: Known,
    pub(crate) tally: Tally,
}

impl Worlds {
    /// Over a database `seed` has run in.
    pub(crate) async fn new(pool: PgPool, plain_role: Option<&'static str>, seed: u64) -> Self {
        let mut connection = pool.acquire().await.expect("a connection");
        let known = known(&mut connection).await;
        drop(connection);
        Self {
            pool,
            plain_role,
            seed,
            known,
            tally: Tally::default(),
        }
    }

    /// The changes world `number` makes.
    pub(crate) fn changes(&self, number: u64) -> Vec<Change> {
        let mut random = Random::new(self.seed ^ number.wrapping_mul(0x2545_f491_4f6c_dd1d));
        let mut known = self.known.clone();
        let count = 2 + random.below(22);
        let mut changes = Vec::new();
        for step in 0..count {
            let fresh = id(ADDED, u32::try_from(step).expect("a small world") + 1);
            if let Some(change) = known.change(&mut random, fresh) {
                // Later changes may build on this one. If the schema
                // refuses it, they are refused in turn.
                known.take(&change.adds);
                changes.push(change);
            }
        }
        changes
    }

    /// The accounts world `number` is asked about: a few, since every
    /// account of every world costs more than it finds.
    pub(crate) fn viewers(&self, number: u64) -> Vec<Uuid> {
        let mut random = Random::new(!self.seed ^ number.wrapping_mul(0x9e37_79b9_7f4a_7c15));
        let mut all = (0..ACCOUNTS).map(account).collect::<Vec<_>>();
        let mut chosen = Vec::new();
        while chosen.len() < VIEWERS {
            chosen.push(all.swap_remove(random.below(all.len())));
        }
        chosen
    }

    /// Makes world `number` and asks everything of it. The disagreements,
    /// with the changes the schema took.
    pub(crate) async fn check(&mut self, number: u64) -> (Vec<Disagreement>, Vec<Change>) {
        let changes = self.changes(number);
        let viewers = self.viewers(number);
        let (disagreements, taken) = self.check_changes(&changes, &viewers, true).await;
        self.tally.worlds += 1;
        (disagreements, taken)
    }

    /// The fewest of world `number`'s `changes` that still give a
    /// disagreement: each is left out in turn and stays out if the world
    /// still disagrees without it.
    pub(crate) async fn fewest(
        &mut self,
        number: u64,
        changes: Vec<Change>,
    ) -> (Vec<Disagreement>, Vec<Change>) {
        let viewers = self.viewers(number);
        let mut kept = changes;
        let mut at = kept.len();
        while at > 0 {
            at -= 1;
            let mut without = kept.clone();
            without.remove(at);
            if !self
                .check_changes(&without, &viewers, false)
                .await
                .0
                .is_empty()
            {
                kept = without;
            }
        }
        let (disagreements, _) = self.check_changes(&kept, &viewers, false).await;
        (disagreements, kept)
    }

    async fn check_changes(
        &mut self,
        changes: &[Change],
        viewers: &[Uuid],
        counted: bool,
    ) -> (Vec<Disagreement>, Vec<Change>) {
        let mut transaction = self.pool.begin().await.expect("begin");
        // Deferred triggers run with each statement, as they would have by
        // the time anyone read the rows.
        transaction
            .execute("SET CONSTRAINTS ALL IMMEDIATE")
            .await
            .expect("constraints at once");
        let mut taken = Vec::new();
        let mut known = self.known.clone();
        for change in changes {
            let attempt = format!("SAVEPOINT change; {}; RELEASE SAVEPOINT change", change.sql);
            let took = transaction.execute(sqlx::raw_sql(&attempt)).await.is_ok();
            if took {
                known.take(&change.adds);
                taken.push(change.clone());
            } else {
                transaction
                    .execute("ROLLBACK TO SAVEPOINT change")
                    .await
                    .expect("undo a refused change");
            }
            if counted {
                let counts = self.tally.changes.entry(change.kind).or_default();
                if took {
                    counts.0 += 1;
                } else {
                    counts.1 += 1;
                }
            }
        }
        let world = read_world(&mut transaction, &known).await;
        let mut tally = Tally::default();
        let mut disagreements =
            unscoped(&mut transaction, &world, &known, viewers, &mut tally).await;
        disagreements.extend(
            scoped(
                &mut transaction,
                self.plain_role,
                &world,
                &known,
                viewers,
                &mut tally,
            )
            .await,
        );
        transaction.rollback().await.expect("rollback");
        if counted {
            for (asked, (yes, no)) in tally.answers {
                let counts = self.tally.answers.entry(asked).or_default();
                counts.0 += yes;
                counts.1 += no;
            }
        }
        disagreements.sort();
        (disagreements, taken)
    }
}

fn number(id: Uuid) -> Id {
    id.as_u128()
}

fn role_of(name: &str) -> MembershipRole {
    MembershipRole::parse(name).unwrap_or_else(|| panic!("a role the kernel doesn't know: {name}"))
}

/// The rows the access functions read, as the model takes them: one table
/// after another, each into its field.
#[allow(clippy::too_many_lines, clippy::field_reassign_with_default)]
async fn read_world(connection: &mut PgConnection, known: &Known) -> World {
    let workspaces = &known.workspaces;
    let conversations = known
        .conversations
        .iter()
        .map(|conversation| conversation.id)
        .collect::<Vec<_>>();
    let mut world = World::default();
    world.accounts =
        sqlx::query_as::<_, (Uuid, String)>("SELECT id, status FROM actors WHERE id = ANY($1)")
            .bind((0..ACCOUNTS).map(account).collect::<Vec<_>>())
            .fetch_all(&mut *connection)
            .await
            .expect("accounts")
            .into_iter()
            .map(|(id, status)| Account {
                id: number(id),
                active: status == "active",
            })
            .collect();
    world.roles = sqlx::query_as::<_, (Uuid, String, bool, String, Vec<String>)>(
        "SELECT id, tier, built_in, key, effective_permissions FROM workspace_roles \
         WHERE organization_id = ANY($1)",
    )
    .bind(workspaces)
    .fetch_all(&mut *connection)
    .await
    .expect("roles")
    .into_iter()
    .map(|(id, tier, built_in, key, permissions)| Role {
        id: number(id),
        guest: tier == "guest",
        owner: built_in && key == "owner",
        permissions: PermissionSet::from_keys(&permissions),
    })
    .collect();
    world.workspace_members = sqlx::query_as::<_, (Uuid, Uuid, bool, String, Uuid)>(
        "SELECT organization_id, actor_id, enabled, role, role_id FROM organization_memberships \
         WHERE organization_id = ANY($1)",
    )
    .bind(workspaces)
    .fetch_all(&mut *connection)
    .await
    .expect("workspace memberships")
    .into_iter()
    .map(
        |(workspace, account, enabled, role, role_id)| WorkspaceMember {
            workspace: number(workspace),
            account: number(account),
            enabled,
            role: role_of(&role),
            role_id: number(role_id),
        },
    )
    .collect();
    world.spaces = sqlx::query_as::<_, (Uuid, Uuid, String, String, bool)>(
        "SELECT id, organization_id, kind, visibility, archived_at IS NOT NULL FROM projects \
         WHERE organization_id = ANY($1)",
    )
    .bind(workspaces)
    .fetch_all(&mut *connection)
    .await
    .expect("spaces")
    .into_iter()
    .map(|(id, workspace, kind, visibility, archived)| Space {
        id: number(id),
        workspace: number(workspace),
        kind: match kind.as_str() {
            "standard" => SpaceKind::Standard,
            "team" => SpaceKind::Team,
            "personal" => SpaceKind::Personal,
            "workspace" => SpaceKind::Workspace,
            other => panic!("a kind of space the model doesn't know: {other}"),
        },
        open: visibility == "workspace",
        archived,
    })
    .collect();
    world.space_members = sqlx::query_as::<_, (Uuid, Uuid, bool, String, Uuid)>(
        "SELECT project_id, actor_id, enabled, role, role_id FROM project_memberships \
         WHERE workspace_id = ANY($1)",
    )
    .bind(workspaces)
    .fetch_all(&mut *connection)
    .await
    .expect("seats in spaces")
    .into_iter()
    .map(|(space, account, enabled, role, role_id)| SpaceMember {
        space: number(space),
        account: number(account),
        enabled,
        role: role_of(&role),
        role_id: number(role_id),
    })
    .collect();
    world.group_roles = sqlx::query_as::<_, (Uuid, Uuid, Uuid)>(
        "SELECT given.space_id, member.account_id, given.role_id FROM role_grants given \
         JOIN account_groups grp ON grp.id = given.group_id AND grp.archived_at IS NULL \
         JOIN account_group_members member ON member.group_id = given.group_id \
         WHERE given.workspace_id = ANY($1)",
    )
    .bind(workspaces)
    .fetch_all(&mut *connection)
    .await
    .expect("groups' roles in spaces")
    .into_iter()
    .map(|(space, account, role_id)| GroupRole {
        space: number(space),
        account: number(account),
        role_id: number(role_id),
    })
    .collect();
    world.conversations = sqlx::query_as::<
        _,
        (
            Uuid,
            String,
            Option<Uuid>,
            Option<Uuid>,
            Uuid,
            String,
            bool,
            Option<String>,
            Option<Uuid>,
        ),
    >(
        "SELECT id, kind, parent_channel_id, project_id, workspace_id, visibility, kept, \
                subject_kind, subject_id \
         FROM conversations WHERE id = ANY($1)",
    )
    .bind(&conversations)
    .fetch_all(&mut *connection)
    .await
    .expect("conversations")
    .into_iter()
    .map(
        |(id, kind, parent, space, workspace, visibility, kept, subject_kind, subject_id)| {
            Conversation {
                id: number(id),
                kind: kind_of(&kind),
                parent: parent.map(number),
                space: space.map(number),
                workspace: number(workspace),
                reach: match visibility.as_str() {
                    "project" => Reach::Space,
                    "members" => Reach::Members,
                    "subject" => Reach::Subject,
                    other => panic!("a reach the model doesn't know: {other}"),
                },
                kept,
                subject: subject_kind
                    .zip(subject_id)
                    .map(|(kind, id)| (subject_of(&kind), number(id))),
            }
        },
    )
    .collect();
    world.seats = sqlx::query_as::<_, (Uuid, Uuid)>(
        "SELECT conversation_id, actor_id FROM conversation_members WHERE conversation_id = ANY($1)",
    )
    .bind(&conversations)
    .fetch_all(&mut *connection)
    .await
    .expect("seats in conversations")
    .into_iter()
    .map(|(conversation, account)| Seat {
        conversation: number(conversation),
        account: number(account),
    })
    .collect();
    world.places = sqlx::query_as::<_, (Uuid, Option<Uuid>, bool)>(
        "SELECT thing_id, parent_id, restricted FROM doc_places WHERE workspace_id = ANY($1)",
    )
    .bind(workspaces)
    .fetch_all(&mut *connection)
    .await
    .expect("places")
    .into_iter()
    .map(|(thing, parent, restricted)| Place {
        thing: number(thing),
        parent: parent.map(number),
        restricted,
    })
    .collect();
    world.grants = sqlx::query_as::<_, (Uuid, Uuid, Uuid, String, String, bool)>(
        "SELECT thing_id, workspace_id, grantee_account_id, thing_kind, level, \
                revoked_at IS NULL AND (expires_at IS NULL OR expires_at > now()) \
         FROM thing_grants WHERE workspace_id = ANY($1) AND grantee_account_id IS NOT NULL",
    )
    .bind(workspaces)
    .fetch_all(&mut *connection)
    .await
    .expect("shares")
    .into_iter()
    .map(|(thing, workspace, account, kind, level, live)| Grant {
        thing: number(thing),
        workspace: number(workspace),
        account: number(account),
        page: kind == "page",
        comments: matches!(level.as_str(), "comment" | "edit"),
        live,
    })
    .collect();
    world.pages = sqlx::query_as::<_, (Uuid, Uuid, Option<String>, Option<Uuid>)>(
        "SELECT id, project_id, memory_for_kind, memory_for_id FROM project_pages WHERE workspace_id = ANY($1)",
    )
    .bind(workspaces)
    .fetch_all(&mut *connection)
    .await
    .expect("pages")
    .into_iter()
    .map(|(id, space, memory_kind, memory_id)| Page {
        id: number(id),
        space: number(space),
        memory_of: memory_id
            .filter(|_| memory_kind.as_deref() == Some("conversation"))
            .map(number),
    })
    .collect();
    world.sheets = sqlx::query_as::<_, (Uuid, Uuid)>(
        "SELECT id, project_id FROM sheets WHERE workspace_id = ANY($1)",
    )
    .bind(workspaces)
    .fetch_all(&mut *connection)
    .await
    .expect("sheets")
    .into_iter()
    .map(|(id, space)| Sheet {
        id: number(id),
        space: number(space),
    })
    .collect();
    world.tasks = sqlx::query_as::<_, (Uuid, Uuid)>(
        "SELECT id, project_id FROM work_items WHERE workspace_id = ANY($1)",
    )
    .bind(workspaces)
    .fetch_all(&mut *connection)
    .await
    .expect("tasks")
    .into_iter()
    .map(|(id, space)| Task {
        id: number(id),
        space: number(space),
    })
    .collect();
    world.collections = sqlx::query_as::<_, (Uuid, bool)>(
        "SELECT id, acts_like_task FROM collections WHERE workspace_id = ANY($1)",
    )
    .bind(workspaces)
    .fetch_all(&mut *connection)
    .await
    .expect("collections")
    .into_iter()
    .map(|(id, like_tasks)| Collection {
        id: number(id),
        like_tasks,
    })
    .collect();
    world.records = sqlx::query_as::<_, (Uuid, Uuid, Uuid)>(
        "SELECT id, project_id, collection_id FROM collection_records WHERE workspace_id = ANY($1)",
    )
    .bind(workspaces)
    .fetch_all(&mut *connection)
    .await
    .expect("records")
    .into_iter()
    .map(|(id, space, collection)| Record {
        id: number(id),
        space: number(space),
        collection: number(collection),
    })
    .collect();
    world.whiteboards = sqlx::query_as::<_, (Uuid, Uuid, Uuid)>(
        "SELECT id, organization_id, project_id FROM whiteboards WHERE organization_id = ANY($1)",
    )
    .bind(workspaces)
    .fetch_all(&mut *connection)
    .await
    .expect("whiteboards")
    .into_iter()
    .map(|(id, workspace, space)| Whiteboard {
        id: number(id),
        workspace: number(workspace),
        space: number(space),
    })
    .collect();
    world.owners = sqlx::query_as::<_, (Uuid, Uuid)>(
        "SELECT id, owner_account_id FROM actors WHERE id = ANY($1) AND owner_account_id IS NOT NULL",
    )
    .bind((0..ACCOUNTS).map(account).collect::<Vec<_>>())
    .fetch_all(&mut *connection)
    .await
    .expect("owners")
    .into_iter()
    .map(|(id, owner)| Owner {
        account: number(id),
        owner: number(owner),
    })
    .collect();
    world.knowledge_readers = sqlx::query_as::<_, (Uuid, Uuid, Uuid)>(
        "SELECT workspace_id, owner_id, reader_id FROM knowledge_readers WHERE workspace_id = ANY($1)",
    )
    .bind(workspaces)
    .fetch_all(&mut *connection)
    .await
    .expect("knowledge readers")
    .into_iter()
    .map(|(workspace, owner, reader)| KnowledgeReader {
        workspace: number(workspace),
        owner: number(owner),
        reader: number(reader),
    })
    .collect();
    world
}

fn subject_of(kind: &str) -> Subject {
    match kind {
        "page" => Subject::Page,
        "sheet" => Subject::Sheet,
        "task" => Subject::Task,
        "record" => Subject::Record,
        "whiteboard" => Subject::Whiteboard,
        _ => Subject::Unknown,
    }
}

/// The kinds each thing's id is asked about under: its own, or with
/// `others` the kinds it isn't as well.
fn subjects(known: &Known, others: bool) -> (Vec<String>, Vec<Uuid>) {
    let mut kinds = Vec::new();
    let mut ids = Vec::new();
    for thing in &known.things {
        let asked: &[&str] = if others {
            &[thing.kind, "page", "task", "file"]
        } else {
            &[thing.kind]
        };
        for kind in asked.iter().copied() {
            if matches!(kind, "folder" | "collection") {
                continue;
            }
            if kinds
                .iter()
                .zip(&ids)
                .any(|(known, id)| known == kind && *id == thing.id)
            {
                continue;
            }
            kinds.push(kind.to_owned());
            ids.push(thing.id);
        }
    }
    (kinds, ids)
}

/// Collects what was asked and where the two answers differed.
struct Asking<'a> {
    found: Vec<Disagreement>,
    tally: &'a mut Tally,
}

impl Asking<'_> {
    fn compare(&mut self, asked: &str, about: String, viewer: Uuid, database: bool, model: bool) {
        self.tally.answer(asked, model);
        if database != model {
            self.found.push(Disagreement {
                asked: asked.to_owned(),
                about,
                viewer,
                database,
                model,
            });
        }
    }
}

/// The access functions asked with no scope set, as a query that names its
/// viewer asks them: every thing, for each of the world's viewers.
async fn unscoped(
    connection: &mut PgConnection,
    world: &World,
    known: &Known,
    viewers: &[Uuid],
    tally: &mut Tally,
) -> Vec<Disagreement> {
    let mut asking = Asking {
        found: Vec::new(),
        tally,
    };
    let first = &viewers[..1];

    for (space, viewer, readable) in sqlx::query_as::<_, (Uuid, Uuid, bool)>(
        "SELECT space.id, viewer.id, space_readable_by(space.id, viewer.id) \
         FROM projects space CROSS JOIN unnest($2::uuid[]) AS viewer(id) \
         WHERE space.organization_id = ANY($1)",
    )
    .bind(&known.workspaces)
    .bind(viewers)
    .fetch_all(&mut *connection)
    .await
    .expect("ask about spaces")
    {
        let model = world.reads_space(number(space), number(viewer));
        asking.compare(
            "space_readable_by",
            format!("space {space}"),
            viewer,
            readable,
            model,
        );
    }
    // The same rule for a whole workspace at once, which lists use.
    for (workspace, viewer, listed) in sqlx::query_as::<_, (Uuid, Uuid, Vec<Uuid>)>(
        "SELECT workspace.id, viewer.id, ARRAY(SELECT spaces_readable_by(viewer.id, workspace.id)) \
         FROM unnest($1::uuid[]) AS workspace(id) CROSS JOIN unnest($2::uuid[]) AS viewer(id)",
    )
    .bind(&known.workspaces)
    .bind(viewers)
    .fetch_all(&mut *connection)
    .await
    .expect("list spaces")
    {
        for space in world
            .spaces
            .iter()
            .filter(|space| space.workspace == number(workspace))
        {
            let id = Uuid::from_u128(space.id);
            let model = world.reads_space(space.id, number(viewer));
            asking.compare(
                "spaces_readable_by",
                format!("space {id}"),
                viewer,
                listed.contains(&id),
                model,
            );
        }
    }

    let conversations = known
        .conversations
        .iter()
        .map(|conversation| conversation.id)
        .collect::<Vec<_>>();
    for (conversation, viewer, visible) in sqlx::query_as::<_, (Uuid, Uuid, bool)>(
        "SELECT conversation.id, viewer.id, conversation_visible_to(conversation.id, viewer.id) \
         FROM unnest($1::uuid[]) AS conversation(id) CROSS JOIN unnest($2::uuid[]) AS viewer(id)",
    )
    .bind(&conversations)
    .bind(viewers)
    .fetch_all(&mut *connection)
    .await
    .expect("ask about conversations")
    {
        let model = world.sees_conversation(number(conversation), number(viewer));
        let about = format!("conversation {conversation}");
        asking.compare("conversation_visible_to", about, viewer, visible, model);
    }
    // Its one-call wrapper, which must add nothing.
    for (conversation, viewer, readable) in sqlx::query_as::<_, (Uuid, Uuid, bool)>(
        "SELECT conversation.id, viewer.id, conversation_readable_by(conversation.id, viewer.id) \
         FROM unnest($1::uuid[]) AS conversation(id) CROSS JOIN unnest($2::uuid[]) AS viewer(id)",
    )
    .bind(&conversations)
    .bind(first)
    .fetch_all(&mut *connection)
    .await
    .expect("ask the wrapper about conversations")
    {
        let model = world.sees_conversation(number(conversation), number(viewer));
        let about = format!("conversation {conversation}");
        asking.compare("conversation_readable_by", about, viewer, readable, model);
    }

    // Each thing under its own kind for every viewer, and under kinds it
    // isn't for one.
    for (asked, others) in [(viewers, false), (first, true)] {
        let (kinds, ids) = subjects(known, others);
        for (kind, thing, viewer, visible, page) in
            sqlx::query_as::<_, (String, Uuid, Uuid, bool, Option<bool>)>(
                "SELECT thing.kind, thing.id, viewer.id, \
                        subject_visible_to(thing.kind, thing.id, viewer.id), \
                        CASE WHEN thing.kind = 'page' AND NOT $4 \
                             THEN page_visible_to(thing.id, viewer.id) END \
                 FROM unnest($1::text[], $2::uuid[]) AS thing(kind, id) \
                 CROSS JOIN unnest($3::uuid[]) AS viewer(id)",
            )
            .bind(&kinds)
            .bind(&ids)
            .bind(asked)
            .bind(others)
            .fetch_all(&mut *connection)
            .await
            .expect("ask about things")
        {
            let own = known
                .things
                .iter()
                .any(|known| known.id == thing && known.kind == kind);
            if others && own {
                continue;
            }
            let model = world.sees_subject(subject_of(&kind), number(thing), number(viewer));
            let about = format!("{kind} {thing}");
            let name = if own {
                format!("subject_visible_to {kind}")
            } else {
                "subject_visible_to under another kind".to_owned()
            };
            asking.compare(&name, about.clone(), viewer, visible, model);
            if let Some(page) = page {
                asking.compare("page_visible_to", about, viewer, page, model);
            }
        }
    }

    let things = known
        .things
        .iter()
        .map(|thing| thing.id)
        .collect::<Vec<_>>();
    for (thing, viewer, open) in sqlx::query_as::<_, (Uuid, Uuid, bool)>(
        "SELECT thing.id, viewer.id, doc_open_to(thing.id, viewer.id) \
         FROM unnest($1::uuid[]) AS thing(id) CROSS JOIN unnest($2::uuid[]) AS viewer(id)",
    )
    .bind(&things)
    .bind(viewers)
    .fetch_all(&mut *connection)
    .await
    .expect("ask about docs")
    {
        let model = world.doc_open(number(thing), number(viewer));
        asking.compare("doc_open_to", format!("doc {thing}"), viewer, open, model);
    }
    // The same rule for the whole tree at once, which the row rules use.
    for (viewer, hidden) in sqlx::query_as::<_, (Uuid, Vec<Uuid>)>(
        "SELECT viewer.id, ARRAY(SELECT doc_hidden(viewer.id)) FROM unnest($1::uuid[]) AS viewer(id)",
    )
    .bind(viewers)
    .fetch_all(&mut *connection)
    .await
    .expect("ask what is hidden")
    {
        for place in &world.places {
            let thing = Uuid::from_u128(place.thing);
            let model = world.doc_open(place.thing, number(viewer));
            asking.compare(
                "doc_hidden",
                format!("doc {thing}"),
                viewer,
                !hidden.contains(&thing),
                model,
            );
        }
    }
    // Knowledge notes, each against its own account.
    let (notes, workspaces, owners) = note_columns(known);
    for (note, viewer, open) in sqlx::query_as::<_, (Uuid, Uuid, bool)>(
        "SELECT note.id, viewer.id, knowledge_open_to(note.owner, note.workspace, viewer.id) \
         FROM unnest($1::uuid[], $2::uuid[], $3::uuid[]) AS note(id, workspace, owner) \
         CROSS JOIN unnest($4::uuid[]) AS viewer(id)",
    )
    .bind(&notes)
    .bind(&workspaces)
    .bind(&owners)
    .bind(viewers)
    .fetch_all(&mut *connection)
    .await
    .expect("ask about knowledge notes")
    {
        let (_, workspace, owner) = known
            .notes
            .iter()
            .find(|(id, _, _)| *id == note)
            .copied()
            .expect("a known note");
        let model = world.knowledge_open(number(workspace), number(owner), number(viewer));
        asking.compare(
            "knowledge_open_to",
            format!("knowledge note {note}"),
            viewer,
            open,
            model,
        );
    }
    asking.found
}

/// The known notes' ids, workspaces and owners, as three columns.
fn note_columns(known: &Known) -> (Vec<Uuid>, Vec<Uuid>, Vec<Uuid>) {
    let mut columns = (Vec::new(), Vec::new(), Vec::new());
    for (id, workspace, owner) in &known.notes {
        columns.0.push(*id);
        columns.1.push(*workspace);
        columns.2.push(*owner);
    }
    columns
}

/// The tables read the way the server reads them for one account, with
/// strict row rules on and a role they bind: what the rules show of each
/// table, and what the access functions answer from inside that scope.
#[allow(clippy::too_many_lines)]
async fn scoped(
    transaction: &mut Transaction<'_, Postgres>,
    plain_role: Option<&'static str>,
    world: &World,
    known: &Known,
    viewers: &[Uuid],
    tally: &mut Tally,
) -> Vec<Disagreement> {
    let mut asking = Asking {
        found: Vec::new(),
        tally,
    };
    if let Some(role) = plain_role {
        transaction
            .execute(format!("SET LOCAL ROLE {role}").as_str())
            .await
            .expect("take the plain role");
    }
    transaction
        .execute("SET LOCAL app.tenancy_strict = 'on'")
        .await
        .expect("strict row rules");
    let conversations = known
        .conversations
        .iter()
        .map(|conversation| conversation.id)
        .collect::<Vec<_>>();
    let (kinds, ids) = subjects(known, false);
    for viewer in viewers.iter().copied() {
        let account = number(viewer);
        // The scope the server gives a signed-in account: the workspaces
        // its membership is switched on in.
        let inside = world
            .workspace_members
            .iter()
            .filter(|member| member.account == account && member.enabled)
            .map(|member| member.workspace)
            .collect::<Vec<_>>();
        let scope = format!(
            "m:{viewer}|{}",
            inside
                .iter()
                .map(|workspace| Uuid::from_u128(*workspace).to_string())
                .collect::<Vec<_>>()
                .join(",")
        );
        sqlx::query("SELECT set_config('app.tenancy', $1, true)")
            .bind(&scope)
            .execute(&mut **transaction)
            .await
            .expect("take the account's scope");

        // What the row rules show of each table.
        let shown = sqlx::query_as::<_, (String, Uuid, Option<Uuid>)>(
            "SELECT 'conversations', id, NULL::uuid FROM conversations WHERE id = ANY($1) \
             UNION ALL SELECT 'messages', conversation_id, NULL FROM messages WHERE conversation_id = ANY($1) \
             UNION ALL SELECT 'conversation_members', conversation_id, actor_id FROM conversation_members \
                       WHERE conversation_id = ANY($1) \
             UNION ALL SELECT 'projects', id, NULL FROM projects WHERE organization_id = ANY($2) \
             UNION ALL SELECT 'project_pages', id, NULL FROM project_pages WHERE workspace_id = ANY($2) \
             UNION ALL SELECT 'sheets', id, NULL FROM sheets WHERE workspace_id = ANY($2) \
             UNION ALL SELECT 'whiteboards', id, NULL FROM whiteboards WHERE organization_id = ANY($2) \
             UNION ALL SELECT 'collections', id, NULL FROM collections WHERE workspace_id = ANY($2) \
             UNION ALL SELECT 'collection_records', id, NULL FROM collection_records WHERE workspace_id = ANY($2) \
             UNION ALL SELECT 'doc_folders', id, NULL FROM doc_folders WHERE workspace_id = ANY($2) \
             UNION ALL SELECT 'knowledge_notes', id, NULL FROM knowledge_notes WHERE workspace_id = ANY($2) ",
        )
        .bind(&conversations)
        .bind(&known.workspaces)
        .fetch_all(&mut **transaction)
        .await
        .expect("read the tables in the account's scope")
        .into_iter()
        .collect::<BTreeSet<_>>();
        let is_shown = |table: &str, id: Id, also: Option<Id>| {
            shown.contains(&(
                table.to_owned(),
                Uuid::from_u128(id),
                also.map(Uuid::from_u128),
            ))
        };
        // The world as this scope shows it. The functions read tables,
        // and inside a scope a table shows only the scope's rows: a
        // conversation of another workspace isn't there to be the one a
        // memory page is read with, and a folder of another workspace
        // isn't there to restrict what was put under it. (The app keeps a
        // page with its conversation and a doc with its folder, in one
        // space; a world may not.)
        let mut shown = world.clone();
        shown.conversations.retain(|conversation| {
            world.row_shown(
                account,
                &inside,
                Row {
                    workspace: conversation.workspace,
                    conversation: Some(conversation.id),
                    docs: &[],
                },
            )
        });
        shown.places.retain(|place| {
            known
                .things
                .iter()
                .find(|thing| number(thing.id) == place.thing)
                .is_none_or(|thing| inside.contains(&number(thing.workspace)))
        });
        shown
            .grants
            .retain(|grant| inside.contains(&grant.workspace));
        let shown = shown;
        for conversation in &world.conversations {
            let row = Row {
                workspace: conversation.workspace,
                conversation: Some(conversation.id),
                docs: &[],
            };
            let allowed = world.row_shown(account, &inside, row);
            let about = format!("conversation {}", Uuid::from_u128(conversation.id));
            let needed = allowed && world.sees_conversation(conversation.id, account);
            for table in ["conversations", "messages"] {
                let database = is_shown(table, conversation.id, None);
                // Never a row the rule doesn't allow, and always the rows
                // of a conversation the account sees. Between the two the
                // rule may show a row or not.
                let model = if needed {
                    true
                } else if allowed {
                    database
                } else {
                    false
                };
                asking.compare(
                    &format!("rows of {table} shown"),
                    about.clone(),
                    viewer,
                    database,
                    model,
                );
            }
        }
        for seat in &world.seats {
            let Some(conversation) = world
                .conversations
                .iter()
                .find(|known| known.id == seat.conversation)
            else {
                continue;
            };
            let allowed = world.row_shown(
                account,
                &inside,
                Row {
                    workspace: conversation.workspace,
                    conversation: Some(conversation.id),
                    docs: &[],
                },
            );
            let database = is_shown(
                "conversation_members",
                seat.conversation,
                Some(seat.account),
            );
            asking.compare(
                "rows of conversation_members shown",
                format!(
                    "seat of {} in {}",
                    Uuid::from_u128(seat.account),
                    Uuid::from_u128(seat.conversation)
                ),
                viewer,
                database,
                allowed && database,
            );
        }
        for space in &world.spaces {
            asking.compare(
                "rows of projects shown",
                format!("space {}", Uuid::from_u128(space.id)),
                viewer,
                is_shown("projects", space.id, None),
                inside.contains(&space.workspace),
            );
        }
        let workspace_of = |space: Id| {
            world
                .spaces
                .iter()
                .find(|known| known.id == space)
                .map_or(0, |space| space.workspace)
        };
        let mut docs = Vec::new();
        docs.extend(
            world
                .pages
                .iter()
                .map(|page| ("project_pages", page.id, workspace_of(page.space), None)),
        );
        docs.extend(
            world
                .sheets
                .iter()
                .map(|sheet| ("sheets", sheet.id, workspace_of(sheet.space), None)),
        );
        docs.extend(
            world
                .whiteboards
                .iter()
                .map(|board| ("whiteboards", board.id, board.workspace, None)),
        );
        docs.extend(world.records.iter().map(|record| {
            (
                "collection_records",
                record.id,
                workspace_of(record.space),
                Some(record.collection),
            )
        }));
        for thing in &known.things {
            if matches!(thing.kind, "collection" | "folder") {
                let table = if thing.kind == "folder" {
                    "doc_folders"
                } else {
                    "collections"
                };
                docs.push((table, number(thing.id), number(thing.workspace), None));
            }
        }
        for (table, id, workspace, collection) in docs {
            let inside_docs =
                collection.map_or_else(|| vec![id], |collection| vec![collection, id]);
            let model = shown.row_shown(
                account,
                &inside,
                Row {
                    workspace,
                    conversation: None,
                    docs: &inside_docs,
                },
            );
            asking.compare(
                &format!("rows of {table} shown"),
                format!("{table} {}", Uuid::from_u128(id)),
                viewer,
                is_shown(table, id, None),
                model,
            );
        }

        // A note shows where it is open to the account; a reader row to the
        // reader, the account it opens and that account's owner.
        for (note, workspace, owner) in &known.notes {
            let (workspace, owner) = (number(*workspace), number(*owner));
            asking.compare(
                "rows of knowledge_notes shown",
                format!("knowledge note {note}"),
                viewer,
                is_shown("knowledge_notes", number(*note), None),
                inside.contains(&workspace) && world.knowledge_open(workspace, owner, account),
            );
        }
        let readers_shown = sqlx::query_as::<_, (Uuid, Uuid, Uuid)>(
            "SELECT workspace_id, owner_id, reader_id FROM knowledge_readers \
             WHERE workspace_id = ANY($1)",
        )
        .bind(&known.workspaces)
        .fetch_all(&mut **transaction)
        .await
        .expect("read knowledge readers in the account's scope")
        .into_iter()
        .collect::<BTreeSet<_>>();
        for reader in &world.knowledge_readers {
            let model = inside.contains(&reader.workspace)
                && (reader.reader == account
                    || reader.owner == account
                    || world
                        .owners
                        .iter()
                        .any(|known| known.account == reader.owner && known.owner == account));
            let database = readers_shown.contains(&(
                Uuid::from_u128(reader.workspace),
                Uuid::from_u128(reader.owner),
                Uuid::from_u128(reader.reader),
            ));
            asking.compare(
                "rows of knowledge_readers shown",
                format!(
                    "reader {} of {} in {}",
                    Uuid::from_u128(reader.reader),
                    Uuid::from_u128(reader.owner),
                    Uuid::from_u128(reader.workspace)
                ),
                viewer,
                database,
                model,
            );
        }

        // What the access functions answer from inside the scope: what the
        // model says of the world the scope shows.
        let visible = sqlx::query_scalar::<_, Uuid>(
            "SELECT id FROM conversations WHERE id = ANY($1) AND conversation_visible_to(id, $2)",
        )
        .bind(&conversations)
        .bind(viewer)
        .fetch_all(&mut **transaction)
        .await
        .expect("list conversations in the account's scope")
        .into_iter()
        .collect::<BTreeSet<_>>();
        for conversation in &world.conversations {
            let model = shown.sees_conversation(conversation.id, account);
            asking.compare(
                "conversations listed in scope",
                format!("conversation {}", Uuid::from_u128(conversation.id)),
                viewer,
                visible.contains(&Uuid::from_u128(conversation.id)),
                model,
            );
        }
        let readable = sqlx::query_scalar::<_, Uuid>(
            "SELECT id FROM projects WHERE organization_id = ANY($1) AND space_readable_by(id, $2)",
        )
        .bind(&known.workspaces)
        .bind(viewer)
        .fetch_all(&mut **transaction)
        .await
        .expect("list spaces in the account's scope")
        .into_iter()
        .collect::<BTreeSet<_>>();
        for space in &world.spaces {
            asking.compare(
                "spaces listed in scope",
                format!("space {}", Uuid::from_u128(space.id)),
                viewer,
                readable.contains(&Uuid::from_u128(space.id)),
                world.reads_space(space.id, account),
            );
        }
        let seen = sqlx::query_as::<_, (String, Uuid)>(
            "SELECT thing.kind, thing.id FROM unnest($1::text[], $2::uuid[]) AS thing(kind, id) \
             WHERE subject_visible_to(thing.kind, thing.id, $3)",
        )
        .bind(&kinds)
        .bind(&ids)
        .bind(viewer)
        .fetch_all(&mut **transaction)
        .await
        .expect("list things in the account's scope")
        .into_iter()
        .collect::<BTreeSet<_>>();
        for (kind, thing) in kinds.iter().zip(&ids) {
            asking.compare(
                "things seen in scope",
                format!("{kind} {thing}"),
                viewer,
                seen.contains(&(kind.clone(), *thing)),
                shown.sees_subject(subject_of(kind), number(*thing), account),
            );
        }
    }
    asking.found
}
