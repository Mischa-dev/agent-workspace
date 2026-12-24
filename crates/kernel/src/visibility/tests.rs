//! Each clause of the rule, on one small workspace: for every "who" and
//! every "unless" there is a pair of accounts or things that differ in that
//! alone.

use super::*;

// The workspace, and another one.
const HERE: Id = 1;
const ELSEWHERE: Id = 2;

// The workspace's roles.
const OWNER: Id = 10;
const MEMBER: Id = 12;
const GUEST: Id = 14;
const NO_BROWSING: Id = 15;
const NO_TASKS: Id = 16;
const GUEST_WHO_BROWSES: Id = 17;

// Accounts.
/// Owns the workspace; has a seat nowhere.
const ADA: Id = 100;
/// A member with a seat in every space.
const BEN: Id = 101;
/// A member with no seat anywhere.
const CAL: Id = 102;
/// A guest with no seat anywhere.
const DEE: Id = 103;
/// A member whose role may not browse spaces.
const EVE: Id = 104;
/// Has a seat in every space, but their membership is switched off.
const FAY: Id = 105;
/// Has a seat in every space, but their account is switched off.
const GUS: Id = 106;
/// A run's worker account: a seat in every space and no membership.
const HAL: Id = 107;
/// In another workspace only.
const IDA: Id = 108;
/// A guest whose role was given browsing.
const JOY: Id = 109;
/// A member with a seat in every space under a role that sees no tasks.
const KIT: Id = 110;

// Spaces.
/// The workspace's own space.
const HOME: Id = 200;
/// A team space open to the workspace.
const OPEN: Id = 201;
/// A project for its members only.
const CLOSED: Id = 202;
/// An archived project that was open.
const OLD: Id = 203;
/// A personal space, marked open.
const OWN: Id = 204;
const SPACES: [Id; 5] = [HOME, OPEN, CLOSED, OLD, OWN];

fn member(account: Id, role: MembershipRole, role_id: Id) -> WorkspaceMember {
    WorkspaceMember {
        workspace: HERE,
        account,
        enabled: true,
        role,
        role_id,
    }
}

fn seat_in(space: Id, account: Id) -> SpaceMember {
    SpaceMember {
        space,
        account,
        enabled: true,
        role: MembershipRole::Member,
        role_id: MEMBER,
    }
}

fn world() -> World {
    let held = PermissionSet::built_in(MembershipRole::Member);
    let guest = PermissionSet::from_keys(&["conversations.see", "pages.see", "projects.view"]);
    let role = |id, permissions| Role {
        id,
        guest: false,
        owner: false,
        permissions,
    };
    let space = |id, kind, open, archived| Space {
        id,
        workspace: HERE,
        kind,
        open,
        archived,
    };
    let mut world = World {
        accounts: (ADA..=KIT)
            .map(|id| Account {
                id,
                active: id != GUS,
            })
            .collect(),
        roles: vec![
            // The owner role's stored permissions are never read.
            Role {
                owner: true,
                ..role(OWNER, PermissionSet::EMPTY)
            },
            role(MEMBER, held),
            Role {
                guest: true,
                ..role(GUEST, guest)
            },
            role(NO_BROWSING, held.without(Permission::SpacesBrowse)),
            role(NO_TASKS, held.without(Permission::TasksView)),
            Role {
                guest: true,
                ..role(GUEST_WHO_BROWSES, guest.with(Permission::SpacesBrowse))
            },
        ],
        workspace_members: vec![
            member(ADA, MembershipRole::Owner, OWNER),
            member(BEN, MembershipRole::Member, MEMBER),
            member(CAL, MembershipRole::Member, MEMBER),
            member(DEE, MembershipRole::Member, GUEST),
            member(EVE, MembershipRole::Member, NO_BROWSING),
            WorkspaceMember {
                enabled: false,
                ..member(FAY, MembershipRole::Member, MEMBER)
            },
            member(GUS, MembershipRole::Member, MEMBER),
            WorkspaceMember {
                workspace: ELSEWHERE,
                ..member(IDA, MembershipRole::Owner, OWNER)
            },
            member(JOY, MembershipRole::Member, GUEST_WHO_BROWSES),
            member(KIT, MembershipRole::Member, MEMBER),
        ],
        spaces: vec![
            space(HOME, SpaceKind::Workspace, true, false),
            space(OPEN, SpaceKind::Team, true, false),
            space(CLOSED, SpaceKind::Standard, false, false),
            space(OLD, SpaceKind::Standard, true, true),
            space(OWN, SpaceKind::Personal, true, false),
        ],
        ..World::default()
    };
    for space in SPACES {
        for account in [BEN, FAY, GUS, HAL] {
            world.space_members.push(seat_in(space, account));
        }
        world.space_members.push(SpaceMember {
            role_id: NO_TASKS,
            ..seat_in(space, KIT)
        });
    }
    world
}

/// The accounts that see something, of all of them.
fn who(sees: impl Fn(Id) -> bool) -> Vec<Id> {
    (ADA..=KIT).filter(|account| sees(*account)).collect()
}

/// The accounts that see a conversation.
fn in_on(world: &World, conversation: Id) -> Vec<Id> {
    who(|account| world.sees_conversation(conversation, account))
}

/// The accounts that see a thing.
fn seeing(world: &World, kind: Subject, id: Id) -> Vec<Id> {
    who(|account| world.sees_subject(kind, id, account))
}

const NOBODY: [Id; 0] = [];

fn channel(id: Id, space: Id, reach: Reach) -> Conversation {
    Conversation {
        id,
        kind: ConversationKind::Channel,
        parent: None,
        space: Some(space),
        workspace: HERE,
        reach,
        kept: false,
        subject: None,
    }
}

fn thread(id: Id, parent: &Conversation) -> Conversation {
    Conversation {
        id,
        kind: ConversationKind::Thread,
        parent: Some(parent.id),
        // A thread's own reach is never read: its parent's is.
        reach: Reach::Space,
        kept: false,
        subject: None,
        ..*parent
    }
}

fn dm(id: Id) -> Conversation {
    Conversation {
        id,
        kind: ConversationKind::Dm,
        parent: None,
        space: None,
        workspace: DIRECT,
        reach: Reach::Members,
        kept: false,
        subject: None,
    }
}

fn comments(id: Id, space: Id, subject: (Subject, Id)) -> Conversation {
    Conversation {
        kind: ConversationKind::Comments,
        subject: Some(subject),
        ..channel(id, space, Reach::Subject)
    }
}

fn seats(world: &mut World, conversation: Id, accounts: &[Id]) {
    for account in accounts {
        world.seats.push(Seat {
            conversation,
            account: *account,
        });
    }
}

fn grant(thing: Id, account: Id) -> Grant {
    Grant {
        thing,
        workspace: HERE,
        account,
        page: true,
        comments: true,
        live: true,
    }
}

fn place(thing: Id, parent: Option<Id>, restricted: bool) -> Place {
    Place {
        thing,
        parent,
        restricted,
    }
}

#[test]
fn the_permissions_asked_about_are_ones_a_role_can_lose() {
    // `allows` leaves out the database's "every role keeps a required
    // permission": true only while these two aren't required.
    assert!(!Permission::SpacesBrowse.info().required);
    assert!(!Permission::TasksView.info().required);
}

#[test]
fn a_space_is_read_by_its_members_and_by_the_workspace_where_it_is_open() {
    let world = world();
    let reads = |space| who(|account| world.reads_space(space, account));
    // Its own space: everyone in the workspace but guests.
    assert_eq!(reads(HOME), [ADA, BEN, CAL, EVE, KIT]);
    // Open: members, and whoever's role may browse, a guest's included.
    assert_eq!(reads(OPEN), [ADA, BEN, CAL, JOY, KIT]);
    assert_eq!(reads(CLOSED), [BEN, KIT]);
    assert_eq!(reads(OLD), NOBODY);
    // A personal space is never open, whatever it says.
    assert_eq!(reads(OWN), [BEN, KIT]);
    assert!(!world.reads_space(999, BEN));
}

#[test]
fn a_seat_reads_a_space_whatever_the_role() {
    let mut world = world();
    for account in [DEE, EVE] {
        for space in SPACES {
            world.space_members.push(seat_in(space, account));
        }
    }
    for space in [HOME, OPEN, CLOSED, OWN] {
        assert!(world.reads_space(space, DEE), "a guest added to {space}");
        assert!(world.reads_space(space, EVE));
    }
    assert!(!world.reads_space(OLD, DEE));
    // A seat that is switched off is no seat.
    for seat in &mut world.space_members {
        seat.enabled = false;
    }
    assert!(!world.reads_space(CLOSED, BEN));
    assert!(!world.reads_space(HOME, DEE));
    assert!(world.reads_space(HOME, BEN), "still in the workspace");
}

#[test]
fn a_role_allows_what_its_built_in_role_does_and_its_workspace_role_keeps() {
    let mut world = world();
    // An owner browses whatever the owner role's row holds.
    assert!(world.reads_space(OPEN, ADA));
    // A member pointed at the owner's row holds nothing through it.
    world.workspace_members[2].role_id = OWNER;
    assert!(!world.reads_space(OPEN, CAL));
    // A role that isn't there holds nothing.
    world.workspace_members[2].role_id = 999;
    assert!(!world.reads_space(OPEN, CAL));
    // A worker's built-in role holds nothing, whatever its row says.
    world.workspace_members[2].role = MembershipRole::Worker;
    world.workspace_members[2].role_id = MEMBER;
    assert!(!world.reads_space(OPEN, CAL));
    world.workspace_members[2].role = MembershipRole::Member;
    assert!(world.reads_space(OPEN, CAL));
}

#[test]
fn a_channel_for_its_space_is_seen_by_who_reads_the_spaces_channels() {
    let mut world = world();
    for (id, space) in [
        (300, HOME),
        (301, OPEN),
        (302, CLOSED),
        (303, OLD),
        (304, OWN),
    ] {
        world.conversations.push(channel(id, space, Reach::Space));
    }
    // A worker account reads by its seat alone; a guest reads no channel
    // it isn't in.
    assert_eq!(in_on(&world, 300), [ADA, BEN, CAL, EVE, HAL, KIT]);
    assert_eq!(in_on(&world, 301), [ADA, BEN, CAL, HAL, KIT]);
    assert_eq!(in_on(&world, 302), [BEN, HAL, KIT]);
    assert_eq!(in_on(&world, 303), NOBODY);
    assert_eq!(in_on(&world, 304), [BEN, HAL, KIT]);
    assert!(!world.sees_conversation(999, BEN));
}

#[test]
fn a_private_channel_is_seen_by_the_accounts_in_it_who_read_the_spaces_channels() {
    let mut world = world();
    for (id, space) in [(300, HOME), (301, OPEN), (302, CLOSED), (303, OLD)] {
        world.conversations.push(channel(id, space, Reach::Members));
        seats(&mut world, id, &[BEN, CAL, DEE, EVE, FAY, GUS, HAL, JOY]);
    }
    // In the workspace's own space a guest reads the channels they are in.
    assert_eq!(in_on(&world, 300), [BEN, CAL, DEE, EVE, HAL, JOY]);
    assert_eq!(in_on(&world, 301), [BEN, CAL, HAL, JOY]);
    assert_eq!(in_on(&world, 302), [BEN, HAL]);
    assert_eq!(in_on(&world, 303), NOBODY);
}

#[test]
fn a_guest_with_a_seat_in_the_space_still_reads_only_the_channels_they_are_in() {
    let mut world = world();
    world.space_members.push(seat_in(CLOSED, DEE));
    world.conversations.push(channel(300, CLOSED, Reach::Space));
    world
        .conversations
        .push(channel(301, CLOSED, Reach::Members));
    seats(&mut world, 301, &[DEE]);
    assert!(!world.sees_conversation(300, DEE));
    assert!(world.sees_conversation(301, DEE));
    // A guest whose membership is switched off is still a guest, and reads
    // nothing.
    world.workspace_members[3].enabled = false;
    assert!(!world.sees_conversation(300, DEE));
    assert!(!world.sees_conversation(301, DEE));
}

#[test]
fn a_thread_is_seen_as_the_conversation_it_hangs_off() {
    let mut world = world();
    let private = channel(300, CLOSED, Reach::Members);
    let open = channel(301, CLOSED, Reach::Space);
    world.conversations.extend([
        private,
        open,
        thread(310, &private),
        Conversation {
            reach: Reach::Members,
            ..thread(311, &open)
        },
    ]);
    seats(&mut world, 300, &[BEN]);
    // A seat in the thread itself means nothing.
    seats(&mut world, 310, &[HAL]);
    assert_eq!(in_on(&world, 310), in_on(&world, 300));
    assert_eq!(in_on(&world, 310), [BEN]);
    assert_eq!(in_on(&world, 311), in_on(&world, 301));
    assert_eq!(in_on(&world, 311), [BEN, HAL, KIT]);
}

#[test]
fn a_dm_is_seen_by_the_accounts_in_it_and_nobody_else() {
    let mut world = world();
    let direct = dm(300);
    world.conversations.extend([direct, thread(310, &direct)]);
    // In it: a member, a guest, a switched-off membership, a switched-off
    // account, and accounts with no membership here.
    seats(&mut world, 300, &[CAL, DEE, FAY, GUS, HAL, IDA]);
    seats(&mut world, 310, &[BEN]);
    assert_eq!(in_on(&world, 300), [CAL, DEE, FAY, HAL, IDA]);
    assert_eq!(in_on(&world, 310), in_on(&world, 300));
    assert!(!world.sees_conversation(300, ADA), "not the owner");
}

#[test]
fn a_kept_dm_ends_with_membership_of_its_workspace() {
    let mut world = world();
    let kept = Conversation {
        kept: true,
        workspace: HERE,
        ..dm(300)
    };
    world.conversations.extend([kept, thread(310, &kept)]);
    seats(&mut world, 300, &[CAL, DEE, FAY, GUS, HAL, IDA]);
    assert_eq!(in_on(&world, 300), [CAL, DEE]);
    assert_eq!(in_on(&world, 310), [CAL, DEE]);
    // A group is a DM with more people in it.
    world.conversations[0].kind = ConversationKind::Group;
    assert_eq!(in_on(&world, 300), [CAL, DEE]);
}

#[test]
fn comments_are_seen_by_who_sees_what_they_are_about() {
    let mut world = world();
    world.tasks.push(Task {
        id: 400,
        space: CLOSED,
    });
    let about = comments(300, CLOSED, (Subject::Task, 400));
    world.conversations.extend([about, thread(310, &about)]);
    // Being in the comments conversation means nothing.
    seats(&mut world, 300, &[CAL]);
    assert_eq!(in_on(&world, 300), [BEN]);
    assert_eq!(in_on(&world, 310), [BEN]);
    // Comments about nothing, or about a kind nobody knows, are closed.
    world.conversations[0].subject = None;
    assert_eq!(in_on(&world, 300), NOBODY);
    world.conversations[0].subject = Some((Subject::Unknown, 400));
    assert_eq!(in_on(&world, 300), NOBODY);
}

#[test]
fn a_task_is_seen_by_members_of_its_space_whose_seat_sees_tasks() {
    let mut world = world();
    for (id, space) in [(400, HOME), (401, CLOSED), (402, OLD)] {
        world.tasks.push(Task { id, space });
    }
    // Not the owner without a seat, not a seat without tasks, not a worker
    // account (it has no membership), not a switched-off one.
    assert_eq!(seeing(&world, Subject::Task, 400), [BEN]);
    assert_eq!(seeing(&world, Subject::Task, 401), [BEN]);
    assert_eq!(seeing(&world, Subject::Task, 402), NOBODY);
    assert_eq!(seeing(&world, Subject::Task, 999), NOBODY);
    // The seat's role decides, not the workspace's.
    world.workspace_members[1].role_id = NO_TASKS;
    assert_eq!(seeing(&world, Subject::Task, 401), [BEN]);
}

#[test]
fn a_group_given_a_role_in_a_space_lets_its_people_see_the_tasks_there() {
    let mut world = world();
    for (id, space) in [(400, HOME), (401, CLOSED)] {
        world.tasks.push(Task { id, space });
    }
    let given = |account, role_id| GroupRole {
        space: CLOSED,
        account,
        role_id,
    };
    // Kit's own seat doesn't see tasks; the group's role does, in that
    // space only. Cal is in the group with no seat, Gus is switched off.
    world
        .group_roles
        .extend([given(KIT, MEMBER), given(CAL, MEMBER), given(GUS, MEMBER)]);
    assert_eq!(seeing(&world, Subject::Task, 401), [BEN, KIT]);
    assert_eq!(seeing(&world, Subject::Task, 400), [BEN]);
    // A group's role that doesn't see tasks adds nothing, nor does the
    // owner role, nor one nobody knows.
    for role_id in [NO_TASKS, OWNER, 999] {
        world.group_roles = vec![given(KIT, role_id)];
        assert_eq!(seeing(&world, Subject::Task, 401), [BEN]);
    }
    // A run's own worker seat takes nothing from a group.
    world.group_roles = vec![given(KIT, MEMBER)];
    for seat in &mut world.space_members {
        if seat.account == KIT {
            seat.role = MembershipRole::Worker;
        }
    }
    assert_eq!(seeing(&world, Subject::Task, 401), [BEN]);
}

#[test]
fn a_record_is_seen_like_a_task_only_in_a_collection_that_acts_like_tasks() {
    let mut world = world();
    world.collections.extend([
        Collection {
            id: 500,
            like_tasks: false,
        },
        Collection {
            id: 501,
            like_tasks: true,
        },
    ]);
    for (id, collection) in [(400, 500), (401, 501), (402, 599)] {
        world.records.push(Record {
            id,
            space: CLOSED,
            collection,
        });
    }
    assert_eq!(seeing(&world, Subject::Record, 400), [BEN, KIT]);
    assert_eq!(seeing(&world, Subject::Record, 401), [BEN]);
    assert_eq!(
        seeing(&world, Subject::Record, 402),
        NOBODY,
        "no such collection"
    );
    // Closed with its collection, and on its own.
    world.places.push(place(500, None, true));
    world.grants.push(grant(500, KIT));
    assert_eq!(seeing(&world, Subject::Record, 400), [KIT]);
    world.places.push(place(400, None, true));
    assert_eq!(seeing(&world, Subject::Record, 400), NOBODY);
    world.grants.push(grant(400, KIT));
    assert_eq!(seeing(&world, Subject::Record, 400), [KIT]);
}

#[test]
fn a_sheet_is_seen_by_members_of_its_space_it_is_open_to() {
    let mut world = world();
    world.sheets.push(Sheet {
        id: 400,
        space: CLOSED,
    });
    assert_eq!(seeing(&world, Subject::Sheet, 400), [BEN, KIT]);
    world.places.push(place(400, None, true));
    // A grant opens it for a member; it doesn't make someone a member.
    world.grants.extend([grant(400, KIT), grant(400, CAL)]);
    assert_eq!(seeing(&world, Subject::Sheet, 400), [KIT]);
    assert_eq!(seeing(&world, Subject::Sheet, 999), NOBODY);
}

#[test]
fn a_page_is_seen_by_members_of_its_space_and_by_who_it_was_shared_with_to_comment() {
    let mut world = world();
    world.pages.push(Page {
        id: 400,
        space: CLOSED,
        memory_of: None,
    });
    assert_eq!(seeing(&world, Subject::Page, 400), [BEN, KIT]);
    // Shared to comment with: someone outside the space, a guest, someone
    // whose membership is off, a switched-off account, and people who
    // aren't in the workspace.
    for account in [CAL, DEE, FAY, GUS, HAL, IDA] {
        world.grants.push(grant(400, account));
    }
    assert_eq!(seeing(&world, Subject::Page, 400), [BEN, CAL, DEE, KIT]);
    // Only to see, revoked, for another page, or not a page at all: no.
    let shared = world.grants[0];
    for changed in [
        Grant {
            comments: false,
            ..shared
        },
        Grant {
            live: false,
            ..shared
        },
        Grant {
            thing: 401,
            ..shared
        },
        Grant {
            page: false,
            ..shared
        },
        Grant {
            workspace: ELSEWHERE,
            ..shared
        },
    ] {
        world.grants[0] = changed;
        assert_eq!(
            seeing(&world, Subject::Page, 400),
            [BEN, DEE, KIT],
            "{changed:?}"
        );
    }
    world.grants[0] = shared;
    // Where it sits still decides.
    world.places.push(place(400, None, true));
    assert_eq!(seeing(&world, Subject::Page, 400), [CAL, DEE]);
    assert_eq!(seeing(&world, Subject::Page, 999), NOBODY);
}

#[test]
fn a_memory_page_is_read_with_its_conversation() {
    let mut world = world();
    world
        .conversations
        .push(channel(300, CLOSED, Reach::Members));
    seats(&mut world, 300, &[KIT, CAL]);
    world.pages.push(Page {
        id: 400,
        space: CLOSED,
        memory_of: Some(300),
    });
    // Sharing it to comment doesn't open a conversation's memory.
    world.grants.push(grant(400, CAL));
    assert_eq!(seeing(&world, Subject::Page, 400), [KIT]);
    // The memory of a conversation that isn't there is closed.
    world.pages[0].memory_of = Some(999);
    assert_eq!(seeing(&world, Subject::Page, 400), NOBODY);
}

#[test]
fn memory_pages_that_lead_back_to_themselves_are_closed() {
    let mut world = world();
    // The comments on a page that is the memory of those same comments.
    world
        .conversations
        .push(comments(300, CLOSED, (Subject::Page, 400)));
    world.pages.push(Page {
        id: 400,
        space: CLOSED,
        memory_of: Some(300),
    });
    assert!(!world.sees_subject(Subject::Page, 400, BEN));
    assert!(!world.sees_conversation(300, BEN));
    // A chain that ends is followed to its end.
    world.conversations.push(channel(301, CLOSED, Reach::Space));
    world.pages.push(Page {
        id: 401,
        space: CLOSED,
        memory_of: Some(301),
    });
    world
        .conversations
        .push(comments(302, CLOSED, (Subject::Page, 401)));
    assert!(world.sees_conversation(302, BEN));
}

#[test]
fn a_whiteboard_is_seen_by_members_of_its_space_in_its_workspace() {
    let mut world = world();
    for (id, space) in [(400, CLOSED), (401, OLD), (402, HOME)] {
        world.whiteboards.push(Whiteboard {
            id,
            workspace: HERE,
            space,
        });
    }
    assert_eq!(seeing(&world, Subject::Whiteboard, 400), [BEN, KIT]);
    assert_eq!(seeing(&world, Subject::Whiteboard, 401), NOBODY);
    // Everyone is in the workspace's own space, but a board takes a seat.
    assert_eq!(seeing(&world, Subject::Whiteboard, 402), [BEN, KIT]);
    assert_eq!(seeing(&world, Subject::Whiteboard, 999), NOBODY);
    world.places.push(place(400, None, true));
    world.grants.push(grant(400, KIT));
    assert_eq!(seeing(&world, Subject::Whiteboard, 400), [KIT]);
    // The board's workspace is the one membership is asked of.
    world.whiteboards[0].workspace = ELSEWHERE;
    assert_eq!(seeing(&world, Subject::Whiteboard, 400), NOBODY);
}

#[test]
fn a_doc_is_open_unless_a_restricted_place_above_it_wasnt_shared() {
    let mut world = world();
    // 600 (restricted) > 601 > 602 (restricted) > 603 > 604, and 610 beside
    // them under nothing restricted.
    world.places.extend([
        place(600, None, true),
        place(601, Some(600), false),
        place(602, Some(601), true),
        place(603, Some(602), false),
        place(604, Some(603), false),
        place(610, None, false),
        place(611, Some(610), false),
    ]);
    let open = |world: &World, account| {
        (600..=611)
            .filter(|thing| world.doc_open(*thing, account))
            .collect::<Vec<_>>()
    };
    // Nothing shared: only what has no place, and what sits under nothing
    // restricted.
    assert_eq!(open(&world, BEN), [605, 606, 607, 608, 609, 610, 611]);
    let outside = [605, 606, 607, 608, 609, 610, 611];
    let with = |inside: &[Id]| [inside, &outside].concat();
    // The outer folder: it and what is in it, down to the next restricted
    // place.
    world.grants.push(grant(600, BEN));
    assert_eq!(open(&world, BEN), with(&[600, 601]));
    assert_eq!(open(&world, CAL), outside, "someone else's grant");
    // Something between: itself and what is under it, not what is above.
    world.grants[0].thing = 601;
    assert_eq!(open(&world, BEN), with(&[601]));
    // The inner folder, and something inside it.
    world.grants[0].thing = 602;
    assert_eq!(open(&world, BEN), with(&[602, 603, 604]));
    world.grants[0].thing = 603;
    assert_eq!(open(&world, BEN), with(&[603, 604]));
    world.grants[0].thing = 604;
    assert_eq!(open(&world, BEN), with(&[604]));
    // A grant that was revoked or ran out is none.
    world.grants[0].live = false;
    assert_eq!(open(&world, BEN), outside);
}

#[test]
fn a_doc_tree_that_loops_or_runs_too_deep_is_closed() {
    let mut world = world();
    world
        .places
        .extend([place(600, Some(601), false), place(601, Some(600), false)]);
    assert!(!world.doc_open(600, BEN));
    // A place whose parent has no place of its own ends there, open.
    world.places[1].parent = Some(999);
    assert!(world.doc_open(600, BEN));

    // A chain of exactly as many places as are followed is open; one more
    // is closed.
    let first: Id = 1000;
    let chain = |length: Id| World {
        places: (0..length)
            .map(|step| {
                place(
                    first + step,
                    (step + 1 < length).then_some(first + step + 1),
                    false,
                )
            })
            .collect(),
        ..World::default()
    };
    let deepest = DEEPEST_PLACE as Id;
    assert!(chain(deepest).doc_open(first, BEN));
    assert!(!chain(deepest + 1).doc_open(first, BEN));
    assert!(chain(deepest + 1).doc_open(first + 1, BEN));
}

#[test]
fn a_row_is_shown_inside_its_workspace_and_a_dms_row_to_the_accounts_in_it() {
    let mut world = world();
    let direct = dm(300);
    world.conversations.extend([direct, thread(310, &direct)]);
    seats(&mut world, 300, &[CAL]);
    seats(&mut world, 310, &[DEE]);
    let row = |workspace, conversation| Row {
        workspace,
        conversation,
        docs: &[],
    };
    // A workspace's row: by the list of workspaces alone.
    assert!(world.row_shown(BEN, &[HERE], row(HERE, None)));
    assert!(world.row_shown(BEN, &[ELSEWHERE, HERE], row(HERE, Some(300))));
    assert!(!world.row_shown(BEN, &[ELSEWHERE], row(HERE, None)));
    assert!(!world.row_shown(BEN, &[], row(HERE, None)));
    // A DM's row: by who is in it, whatever workspaces the viewer has.
    for workspaces in [&[][..], &[HERE][..]] {
        assert!(world.row_shown(CAL, workspaces, row(DIRECT, Some(300))));
        assert!(world.row_shown(CAL, workspaces, row(DIRECT, Some(310))));
        assert!(!world.row_shown(BEN, workspaces, row(DIRECT, Some(300))));
        assert!(!world.row_shown(BEN, workspaces, row(DIRECT, Some(310))));
        assert!(!world.row_shown(ADA, workspaces, row(DIRECT, Some(999))));
    }
    // A seat in the thread shows the thread's rows, not its parent's.
    assert!(world.row_shown(DEE, &[], row(DIRECT, Some(310))));
    assert!(!world.row_shown(DEE, &[], row(DIRECT, Some(300))));
    // A direct row that names no conversation (a file not yet in one).
    assert!(world.row_shown(BEN, &[], row(DIRECT, None)));
}

#[test]
fn a_docs_row_is_hidden_where_the_doc_is_closed() {
    let mut world = world();
    world
        .places
        .extend([place(600, None, true), place(601, None, false)]);
    world.grants.push(grant(600, KIT));
    let shown = |account, docs: &[Id]| {
        world.row_shown(
            account,
            &[HERE],
            Row {
                workspace: HERE,
                conversation: None,
                docs,
            },
        )
    };
    assert!(shown(KIT, &[600]));
    assert!(!shown(BEN, &[600]));
    assert!(shown(BEN, &[601]));
    // A record's row: its collection and itself.
    assert!(!shown(BEN, &[601, 600]));
    assert!(!shown(BEN, &[600, 601]));
    assert!(shown(KIT, &[600, 601]));
    // Open, but in another workspace.
    assert!(!world.row_shown(
        KIT,
        &[ELSEWHERE],
        Row {
            workspace: HERE,
            conversation: None,
            docs: &[600],
        }
    ));
}

#[test]
fn knowledge_notes_open_to_their_account_its_owner_and_who_it_let_in() {
    let mut world = world();
    // Cal's notes: Cal reads them, and nobody else, the workspace's owner
    // included, until Cal lets someone in.
    assert_eq!(
        who(|account| world.knowledge_open(HERE, CAL, account)),
        [CAL]
    );
    world.knowledge_readers.push(KnowledgeReader {
        workspace: HERE,
        owner: CAL,
        reader: BEN,
    });
    assert_eq!(
        who(|account| world.knowledge_open(HERE, CAL, account)),
        [BEN, CAL]
    );
    // Letting in counts only in the workspace it was given in.
    assert!(!world.knowledge_open(ELSEWHERE, CAL, BEN));
    // A reader who is switched off, or whose membership is, reads nothing.
    world.knowledge_readers.push(KnowledgeReader {
        workspace: HERE,
        owner: CAL,
        reader: FAY,
    });
    world.knowledge_readers.push(KnowledgeReader {
        workspace: HERE,
        owner: CAL,
        reader: GUS,
    });
    assert!(!world.knowledge_open(HERE, CAL, FAY));
    assert!(!world.knowledge_open(HERE, CAL, GUS));
    // Nor does anyone read the notes of an account that is switched off or
    // out of the workspace, its own included.
    world.knowledge_readers.push(KnowledgeReader {
        workspace: HERE,
        owner: GUS,
        reader: BEN,
    });
    assert!(!world.knowledge_open(HERE, GUS, BEN));
    assert!(!world.knowledge_open(HERE, FAY, FAY));
    // An agent's notes: it and the person who owns it.
    world.owners.push(Owner {
        account: KIT,
        owner: EVE,
    });
    assert_eq!(
        who(|account| world.knowledge_open(HERE, KIT, account)),
        [EVE, KIT]
    );
    // Owning it is not reading what it was told about someone else.
    assert!(!world.knowledge_open(HERE, CAL, EVE));
}
