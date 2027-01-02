//! What people rely on about who sees what, on generated worlds.
//!
//! The server's visibility oracle holds PostgreSQL to the model in
//! `src/visibility.rs`. These hold the model to the promises themselves:
//! nobody reads a DM they aren't in, a switched-off account sees nothing,
//! a guest sees only where they were added. A world here is any rows at all,
//! including ones the database would refuse (two memberships for one
//! account, a thread in another workspace than its channel, a doc tree that
//! loops), so a promise that holds here doesn't lean on a constraint.

use agent_workspace_kernel::{
    permissions::{Permission, PermissionSet},
    roles::MembershipRole,
    visibility::{
        Account, Collection, Conversation, ConversationKind, DIRECT, Grant, GroupRole, Id,
        KnowledgeReader, Owner, Page, Place, Reach, Record, Role, Row, Seat, Sheet, Space,
        SpaceKind, SpaceMember, Subject, Task, Whiteboard, WorkspaceMember, World,
    },
};
use proptest::prelude::*;

const ACCOUNTS: [Id; 4] = [1, 2, 3, 4];
const WORKSPACES: [Id; 2] = [10, 11];
const ROLES: [Id; 3] = [20, 21, 22];
const SPACES: [Id; 4] = [30, 31, 32, 33];
/// Two pages, a sheet, a task, a collection, a record of it, a whiteboard
/// and a folder.
const THINGS: [Id; 8] = [40, 41, 42, 43, 44, 45, 46, 47];
const CONVERSATIONS: [Id; 8] = [50, 51, 52, 53, 54, 55, 56, 57];

fn one_of(ids: &'static [Id]) -> impl Strategy<Value = Id> {
    proptest::sample::select(ids)
}

fn built_in() -> impl Strategy<Value = MembershipRole> {
    proptest::sample::select(MembershipRole::ALL.to_vec())
}

fn roles() -> impl Strategy<Value = Vec<Role>> {
    proptest::collection::vec(any::<(bool, bool, bool, bool)>(), ROLES.len()).prop_map(|rows| {
        rows.into_iter()
            .zip(ROLES)
            .map(|((guest, owner, browses, tasks), id)| {
                let mut permissions = PermissionSet::EMPTY;
                if browses {
                    permissions = permissions.with(Permission::SpacesBrowse);
                }
                if tasks {
                    permissions = permissions.with(Permission::TasksView);
                }
                Role {
                    id,
                    guest,
                    owner,
                    permissions,
                }
            })
            .collect()
    })
}

fn workspace_members() -> impl Strategy<Value = Vec<WorkspaceMember>> {
    proptest::collection::vec(
        (
            one_of(&WORKSPACES),
            one_of(&ACCOUNTS),
            // Mostly switched on, or little would be seen at all.
            proptest::bool::weighted(0.8),
            built_in(),
            one_of(&ROLES),
        ),
        0..8,
    )
    .prop_map(|rows| {
        rows.into_iter()
            .map(
                |(workspace, account, enabled, role, role_id)| WorkspaceMember {
                    workspace,
                    account,
                    enabled,
                    role,
                    role_id,
                },
            )
            .collect()
    })
}

fn spaces() -> impl Strategy<Value = Vec<Space>> {
    let kind = proptest::sample::select(vec![
        SpaceKind::Standard,
        SpaceKind::Team,
        SpaceKind::Personal,
        SpaceKind::Workspace,
    ]);
    proptest::collection::vec(
        (
            one_of(&WORKSPACES),
            kind,
            any::<bool>(),
            proptest::bool::weighted(0.2),
        ),
        SPACES.len(),
    )
    .prop_map(|rows| {
        rows.into_iter()
            .zip(SPACES)
            .map(|((workspace, kind, open, archived), id)| Space {
                id,
                workspace,
                kind,
                open,
                archived,
            })
            .collect()
    })
}

fn space_members() -> impl Strategy<Value = Vec<SpaceMember>> {
    proptest::collection::vec(
        (
            one_of(&SPACES),
            one_of(&ACCOUNTS),
            proptest::bool::weighted(0.8),
            built_in(),
            one_of(&ROLES),
        ),
        0..10,
    )
    .prop_map(|rows| {
        rows.into_iter()
            .map(|(space, account, enabled, role, role_id)| SpaceMember {
                space,
                account,
                enabled,
                role,
                role_id,
            })
            .collect()
    })
}

fn group_roles() -> impl Strategy<Value = Vec<GroupRole>> {
    proptest::collection::vec((one_of(&SPACES), one_of(&ACCOUNTS), one_of(&ROLES)), 0..4).prop_map(
        |rows| {
            rows.into_iter()
                .map(|(space, account, role_id)| GroupRole {
                    space,
                    account,
                    role_id,
                })
                .collect()
        },
    )
}

fn subject() -> impl Strategy<Value = Subject> {
    proptest::sample::select(vec![
        Subject::Page,
        Subject::Sheet,
        Subject::Task,
        Subject::Record,
        Subject::Whiteboard,
        Subject::Unknown,
    ])
}

fn conversations() -> impl Strategy<Value = Vec<Conversation>> {
    let kind = proptest::sample::select(vec![
        ConversationKind::Channel,
        ConversationKind::Thread,
        ConversationKind::Dm,
        ConversationKind::Group,
        ConversationKind::Comments,
    ]);
    let reach = proptest::sample::select(vec![Reach::Space, Reach::Members, Reach::Subject]);
    proptest::collection::vec(
        (
            kind,
            proptest::option::of(one_of(&CONVERSATIONS)),
            proptest::option::of(one_of(&SPACES)),
            prop_oneof![one_of(&WORKSPACES), Just(DIRECT)],
            reach,
            any::<bool>(),
            proptest::option::of((subject(), one_of(&THINGS))),
        ),
        CONVERSATIONS.len(),
    )
    .prop_map(|rows| {
        rows.into_iter()
            .zip(CONVERSATIONS)
            .map(
                |((kind, parent, space, workspace, reach, kept, subject), id)| Conversation {
                    id,
                    kind,
                    // Only a thread hangs off something, and never itself.
                    parent: parent
                        .filter(|parent| kind == ConversationKind::Thread && *parent != id),
                    space,
                    workspace,
                    reach,
                    kept,
                    subject,
                },
            )
            .collect()
    })
}

fn seats() -> impl Strategy<Value = Vec<Seat>> {
    proptest::collection::vec((one_of(&CONVERSATIONS), one_of(&ACCOUNTS)), 0..12).prop_map(|rows| {
        rows.into_iter()
            .map(|(conversation, account)| Seat {
                conversation,
                account,
            })
            .collect()
    })
}

/// Where things sit. With `tree`, a thing's parent comes before it in
/// `THINGS`, so nothing loops; without, any thing is under any other.
fn places(tree: bool) -> impl Strategy<Value = Vec<Place>> {
    proptest::collection::vec(
        proptest::option::of((proptest::option::of(0..THINGS.len()), any::<bool>())),
        THINGS.len(),
    )
    .prop_map(move |rows| {
        rows.into_iter()
            .enumerate()
            .filter_map(|(index, place)| {
                let (parent, restricted) = place?;
                Some(Place {
                    thing: THINGS[index],
                    parent: parent
                        .filter(|parent| !tree || *parent < index)
                        .map(|parent| THINGS[parent]),
                    restricted,
                })
            })
            .collect()
    })
}

fn grants() -> impl Strategy<Value = Vec<Grant>> {
    proptest::collection::vec(
        (
            one_of(&THINGS),
            one_of(&WORKSPACES),
            one_of(&ACCOUNTS),
            any::<bool>(),
            any::<bool>(),
            proptest::bool::weighted(0.8),
        ),
        0..8,
    )
    .prop_map(|rows| {
        rows.into_iter()
            .map(|(thing, workspace, account, page, comments, live)| Grant {
                thing,
                workspace,
                account,
                page,
                comments,
                live,
            })
            .collect()
    })
}

fn owners() -> impl Strategy<Value = Vec<Owner>> {
    proptest::collection::vec((one_of(&ACCOUNTS), one_of(&ACCOUNTS)), 0..3).prop_map(|rows| {
        rows.into_iter()
            .map(|(account, owner)| Owner { account, owner })
            .collect()
    })
}

fn knowledge_readers() -> impl Strategy<Value = Vec<KnowledgeReader>> {
    proptest::collection::vec(
        (one_of(&WORKSPACES), one_of(&ACCOUNTS), one_of(&ACCOUNTS)),
        0..4,
    )
    .prop_map(|rows| {
        rows.into_iter()
            .map(|(workspace, owner, reader)| KnowledgeReader {
                workspace,
                owner,
                reader,
            })
            .collect()
    })
}

/// Any rows at all.
fn world_with(places: impl Strategy<Value = Vec<Place>>) -> impl Strategy<Value = World> {
    let people = (
        proptest::collection::vec(proptest::bool::weighted(0.8), ACCOUNTS.len()),
        roles(),
        workspace_members(),
        spaces(),
        space_members(),
        group_roles(),
    );
    let talk = (conversations(), seats());
    let things = (
        places,
        grants(),
        proptest::collection::vec(one_of(&SPACES), 6),
        proptest::option::of(one_of(&CONVERSATIONS)),
        any::<bool>(),
        one_of(&WORKSPACES),
    );
    let knowing = (owners(), knowledge_readers());
    (people, talk, things, knowing).prop_map(
        |(
            (active, roles, workspace_members, spaces, space_members, group_roles),
            (conversations, seats),
            (places, grants, in_space, memory_of, like_tasks, board_workspace),
            (owners, knowledge_readers),
        )| World {
            accounts: ACCOUNTS
                .into_iter()
                .zip(active)
                .map(|(id, active)| Account { id, active })
                .collect(),
            roles,
            workspace_members,
            spaces,
            space_members,
            group_roles,
            conversations,
            seats,
            places,
            grants,
            pages: vec![
                Page {
                    id: THINGS[0],
                    space: in_space[0],
                    memory_of: None,
                },
                Page {
                    id: THINGS[1],
                    space: in_space[1],
                    memory_of,
                },
            ],
            sheets: vec![Sheet {
                id: THINGS[2],
                space: in_space[2],
            }],
            tasks: vec![Task {
                id: THINGS[3],
                space: in_space[3],
            }],
            collections: vec![Collection {
                id: THINGS[4],
                like_tasks,
            }],
            records: vec![Record {
                id: THINGS[5],
                space: in_space[4],
                collection: THINGS[4],
            }],
            whiteboards: vec![Whiteboard {
                id: THINGS[6],
                workspace: board_workspace,
                space: in_space[5],
            }],
            owners,
            knowledge_readers,
        },
    )
}

fn world() -> impl Strategy<Value = World> {
    world_with(places(false))
}

const KINDS: [Subject; 6] = [
    Subject::Page,
    Subject::Sheet,
    Subject::Task,
    Subject::Record,
    Subject::Whiteboard,
    Subject::Unknown,
];

/// The conversation a thread hangs off, or the conversation itself.
fn root(world: &World, conversation: &Conversation) -> Conversation {
    conversation
        .parent
        .and_then(|parent| world.conversations.iter().find(|known| known.id == parent))
        .copied()
        .unwrap_or(*conversation)
}

fn sits_in(world: &World, conversation: Id, account: Id) -> bool {
    world
        .seats
        .iter()
        .any(|seat| seat.conversation == conversation && seat.account == account)
}

/// The space a thing is in, for the kinds that are in one.
fn space_of(world: &World, kind: Subject, id: Id) -> Option<Id> {
    match kind {
        Subject::Page => world
            .pages
            .iter()
            .find(|page| page.id == id)
            .map(|page| page.space),
        Subject::Sheet => world
            .sheets
            .iter()
            .find(|sheet| sheet.id == id)
            .map(|sheet| sheet.space),
        Subject::Task => world
            .tasks
            .iter()
            .find(|task| task.id == id)
            .map(|task| task.space),
        Subject::Record => world
            .records
            .iter()
            .find(|record| record.id == id)
            .map(|record| record.space),
        Subject::Whiteboard => world
            .whiteboards
            .iter()
            .find(|board| board.id == id)
            .map(|board| board.space),
        Subject::Unknown => None,
    }
}

proptest! {
    #[test]
    fn nobody_reads_a_dm_or_group_they_are_not_in_whatever_they_hold(world in world()) {
        for conversation in &world.conversations {
            let root = root(&world, conversation);
            if !matches!(root.kind, ConversationKind::Dm | ConversationKind::Group)
                || root.reach == Reach::Subject
            {
                continue;
            }
            for viewer in ACCOUNTS {
                if !sits_in(&world, root.id, viewer) {
                    prop_assert!(
                        !world.sees_conversation(conversation.id, viewer),
                        "{viewer} reads {conversation:?} without being in it"
                    );
                    // Nor is a row of it shown to them, in any scope.
                    if conversation.workspace == DIRECT && !sits_in(&world, conversation.id, viewer) {
                        let row = Row {
                            workspace: DIRECT,
                            conversation: Some(conversation.id),
                            docs: &[],
                        };
                        prop_assert!(!world.row_shown(viewer, &WORKSPACES, row));
                    }
                }
            }
        }
    }

    #[test]
    fn a_switched_off_account_sees_nothing(world in world()) {
        for account in world.accounts.iter().filter(|account| !account.active) {
            for space in SPACES {
                prop_assert!(!world.reads_space(space, account.id));
            }
            for conversation in CONVERSATIONS {
                prop_assert!(!world.sees_conversation(conversation, account.id));
            }
            for kind in KINDS {
                for thing in THINGS {
                    prop_assert!(!world.sees_subject(kind, thing, account.id));
                }
            }
        }
    }

    #[test]
    fn someone_whose_membership_is_switched_off_reads_nothing_of_the_workspace(world in world()) {
        for member in world.workspace_members.iter().filter(|member| !member.enabled) {
            // The first row for a pair is the membership; a second one is a
            // row the database refuses.
            let first = world
                .workspace_members
                .iter()
                .find(|known| known.workspace == member.workspace && known.account == member.account);
            if first != Some(member) {
                continue;
            }
            for space in world.spaces.iter().filter(|space| space.workspace == member.workspace) {
                prop_assert!(!world.reads_space(space.id, member.account));
                for conversation in &world.conversations {
                    let root = root(&world, conversation);
                    let a_channel = !matches!(root.kind, ConversationKind::Dm | ConversationKind::Group)
                        && root.reach != Reach::Subject;
                    if a_channel && conversation.space == Some(space.id) {
                        prop_assert!(!world.sees_conversation(conversation.id, member.account));
                    }
                }
            }
        }
    }

    #[test]
    fn an_archived_space_shows_nothing_to_its_members(world in world()) {
        for space in world.spaces.iter().filter(|space| space.archived) {
            for viewer in ACCOUNTS {
                prop_assert!(!world.reads_space(space.id, viewer));
                for conversation in &world.conversations {
                    let root = root(&world, conversation);
                    let a_channel = !matches!(root.kind, ConversationKind::Dm | ConversationKind::Group)
                        && root.reach != Reach::Subject;
                    if a_channel && conversation.space == Some(space.id) {
                        prop_assert!(!world.sees_conversation(conversation.id, viewer));
                    }
                }
                for kind in KINDS {
                    for thing in THINGS {
                        if space_of(&world, kind, thing) != Some(space.id) {
                            continue;
                        }
                        // A page shared with someone to comment on stays
                        // theirs to read; nothing else in the space does.
                        let shared = kind == Subject::Page
                            && world.grants.iter().any(|grant| grant.thing == thing && grant.account == viewer);
                        if !shared {
                            prop_assert!(!world.sees_subject(kind, thing, viewer));
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_guest_sees_only_the_channels_they_were_added_to(world in world()) {
        for conversation in &world.conversations {
            let root = root(&world, conversation);
            if matches!(root.kind, ConversationKind::Dm | ConversationKind::Group)
                || root.reach == Reach::Subject
            {
                continue;
            }
            for viewer in ACCOUNTS {
                // A guest of the workspace the conversation is in, by the
                // first membership row for the pair.
                let guest = world
                    .workspace_members
                    .iter()
                    .find(|member| member.workspace == conversation.workspace && member.account == viewer)
                    .and_then(|member| world.roles.iter().find(|role| role.id == member.role_id))
                    .is_some_and(|role| role.guest);
                if guest && world.sees_conversation(conversation.id, viewer) {
                    prop_assert!(
                        sits_in(&world, root.id, viewer),
                        "guest {viewer} sees {conversation:?} without being added"
                    );
                }
            }
        }
    }

    #[test]
    fn nobody_sees_a_channel_from_outside_its_space_and_its_workspace(world in world()) {
        for conversation in &world.conversations {
            let root = root(&world, conversation);
            if matches!(root.kind, ConversationKind::Dm | ConversationKind::Group)
                || root.reach == Reach::Subject
            {
                continue;
            }
            for viewer in ACCOUNTS {
                if !world.sees_conversation(conversation.id, viewer) {
                    continue;
                }
                let space = conversation
                    .space
                    .and_then(|space| world.spaces.iter().find(|known| known.id == space));
                prop_assert!(space.is_some(), "{conversation:?} is seen and is in no space");
                let space = space.expect("checked");
                let seated = world.space_members.iter().any(|member| {
                    member.space == space.id && member.account == viewer && member.enabled
                });
                let in_workspace = world.workspace_members.iter().any(|member| {
                    member.workspace == space.workspace && member.account == viewer && member.enabled
                });
                prop_assert!(
                    seated || in_workspace,
                    "{viewer} sees {conversation:?} with no seat in its space and no membership"
                );
            }
        }
    }

    #[test]
    fn a_thread_is_seen_exactly_as_what_it_hangs_off(world in world()) {
        for thread in world.conversations.iter().filter(|conversation| conversation.parent.is_some()) {
            let parent = root(&world, thread);
            // As the database keeps them: a thread hangs off something
            // that isn't a thread, and is where that is.
            if parent.id == thread.id
                || parent.parent.is_some()
                || parent.space != thread.space
                || parent.workspace != thread.workspace
            {
                continue;
            }
            for viewer in ACCOUNTS {
                prop_assert_eq!(
                    world.sees_conversation(thread.id, viewer),
                    world.sees_conversation(parent.id, viewer)
                );
            }
        }
    }

    #[test]
    fn comments_are_seen_by_exactly_who_sees_what_they_are_about(world in world()) {
        for conversation in &world.conversations {
            let root = root(&world, conversation);
            if root.reach != Reach::Subject {
                continue;
            }
            for viewer in ACCOUNTS {
                let subject = root
                    .subject
                    .is_some_and(|(kind, id)| world.sees_subject(kind, id, viewer));
                prop_assert_eq!(world.sees_conversation(conversation.id, viewer), subject);
            }
        }
    }

    /// On a tree. Rows that loop are closed until one of them is
    /// restricted, which the database's places can't be (a trigger keeps
    /// them a tree).
    #[test]
    fn sharing_never_hides_a_doc_and_restricting_never_opens_one(
        world in world_with(places(true)),
        thing in one_of(&THINGS),
        account in one_of(&ACCOUNTS),
        at in 0..THINGS.len(),
    ) {
        let mut shared = world.clone();
        shared.grants.push(Grant {
            thing,
            workspace: WORKSPACES[0],
            account,
            page: false,
            comments: false,
            live: true,
        });
        let mut restricted = world.clone();
        if let Some(place) = restricted.places.get_mut(at) {
            place.restricted = true;
        }
        for doc in THINGS {
            for viewer in ACCOUNTS {
                let before = world.doc_open(doc, viewer);
                prop_assert!(!before || shared.doc_open(doc, viewer));
                prop_assert!(before || !restricted.doc_open(doc, viewer));
            }
        }
    }

    /// The rule is read two ways in the database: up from one doc
    /// (`doc_open_to`) and down from the top for all of them
    /// (`doc_hidden`). The model walks up; this walks down.
    #[test]
    fn a_doc_is_open_walking_up_exactly_when_it_is_walking_down(world in world_with(places(true))) {
        for viewer in ACCOUNTS {
            let given = |thing: Id| {
                world
                    .grants
                    .iter()
                    .any(|grant| grant.thing == thing && grant.account == viewer && grant.live)
            };
            // Parents come first in `THINGS`, so one pass reaches each
            // place after the one above it.
            let mut open: Vec<(Id, bool)> = Vec::new();
            for thing in THINGS {
                let Some(place) = world.places.iter().find(|place| place.thing == thing) else {
                    continue;
                };
                let above = place
                    .parent
                    .and_then(|parent| open.iter().find(|(known, _)| *known == parent))
                    .map(|(_, open)| *open);
                let here = if place.restricted {
                    given(thing)
                } else {
                    // Under a thing with no place of its own is the top.
                    given(thing) || above.unwrap_or(true)
                };
                open.push((thing, here));
            }
            for thing in THINGS {
                let down = open
                    .iter()
                    .find(|(known, _)| *known == thing)
                    .is_none_or(|(_, open)| *open);
                prop_assert_eq!(world.doc_open(thing, viewer), down, "doc {} for {}", thing, viewer);
            }
        }
    }

    #[test]
    fn a_row_is_shown_only_inside_its_workspace_and_where_its_docs_are_open(
        world in world(),
        workspace in one_of(&WORKSPACES),
        doc in one_of(&THINGS),
    ) {
        for viewer in ACCOUNTS {
            let row = Row { workspace, conversation: None, docs: &[doc] };
            prop_assert!(!world.row_shown(viewer, &[], row));
            let other = WORKSPACES.into_iter().find(|known| *known != workspace).expect("two");
            prop_assert!(!world.row_shown(viewer, &[other], row));
            prop_assert_eq!(
                world.row_shown(viewer, &[workspace], row),
                world.doc_open(doc, viewer)
            );
        }
    }

    #[test]
    fn nobody_reads_knowledge_notes_but_their_account_its_owner_and_who_it_let_in(
        world in world()
    ) {
        for workspace in WORKSPACES {
            for owner in ACCOUNTS {
                for viewer in ACCOUNTS {
                    let named = viewer == owner
                        || world.owners.iter().any(|known| known.account == owner && known.owner == viewer)
                        || world.knowledge_readers.iter().any(|reader| {
                            reader.workspace == workspace && reader.owner == owner && reader.reader == viewer
                        });
                    let open = world.knowledge_open(workspace, owner, viewer);
                    // Whatever role they hold: only those named read.
                    prop_assert!(!open || named);
                    // And only while both can sign in and are in the workspace.
                    let here = |account: Id| {
                        world.accounts.iter().any(|known| known.id == account && known.active)
                            && world
                                .workspace_members
                                .iter()
                                .find(|member| member.workspace == workspace && member.account == account)
                                .is_some_and(|member| member.enabled)
                    };
                    prop_assert_eq!(open, named && here(viewer) && here(owner));
                }
            }
        }
    }
}
