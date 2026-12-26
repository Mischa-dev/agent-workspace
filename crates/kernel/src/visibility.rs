//! Who can see what: spaces, conversations, docs, the things comments hang
//! off and the knowledge notes an account keeps, worked out a second way.
//!
//! The server doesn't decide visibility with this. PostgreSQL does, in the
//! access functions a query can join (`space_readable_by`,
//! `conversation_visible_to`, `subject_visible_to`, `doc_open_to`) and in
//! the row rules under them. Those are SQL that later migrations rewrite,
//! and a rewrite that drops a clause still compiles and still passes every
//! test that doesn't happen to stand in the gap.
//!
//! This is the same rule as one pure function of the rows those functions
//! read. `World` is those rows; its methods say who sees what. The server's
//! visibility oracle (`tests/integration/awd243_visibility_oracle.rs`) makes
//! thousands of worlds in a real database, reads each back into a `World`,
//! and fails when PostgreSQL and this disagree about any pair of a thing
//! and an account. `tests/visibility.rs` checks what people rely on (nobody
//! reads a DM they aren't in, whatever role they hold) on worlds the
//! database would never let exist as well.
//!
//! When a rule changes on purpose, it changes here and in a migration, in
//! the same pull request, and the oracle says whether the two agree.

use crate::{
    permissions::{Permission, PermissionSet},
    roles::MembershipRole,
};

/// A row's id. The database's are UUIDs; any number that names one row
/// does.
pub type Id = u128;

/// The workspace DMs and groups are stored under: they belong to their
/// participants, not to a workspace (`direct_scope_id()`).
pub const DIRECT: Id = 0x0000_0000_0000_7000_8000_0000_0000_d1ec;

/// How deep a doc tree is followed before it is taken for a loop and closed.
pub const DEEPEST_PLACE: usize = 64;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Account {
    pub id: Id,
    pub active: bool,
}

/// A workspace's role as a membership names it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Role {
    pub id: Id,
    /// Someone from outside: only what they are added to.
    pub guest: bool,
    /// The built-in owner role, which holds everything by being held, so
    /// its stored permissions are never read.
    pub owner: bool,
    pub permissions: PermissionSet,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WorkspaceMember {
    pub workspace: Id,
    pub account: Id,
    pub enabled: bool,
    pub role: MembershipRole,
    pub role_id: Id,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SpaceKind {
    /// A project.
    Standard,
    Team,
    Personal,
    /// The workspace's own space, which everyone in the workspace is in.
    Workspace,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Space {
    pub id: Id,
    pub workspace: Id,
    pub kind: SpaceKind,
    /// Open to the workspace, not only to its members.
    pub open: bool,
    pub archived: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SpaceMember {
    pub space: Id,
    pub account: Id,
    pub enabled: bool,
    pub role: MembershipRole,
    pub role_id: Id,
}

/// A role an account has in a space through a group it is in: one row for
/// each group given a role there, archived groups left out.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GroupRole {
    pub space: Id,
    pub account: Id,
    pub role_id: Id,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ConversationKind {
    Channel,
    Thread,
    Dm,
    Group,
    Comments,
}

/// Who a conversation is for.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Reach {
    /// Everyone who reads its space.
    Space,
    /// The accounts in it.
    Members,
    /// Whoever sees the thing it is about.
    Subject,
}

/// A kind of thing comments hang off.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Subject {
    Page,
    Sheet,
    Task,
    Record,
    Whiteboard,
    /// A kind nobody has said who sees: closed.
    Unknown,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Conversation {
    pub id: Id,
    pub kind: ConversationKind,
    /// The conversation a thread hangs off.
    pub parent: Option<Id>,
    pub space: Option<Id>,
    pub workspace: Id,
    pub reach: Reach,
    /// A DM or group a workspace keeps: it ends with membership there.
    pub kept: bool,
    pub subject: Option<(Subject, Id)>,
}

/// An account in a conversation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Seat {
    pub conversation: Id,
    pub account: Id,
}

/// Where a doc sits in its space's tree.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Place {
    pub thing: Id,
    pub parent: Option<Id>,
    /// Only the accounts it, or something inside it on the way down, was
    /// shared with.
    pub restricted: bool,
}

/// A thing shared with one account.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Grant {
    pub thing: Id,
    pub workspace: Id,
    pub account: Id,
    /// Whether the thing is a page.
    pub page: bool,
    /// To comment or edit, not only to see.
    pub comments: bool,
    /// Neither revoked nor run out.
    pub live: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Page {
    pub id: Id,
    pub space: Id,
    /// The conversation it is the memory of, which it is read with.
    pub memory_of: Option<Id>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Sheet {
    pub id: Id,
    pub space: Id,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Task {
    pub id: Id,
    pub space: Id,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Collection {
    pub id: Id,
    /// Its records are tasks, seen by who sees tasks.
    pub like_tasks: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Record {
    pub id: Id,
    pub space: Id,
    pub collection: Id,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Whiteboard {
    pub id: Id,
    pub workspace: Id,
    pub space: Id,
}

/// An agent or app and the person who owns it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Owner {
    pub account: Id,
    pub owner: Id,
}

/// An account let another read its knowledge notes in a workspace.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct KnowledgeReader {
    pub workspace: Id,
    /// Whose notes.
    pub owner: Id,
    pub reader: Id,
}

/// One row of a table as the row rules see it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Row<'a> {
    /// The workspace the row carries, `DIRECT` for a DM's or group's.
    pub workspace: Id,
    /// The conversation it belongs to, if its table names one.
    pub conversation: Option<Id>,
    /// The docs it is or sits in: a page is itself, a record is its
    /// collection and itself.
    pub docs: &'a [Id],
}

/// The rows the access functions read.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct World {
    pub accounts: Vec<Account>,
    pub roles: Vec<Role>,
    pub workspace_members: Vec<WorkspaceMember>,
    pub spaces: Vec<Space>,
    pub space_members: Vec<SpaceMember>,
    pub group_roles: Vec<GroupRole>,
    pub conversations: Vec<Conversation>,
    pub seats: Vec<Seat>,
    pub places: Vec<Place>,
    pub grants: Vec<Grant>,
    pub pages: Vec<Page>,
    pub sheets: Vec<Sheet>,
    pub tasks: Vec<Task>,
    pub collections: Vec<Collection>,
    pub records: Vec<Record>,
    pub whiteboards: Vec<Whiteboard>,
    pub owners: Vec<Owner>,
    pub knowledge_readers: Vec<KnowledgeReader>,
}

impl World {
    // The rows, by what names them.

    fn active(&self, account: Id) -> bool {
        self.accounts
            .iter()
            .any(|known| known.id == account && known.active)
    }

    fn workspace_member(&self, workspace: Id, account: Id) -> Option<&WorkspaceMember> {
        self.workspace_members
            .iter()
            .find(|member| member.workspace == workspace && member.account == account)
    }

    /// In the workspace now: a membership that is switched on.
    fn in_workspace(&self, workspace: Id, account: Id) -> Option<&WorkspaceMember> {
        self.workspace_member(workspace, account)
            .filter(|member| member.enabled)
    }

    /// A space that exists and isn't archived.
    fn live_space(&self, space: Id) -> Option<&Space> {
        self.spaces
            .iter()
            .find(|known| known.id == space && !known.archived)
    }

    /// A seat in the space that is switched on.
    fn seat_in_space(&self, space: Id, account: Id) -> Option<&SpaceMember> {
        self.space_members
            .iter()
            .find(|member| member.space == space && member.account == account && member.enabled)
    }

    fn conversation(&self, conversation: Id) -> Option<&Conversation> {
        self.conversations
            .iter()
            .find(|known| known.id == conversation)
    }

    fn sits_in(&self, conversation: Id, account: Id) -> bool {
        self.seats
            .iter()
            .any(|seat| seat.conversation == conversation && seat.account == account)
    }

    fn role(&self, role: Id) -> Option<&Role> {
        self.roles.iter().find(|known| known.id == role)
    }

    // Roles.

    /// Whether a membership with the built-in role `role`, held through the
    /// workspace's role `role_id`, allows `permission`: never more than the
    /// built-in role does, and, for all but owners, only what the
    /// workspace's role keeps ticked (`role_allows`). The database also
    /// lets every role keep the permissions marked required; the two asked
    /// about here (browsing spaces, seeing tasks) aren't, so that clause has
    /// nothing to decide and is left out.
    fn allows(&self, role: MembershipRole, role_id: Id, permission: Permission) -> bool {
        PermissionSet::built_in(role).contains(permission)
            && (role == MembershipRole::Owner
                || self
                    .role(role_id)
                    .is_some_and(|held| !held.owner && held.permissions.contains(permission)))
    }

    /// Whether the account's membership of the workspace, on or off, is as a
    /// guest.
    fn guest_of(&self, workspace: Id, account: Id) -> bool {
        self.workspace_member(workspace, account)
            .and_then(|member| self.role(member.role_id))
            .is_some_and(|role| role.guest)
    }

    // Spaces.

    /// A member of the space in every sense: an account that can sign in,
    /// in the workspace, with a seat in the space, which isn't archived
    /// (`subject_space_member`).
    fn member_of(&self, space: Id, account: Id) -> bool {
        self.active(account)
            && self.live_space(space).is_some_and(|space| {
                self.in_workspace(space.workspace, account).is_some()
                    && self.seat_in_space(space.id, account).is_some()
            })
    }

    /// Whether the account reads the space: it may open it, and is shown it
    /// in lists (`space_readable_by`, and `spaces_readable_by` for the whole
    /// list).
    ///
    /// Its members do. Everyone in the workspace reads the workspace's own
    /// space, except guests, who are only where they were added. An open
    /// project or team space is read by everyone in the workspace whose
    /// role may browse spaces. Nobody reads an archived space, and nobody
    /// reads anything while their account or their membership of the
    /// workspace is switched off.
    pub fn reads_space(&self, space: Id, account: Id) -> bool {
        let Some(space) = self.live_space(space) else {
            return false;
        };
        let Some(member) = self.in_workspace(space.workspace, account) else {
            return false;
        };
        if !self.active(account) {
            return false;
        }
        self.seat_in_space(space.id, account).is_some()
            || match space.kind {
                SpaceKind::Workspace => !self.guest_of(space.workspace, account),
                SpaceKind::Standard | SpaceKind::Team => {
                    space.open && self.allows(member.role, member.role_id, Permission::SpacesBrowse)
                }
                SpaceKind::Personal => false,
            }
    }

    /// Whether the account reads the space's channels, as far as the space
    /// goes (the channel's own reach comes after).
    ///
    /// It differs from reading the space in two places, both on purpose. A
    /// run's own worker account has a seat in its space and no workspace
    /// membership at all, and reads the channels it works in; only a
    /// membership that is switched off shuts a seat out. And a guest is
    /// "in" the workspace's own space for the channels they were added to
    /// there, though they don't read the space itself.
    fn reads_channels_in(&self, space: &Space, account: Id) -> bool {
        let membership = self.workspace_member(space.workspace, account);
        let seated = self.seat_in_space(space.id, account).is_some()
            && membership.is_none_or(|member| member.enabled);
        let as_workspace = membership
            .filter(|member| member.enabled)
            .is_some_and(|member| match space.kind {
                SpaceKind::Workspace => true,
                SpaceKind::Standard | SpaceKind::Team => {
                    space.open && self.allows(member.role, member.role_id, Permission::SpacesBrowse)
                }
                SpaceKind::Personal => false,
            });
        seated || as_workspace
    }

    // Conversations.

    /// Whether the account sees the conversation (`conversation_visible_to`).
    ///
    /// A thread is seen exactly as the conversation it hangs off. Comments
    /// are seen by whoever sees the thing they are about. A DM or group is
    /// seen by the accounts in it and nobody else, whatever role they hold;
    /// one a workspace keeps also ends with membership of that workspace. A
    /// channel is seen by who reads its space's channels: all of them when
    /// the channel is for the space, except guests, and otherwise only the
    /// accounts in it.
    pub fn sees_conversation(&self, conversation: Id, viewer: Id) -> bool {
        self.sees_conversation_within(conversation, viewer, DEEPEST_PLACE)
    }

    /// `more` is how many more conversations may be followed through memory
    /// pages; a loop of them is closed.
    fn sees_conversation_within(&self, conversation: Id, viewer: Id, more: usize) -> bool {
        let Some(own) = self.conversation(conversation) else {
            return false;
        };
        let root = own
            .parent
            .and_then(|parent| self.conversation(parent))
            .unwrap_or(own);
        if root.reach == Reach::Subject {
            return root
                .subject
                .is_some_and(|(kind, id)| self.sees_subject_within(kind, id, viewer, more));
        }
        if !self.active(viewer) {
            return false;
        }
        match root.kind {
            ConversationKind::Dm | ConversationKind::Group => {
                self.sits_in(root.id, viewer)
                    && (!root.kept || self.in_workspace(own.workspace, viewer).is_some())
            }
            ConversationKind::Channel | ConversationKind::Thread | ConversationKind::Comments => {
                own.space
                    .and_then(|space| self.live_space(space))
                    .is_some_and(|space| self.reads_channels_in(space, viewer))
                    && ((root.reach == Reach::Space && !self.guest_of(own.workspace, viewer))
                        || self.sits_in(root.id, viewer))
            }
        }
    }

    // Things comments hang off.

    /// Whether the account sees the thing (`subject_visible_to`, and for a
    /// page `page_visible_to`).
    ///
    /// Each takes being a member of its space, and a doc must also be open
    /// to the account where it sits. Tasks, and records of a collection that
    /// acts like tasks, take a role that may see tasks. A page that is a
    /// conversation's memory is read with that conversation; any other page
    /// is also seen by someone outside the space it was shared with to
    /// comment or edit, while they are in the workspace.
    pub fn sees_subject(&self, kind: Subject, id: Id, viewer: Id) -> bool {
        self.sees_subject_within(kind, id, viewer, DEEPEST_PLACE)
    }

    fn sees_subject_within(&self, kind: Subject, id: Id, viewer: Id, more: usize) -> bool {
        match kind {
            Subject::Page => self
                .pages
                .iter()
                .find(|page| page.id == id)
                .is_some_and(|page| {
                    let in_space = self.member_of(page.space, viewer)
                        && page.memory_of.is_none_or(|conversation| {
                            more > 0
                                && self.sees_conversation_within(conversation, viewer, more - 1)
                        });
                    let shared =
                        page.memory_of.is_none() && self.shared_to_comment(page.id, viewer);
                    (in_space || shared) && self.doc_open(page.id, viewer)
                }),
            Subject::Sheet => {
                self.sheets
                    .iter()
                    .find(|sheet| sheet.id == id)
                    .is_some_and(|sheet| {
                        self.member_of(sheet.space, viewer) && self.doc_open(sheet.id, viewer)
                    })
            }
            Subject::Task => self
                .tasks
                .iter()
                .find(|task| task.id == id)
                .is_some_and(|task| {
                    self.member_of(task.space, viewer) && self.sees_tasks(task.space, viewer)
                }),
            Subject::Record => self
                .records
                .iter()
                .find(|record| record.id == id)
                .is_some_and(|record| {
                    self.collections
                        .iter()
                        .find(|collection| collection.id == record.collection)
                        .is_some_and(|collection| {
                            self.member_of(record.space, viewer)
                                && (!collection.like_tasks || self.sees_tasks(record.space, viewer))
                                && self.doc_open(collection.id, viewer)
                                && self.doc_open(record.id, viewer)
                        })
                }),
            Subject::Whiteboard => self
                .whiteboards
                .iter()
                .find(|board| board.id == id)
                .is_some_and(|board| {
                    self.active(viewer)
                        && self.in_workspace(board.workspace, viewer).is_some()
                        && self.live_space(board.space).is_some()
                        && self.seat_in_space(board.space, viewer).is_some()
                        && self.doc_open(board.id, viewer)
                }),
            Subject::Unknown => false,
        }
    }

    /// Whether the account's seat in the space is under a role that may see
    /// tasks, or it is in a group given such a role there
    /// (`space_seat_allows`). A run's own worker seat takes nothing from
    /// groups, and a group is never given the owner role's say.
    fn sees_tasks(&self, space: Id, account: Id) -> bool {
        self.seat_in_space(space, account).is_some_and(|seat| {
            self.allows(seat.role, seat.role_id, Permission::TasksView)
                || (seat.role != MembershipRole::Worker
                    && self.group_roles.iter().any(|given| {
                        given.space == space
                            && given.account == account
                            && self.role(given.role_id).is_some_and(|role| {
                                !role.owner && role.permissions.contains(Permission::TasksView)
                            })
                    }))
        })
    }

    /// Whether the page was shared with the account to comment or edit, and
    /// the account is still in the workspace that shared it.
    fn shared_to_comment(&self, page: Id, account: Id) -> bool {
        self.active(account)
            && self.grants.iter().any(|grant| {
                grant.page
                    && grant.thing == page
                    && grant.account == account
                    && grant.comments
                    && grant.live
                    && self.in_workspace(grant.workspace, account).is_some()
            })
    }

    // Docs.

    /// Whether a doc is open to the account where it sits (`doc_open_to`,
    /// and `doc_hidden` for the whole list).
    ///
    /// Going up from the doc, the first restricted place decides: open only
    /// if the account was given the doc, that place, or anything between
    /// them. With no restricted place above it a doc is open. A tree deeper
    /// than the app makes, or a loop with nothing restricted on it, is
    /// closed. The database keeps places a tree (a trigger refuses a loop,
    /// and a chain longer than half of what is followed here), because on a
    /// loop the answer would depend on where the walk started.
    pub fn doc_open(&self, thing: Id, account: Id) -> bool {
        let mut at = thing;
        let mut given = false;
        for _ in 0..DEEPEST_PLACE {
            let Some(place) = self.places.iter().find(|place| place.thing == at) else {
                return true;
            };
            given = given
                || self
                    .grants
                    .iter()
                    .any(|grant| grant.thing == at && grant.account == account && grant.live);
            if place.restricted {
                return given;
            }
            let Some(parent) = place.parent else {
                return true;
            };
            at = parent;
        }
        false
    }

    // Knowledge.

    /// Whether the account reads the knowledge notes `owner` keeps in the
    /// workspace (`knowledge_open_to`).
    ///
    /// The notes' own account does, the person who owns it when it is an
    /// agent or app, and the accounts it let in. Nobody else, whatever role
    /// they hold. Both must be able to sign in and be in the workspace now.
    pub fn knowledge_open(&self, workspace: Id, owner: Id, viewer: Id) -> bool {
        self.active(viewer)
            && self.in_workspace(workspace, viewer).is_some()
            && self.active(owner)
            && self.in_workspace(workspace, owner).is_some()
            && (owner == viewer
                || self
                    .owners
                    .iter()
                    .any(|known| known.account == owner && known.owner == viewer)
                || self.knowledge_readers.iter().any(|reader| {
                    reader.workspace == workspace
                        && reader.owner == owner
                        && reader.reader == viewer
                }))
    }

    // Rows.

    /// Whether a query run for `viewer`, who is in `workspaces`, is shown
    /// the row at all, before the query's own conditions: the row rules,
    /// the second net under the functions above.
    ///
    /// A row of a workspace is shown inside that workspace. A DM's or
    /// group's row is shown to the accounts in it (for a thread, in the
    /// conversation it hangs off). A doc's row is also hidden where the doc
    /// isn't open to the viewer.
    pub fn row_shown(&self, viewer: Id, workspaces: &[Id], row: Row<'_>) -> bool {
        let inside = if row.workspace == DIRECT {
            row.conversation.is_none_or(|conversation| {
                let root = self
                    .conversation(conversation)
                    .and_then(|own| own.parent)
                    .unwrap_or(conversation);
                self.sits_in(conversation, viewer) || self.sits_in(root, viewer)
            })
        } else {
            workspaces.contains(&row.workspace)
        };
        inside && row.docs.iter().all(|doc| self.doc_open(*doc, viewer))
    }
}

#[cfg(test)]
mod tests;
