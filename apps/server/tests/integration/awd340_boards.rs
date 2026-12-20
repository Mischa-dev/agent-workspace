//! AWD-340: facilitation and cards on a whiteboard. The quiet failures:
//! someone learning how the others vote before voting ends, or who voted
//! for what at any time; more votes than a session gives; a vote from
//! someone who may only look; and a card that tells its reader about a
//! thing they can't open.

use serde_json::{Value, json};

use super::awd340_doc_move::{id_of, ok, op, personal_space};
use super::support::callers::drain_events;
use super::support::world::{Workspace, WorldBuilder};

async fn board(world: &Workspace, space: &str) -> String {
    let made = op(
        world,
        "owner",
        "whiteboard_create",
        json!({"title": "Retro", "projectId": space, "operations": [
            {"op": "add", "type": "rectangle", "id": "ship", "x": 0, "y": 0, "text": "Ship it"},
            {"op": "add", "type": "rectangle", "id": "wait", "x": 300, "y": 0, "text": "Wait a week"},
            {"op": "add", "type": "rectangle", "id": "drop", "x": 600, "y": 0, "text": "Drop it"},
        ]}),
    )
    .await;
    id_of(&made)
}

async fn vote(world: &Workspace, who: &str, board: &str, element: &str, on: bool) -> Value {
    op(
        world,
        who,
        "whiteboard_vote_set",
        json!({"whiteboardId": board, "elementId": element, "on": on}),
    )
    .await
}

async fn seen(world: &Workspace, who: &str, board: &str) -> Value {
    let read = op(
        world,
        who,
        "whiteboard_facilitation_get",
        json!({"whiteboardId": board}),
    )
    .await;
    ok(&read).clone()
}

#[tokio::test]
async fn votes_on_a_board_stay_private_until_voting_ends() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .person("lena", "member")
        .person("mara", "member")
        .person("vera", "viewer")
        .agent("rook", "member")
        .build("awd340_board_votes")
        .await
    else {
        return;
    };
    let work = world.project("WORK").to_owned();
    let board = board(&world, &work).await;

    // Nothing to vote in before a session starts.
    let early = vote(&world, "lena", &board, "ship", true).await;
    assert_eq!(early["outcome"], "conflict", "{early}");
    // Someone who only looks can't start one.
    let start = json!({"whiteboardId": board, "title": "What next?", "votesEach": 2});
    let refused = op(&world, "vera", "whiteboard_voting_start", start.clone()).await;
    assert_eq!(refused["outcome"], "permission_denied", "{refused}");
    for bad in [0, 21] {
        let invalid = op(
            &world,
            "lena",
            "whiteboard_voting_start",
            json!({"whiteboardId": board, "votesEach": bad}),
        )
        .await;
        assert_eq!(invalid["outcome"], "invalid_request", "{invalid}");
    }
    let started = op(&world, "lena", "whiteboard_voting_start", start.clone()).await;
    let voting = &ok(&started)["voting"];
    assert_eq!(voting["open"], true, "{started}");
    assert_eq!(voting["votesLeft"], 2, "{started}");
    // One open session a board.
    let again = op(&world, "mara", "whiteboard_voting_start", start).await;
    assert_eq!(again["outcome"], "conflict", "{again}");

    // Each account has two votes and one on any element, however often it
    // asks, whether it is a person or an agent.
    for (who, element) in [
        ("lena", "ship"),
        ("lena", "ship"),
        ("mara", "ship"),
        ("mara", "wait"),
        ("rook", "wait"),
    ] {
        let cast = vote(&world, who, &board, element, true).await;
        assert_eq!(cast["outcome"], "ok", "{who} {element}: {cast}");
    }
    let third = vote(&world, "mara", &board, "drop", true).await;
    assert_eq!(third["outcome"], "conflict", "{third}");
    assert_eq!(third["code"], "no_votes_left", "{third}");
    // A vote is for something on the board.
    let nowhere = vote(&world, "lena", &board, "nothing", true).await;
    assert_eq!(nowhere["outcome"], "invalid_request", "{nowhere}");
    // Looking isn't voting.
    let looking = vote(&world, "vera", &board, "ship", true).await;
    assert_eq!(looking["outcome"], "permission_denied", "{looking}");

    // While it is open each account sees its own votes and how many have
    // voted: no counts, and nothing of anyone else's.
    let lena = seen(&world, "lena", &board).await;
    assert_eq!(lena["voting"]["mine"], json!(["ship"]), "{lena}");
    assert_eq!(lena["voting"]["votesLeft"], 1, "{lena}");
    assert_eq!(lena["voting"]["voters"], 3, "{lena}");
    assert!(lena["voting"].get("tally").is_none(), "{lena}");
    assert!(!lena.to_string().contains("wait"), "{lena}");
    assert_eq!(lena["canRun"], true, "{lena}");
    let vera = seen(&world, "vera", &board).await;
    assert_eq!(vera["voting"]["mine"], json!([]), "{vera}");
    assert!(vera["voting"].get("tally").is_none(), "{vera}");
    assert_eq!(vera["canVote"], false, "{vera}");
    assert_eq!(vera["canRun"], false, "{vera}");
    let rook = seen(&world, "rook", &board).await;
    assert_eq!(rook["voting"]["mine"], json!(["wait"]), "{rook}");

    // A vote taken back is free to use again.
    let back = vote(&world, "lena", &board, "ship", false).await;
    assert_eq!(ok(&back)["voting"]["votesLeft"], 2, "{back}");
    for element in ["wait", "drop"] {
        let cast = vote(&world, "lena", &board, element, true).await;
        assert_eq!(cast["outcome"], "ok", "{cast}");
    }

    // The events that tell open boards name the board and nothing voted for.
    drain_events(&world.state).await;
    let told = sqlx::query_scalar::<_, String>(
        "SELECT payload::text FROM events WHERE type = 'whiteboard.voting_changed' \
         AND thing_id = $1::uuid",
    )
    .bind(&board)
    .fetch_all(world.pool())
    .await
    .expect("events");
    assert!(told.len() >= 6, "{told:?}");
    for payload in &told {
        for element in ["ship", "wait", "drop"] {
            assert!(!payload.contains(element), "{payload}");
        }
    }

    // Ending it is for those who run the board; then everyone who can open
    // the board sees the count for each element, and still no names.
    let refused = op(
        &world,
        "vera",
        "whiteboard_voting_stop",
        json!({"whiteboardId": board}),
    )
    .await;
    assert_eq!(refused["outcome"], "permission_denied", "{refused}");
    let ended = op(
        &world,
        "mara",
        "whiteboard_voting_stop",
        json!({"whiteboardId": board}),
    )
    .await;
    let tally = ok(&ended)["voting"]["tally"]
        .as_array()
        .expect("tally")
        .clone();
    let line = |element: &str| {
        tally
            .iter()
            .find(|line| line["elementId"] == element)
            .unwrap_or_else(|| panic!("{element} in {tally:?}"))
            .clone()
    };
    assert_eq!(tally[0]["elementId"], "wait", "{tally:?}");
    assert_eq!(line("wait")["votes"], 3);
    assert_eq!(line("wait")["label"], "Wait a week");
    assert_eq!(line("ship")["votes"], 1);
    assert_eq!(line("drop")["votes"], 1);
    let vera = seen(&world, "vera", &board).await;
    assert_eq!(vera["voting"]["open"], false, "{vera}");
    assert_eq!(vera["voting"]["tally"].as_array().map(Vec::len), Some(3));
    for actor in [
        world.people["lena"].actor,
        world.people["mara"].actor,
        world.agents["rook"].actor,
    ] {
        assert!(!vera.to_string().contains(&actor.to_string()), "{vera}");
    }
    // An ended session takes no more votes, and ending it again is quiet.
    let late = vote(&world, "rook", &board, "ship", true).await;
    assert_eq!(late["outcome"], "conflict", "{late}");
    let twice = op(
        &world,
        "lena",
        "whiteboard_voting_stop",
        json!({"whiteboardId": board}),
    )
    .await;
    assert_eq!(ok(&twice)["voting"]["open"], false, "{twice}");

    // A removed element keeps its votes and says it is gone.
    let removed = op(
        &world,
        "lena",
        "whiteboard_update_elements",
        json!({"whiteboardId": board, "operations": [{"op": "delete", "ids": ["drop"]}]}),
    )
    .await;
    assert_eq!(removed["outcome"], "ok", "{removed}");
    let after = seen(&world, "lena", &board).await;
    let gone = after["voting"]["tally"]
        .as_array()
        .and_then(|lines| lines.iter().find(|line| line["elementId"] == "drop"))
        .cloned()
        .expect("drop");
    assert_eq!(gone["gone"], true, "{after}");
    assert_eq!(gone["votes"], 1, "{after}");
    world.finish().await;
}

#[tokio::test]
async fn a_boards_timer_is_one_moment_everyone_counts_down_to() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .person("lena", "member")
        .person("vera", "viewer")
        .build("awd340_board_timer")
        .await
    else {
        return;
    };
    let work = world.project("WORK").to_owned();
    let board = board(&world, &work).await;
    let set = |who: &'static str, seconds: i64| {
        let world = &world;
        let input = json!({"whiteboardId": board, "seconds": seconds});
        async move { op(world, who, "whiteboard_timer_set", input).await }
    };
    assert!(seen(&world, "vera", &board).await.get("timer").is_none());
    let refused = set("vera", 60).await;
    assert_eq!(refused["outcome"], "permission_denied", "{refused}");
    for bad in [-1, 14_401] {
        let invalid = set("lena", bad).await;
        assert_eq!(invalid["outcome"], "invalid_request", "{invalid}");
    }
    let started = set("lena", 300).await;
    let timer = &ok(&started)["timer"];
    assert_eq!(timer["seconds"], 300, "{started}");
    let left = timer["remainingSeconds"].as_i64().expect("remaining");
    assert!((295..=300).contains(&left), "{started}");
    // Someone who only looks counts down to the same moment.
    let vera = seen(&world, "vera", &board).await;
    assert_eq!(vera["timer"]["endsAt"], timer["endsAt"], "{vera}");
    // Setting it again replaces it; 0 stops it; stopping twice is quiet.
    let replaced = set("lena", 30).await;
    assert_eq!(ok(&replaced)["timer"]["seconds"], 30, "{replaced}");
    let stopped = set("lena", 0).await;
    assert!(ok(&stopped).get("timer").is_none(), "{stopped}");
    let twice = set("lena", 0).await;
    assert!(ok(&twice).get("timer").is_none(), "{twice}");
    assert!(seen(&world, "vera", &board).await.get("timer").is_none());
    // One start, one replace and one stop told open boards; the quiet stop didn't.
    drain_events(&world.state).await;
    let told = sqlx::query_scalar::<_, i64>(
        "SELECT count(*) FROM events WHERE type = 'whiteboard.timer_changed' \
         AND thing_id = $1::uuid",
    )
    .bind(&board)
    .fetch_one(world.pool())
    .await
    .expect("events");
    assert_eq!(told, 3);

    // A board in the trash takes neither a timer nor a vote.
    let trashed = op(
        &world,
        "lena",
        "whiteboard_update",
        json!({"whiteboardId": board, "deleted": true}),
    )
    .await;
    assert_eq!(trashed["outcome"], "ok", "{trashed}");
    let late = set("lena", 60).await;
    assert_eq!(late["outcome"], "conflict", "{late}");
    world.finish().await;
}

/// The board's links as `who` reads the thing at their other end.
async fn linked_from_board(
    world: &Workspace,
    who: &str,
    kind: &str,
    thing: &str,
    board: &str,
) -> bool {
    let read = op(world, who, "thing_get", json!({"kind": kind, "id": thing})).await;
    ok(&read)["links"]
        .as_array()
        .expect("links")
        .iter()
        .any(|link| link["direction"] == "incoming" && link["other"]["id"] == board)
}

#[tokio::test]
async fn a_card_on_a_board_links_its_thing_and_says_nothing_of_it() {
    let Some(world) = WorldBuilder::default()
        .project("WORK")
        .person("lena", "member")
        .agent("rook", "member")
        .build("awd340_board_cards")
        .await
    else {
        return;
    };
    let work = world.project("WORK").to_owned();
    let board = board(&world, &work).await;
    let plan = op(
        &world,
        "owner",
        "page_create",
        json!({"projectId": work, "title": "Launch plan", "body": "Steps.\n"}),
    )
    .await;
    let plan = id_of(&plan);
    // A page only its owner can open, in their own space.
    let mine = personal_space(&world, "owner").await;
    let private = op(
        &world,
        "owner",
        "page_create",
        json!({"projectId": mine, "title": "Salary notes", "body": "Private.\n"}),
    )
    .await;
    let private = id_of(&private);

    // An agent puts a card of the plan on the board; the owner one of
    // their private page.
    let placed = op(
        &world,
        "rook",
        "whiteboard_update_elements",
        json!({"whiteboardId": board, "operations": [
            {"op": "add", "type": "card", "id": "plan-card", "x": 0, "y": 200,
             "card": {"kind": "page", "id": plan}},
        ]}),
    )
    .await;
    assert_eq!(placed["outcome"], "ok", "{placed}");
    let placed = op(
        &world,
        "owner",
        "whiteboard_update_elements",
        json!({"whiteboardId": board, "operations": [
            {"op": "add", "type": "card", "id": "private-card", "x": 300, "y": 200,
             "card": {"kind": "page", "id": private}},
        ]}),
    )
    .await;
    assert_eq!(placed["outcome"], "ok", "{placed}");
    let nameless = op(
        &world,
        "rook",
        "whiteboard_update_elements",
        json!({"whiteboardId": board, "operations": [
            {"op": "add", "type": "card", "id": "bad", "card": {"kind": "page", "id": "nope"}},
        ]}),
    )
    .await;
    assert_ne!(nameless["outcome"], "ok", "{nameless}");

    // The board holds each card's kind and id, and none of its words.
    let read = op(
        &world,
        "lena",
        "whiteboard_get",
        json!({"whiteboardId": board, "raw": true}),
    )
    .await;
    let elements = ok(&read)["elements"].as_array().expect("elements").clone();
    let card = elements
        .iter()
        .find(|element| element["id"] == "plan-card")
        .expect("card");
    assert_eq!(card["card"], json!({"kind": "page", "id": plan}), "{card}");
    for title in ["Launch plan", "Salary notes"] {
        assert!(!read.to_string().contains(title), "{title} in {read}");
    }
    let drawn = op(
        &world,
        "lena",
        "whiteboard_render",
        json!({"whiteboardId": board, "format": "svg"}),
    )
    .await;
    let svg = ok(&drawn)["svg"].as_str().expect("svg").to_owned();
    assert!(svg.contains("Linked page"), "{svg}");
    for title in ["Launch plan", "Salary notes"] {
        assert!(!svg.contains(title), "{title} in the picture");
    }

    // The plan lists the board among what refers to it. The private page
    // does too, to its owner; lena can't open it by the card's id.
    assert!(linked_from_board(&world, "lena", "page", &plan, &board).await);
    assert!(linked_from_board(&world, "owner", "page", &private, &board).await);
    let hidden = op(
        &world,
        "lena",
        "thing_get",
        json!({"kind": "page", "id": private}),
    )
    .await;
    assert_eq!(hidden["outcome"], "not_found", "{hidden}");
    // And the board's own links name the private page to nobody but its owner.
    let lenas = op(
        &world,
        "lena",
        "thing_get",
        json!({"kind": "whiteboard", "id": board}),
    )
    .await;
    assert!(!lenas.to_string().contains(&private), "{lenas}");
    assert!(lenas.to_string().contains(&plan), "{lenas}");

    // A copy of the whole board keeps its cards and links them; removing a
    // card ends its link.
    let copy = op(
        &world,
        "lena",
        "whiteboard_duplicate",
        json!({"whiteboardId": board}),
    )
    .await;
    let copy = id_of(&copy);
    assert!(linked_from_board(&world, "lena", "page", &plan, &copy).await);
    let removed = op(
        &world,
        "lena",
        "whiteboard_update_elements",
        json!({"whiteboardId": board, "operations": [{"op": "delete", "ids": ["plan-card"]}]}),
    )
    .await;
    assert_eq!(removed["outcome"], "ok", "{removed}");
    assert!(!linked_from_board(&world, "lena", "page", &plan, &board).await);
    assert!(linked_from_board(&world, "lena", "page", &plan, &copy).await);
    world.finish().await;
}
