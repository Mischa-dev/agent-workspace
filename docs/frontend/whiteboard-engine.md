# The whiteboard engine

A whiteboard is drawn by one engine, Excalidraw (the version is pinned in
`apps/web/package.json`). This page says what is the engine's, what is the
app's own, and what has to be true before either changes. Read it before
upgrading the engine, adding a kind of element, or proposing a canvas of
our own.

## What the engine owns

- Drawing and editing: every shape, line, text, picture and frame, the
  tools, selection, the keyboard, zoom and pan, undo in the browser.
- The element format. A board's elements are stored as the engine wrote
  them, one row each in `whiteboard_elements`, with the engine's JSON in
  `data`. The server reads a few fields it needs (`id`, `type`, `version`,
  `versionNonce`, `isDeleted`, the box, `frameId`, `customData`) and keeps
  every other field as it came, so a field a newer engine adds survives a
  round trip through an older server.
- Frames. A frame is an engine element (`frame`, or `magicframe`) and its
  children name it in `frameId`. Nothing of ours stores a frame.

## What the app owns

- **Storage and merging** (`apps/server/src/whiteboards/store.rs`,
  `elements.rs`): one row per element, the newer `version` wins and
  `versionNonce` breaks a tie, the same rule the engine uses between two
  browsers. A type outside `ELEMENT_TYPES` is refused, not dropped.
- **Agents' edits** (`scene.rs`): `whiteboard_update_elements` writes
  ordinary engine elements, so what an agent adds is edited by a person like
  anything else.
- **Pictures** (`render.rs`): the server draws a board, or some of its
  elements, as SVG for previews, share links, exports and the frame embed.
  It draws the types it knows and skips the rest; it is a picture of the
  board, not a second engine.
- **Everything around the canvas**, drawn by the app over or beside it and
  never inside the engine's own interface:
  - comments on elements and their pins;
  - the frames list, a link to a frame (`?frame=<id>`), presenting frame by
    frame, and a frame shown in a page;
  - voting and the timer (`facilitation.rs`): their own tables, not
    elements, so a vote is never part of the drawing and can't be read out
    of it;
  - cards for a page, task, sheet, whiteboard or artifact.

## How a card is stored

A card is a plain rectangle whose `customData.resource` is
`{ "kind": "page", "id": "…" }`. The engine moves, sizes, copies and
deletes it like any rectangle and keeps `customData` through all of it.
The browser draws the card's face over the box, reading the thing as
whoever is looking: its name when they can open it, "you can't open" when
they can't. The element holds no title, so nothing about the thing leaks
through the board, its picture, a copy or a share link. Each card is also
a link in the link store (`embeds`), which is what "Referenced in" on the
thing reads.

This is the pattern for anything new on a board: an element the engine
already has, plus `customData` that only the app reads. It needs no engine
change and an engine without the app still opens the board.

## What is not there

- An overlay (a card's face, a vote, a pin) is drawn above the canvas, so
  it does not take part in the drawing's stacking order: a shape dragged
  over a card goes under the card's face.
- The server's picture of a card is its box and the words "Linked page"
  (or the kind). It never shows a title, whoever asks.
- Presenting uses the engine's view mode and moves between frames; there
  are no slide transitions or speaker notes.
- On a phone a board opens and can be edited, and the frames list, voting
  and timer are in the "More" menu.

## Changing the engine, or replacing it

A canvas of our own is not planned, and the reasons are worth keeping:
people's boards are stored in the engine's format, the engine is what
makes them editable, and a second renderer would have to match it shape
for shape before anyone could trust a board to open the same.

So, for an upgrade or a replacement alike:

1. **No silent downgrade.** A board never opens in something that shows
   less than was drawn. If the engine can't load, the page says so and
   offers the server's picture and the export; it doesn't fall back to a
   lesser editor.
2. **No destructive conversion.** Stored elements are not rewritten to a
   new format in place. A new engine reads the stored format, or the
   conversion is a separate copy that leaves the original openable.
3. **Equivalence is shown, not claimed.** Before a different engine draws
   people's boards, every type in `ELEMENT_TYPES` is drawn by both from the
   same stored elements and compared, including text measuring, arrow
   bindings, frames and their children, pictures, rotation and grouping,
   and a board written by one opens unchanged in the other.
4. **A new element type is added on both sides at once**: the engine draws
   it, `ELEMENT_TYPES` accepts it, `render.rs` draws or knowingly skips it,
   and `scene.rs` describes it to agents.

An engine upgrade follows the same list in small: open boards made before
it, save them, and compare the stored rows. Fields the server doesn't read
are kept, so a format addition is safe; a renamed or removed field is a
conversion and falls under rule 2.
