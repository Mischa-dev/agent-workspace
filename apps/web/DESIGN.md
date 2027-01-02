# Design System

This is the reference every page follows. The live version is in the app at
`/design-system` ("See every component" on Appearance): every token and shared
component, in whichever theme you pick, so a change can be checked in all of
them at once. `docs/frontend/polish-checklist.md` is the short list a page
passes before its pull request is ready; `docs/frontend/theme-and-tokens.md`
explains how themes and overrides resolve.

## Rules

1. **Tokens, not values.** Colors, type, spacing, corners, shadows, focus rings
   and motion come from `src/styles/tokens.css`. `src/styles/designSystem.test.ts`
   reads every stylesheet and fails on a hand-typed color, font size or weight,
   an on-grid spacing length, a corner radius, a transition time or a focus
   ring drawn another way. A value that truly can't use a token (an emoji's
   size, a viewer that is always dark) says why on the same line:
   `font-size: 20px; /* design-exception: emoji */`.
2. **Kit before CSS.** Build pages from `src/ui` (exported from `ui/index.ts`).
   A new pattern that two pages need goes into the kit, with its states, and
   onto `/design-system`, before the second page copies it.
3. **One of each.** One primary button per view, one focus ring, one card
   surface, one empty state, one way to show an error. If a page needs
   something the kit doesn't have, add a variant rather than a lookalike.
4. **Every state.** Default, hover, pressed, focus-visible, disabled and busy
   for controls; loading, empty and error for content. Both themes, desktop
   and a 390px phone.
5. **Every part takes part in layouts.** A new user-facing part (a sidebar
   row, a tab, a section, a field on a task, a composer extra) registers in
   `src/experience/registry.json` with a label, a one-line description and a
   group, says which presets show it (`only` lists, or `hide` lists that
   leave it out), and checks `useProjectExperience(projectId).shows(part)`
   (or `useHomeExperience()` on workspace pages) before it renders. Hiding is
   visual only: never gate what someone may do on a layout. Nouns in copy
   use `experience.word(...)` where a layout can rename them.

## Restraint

Everything on a screen is there to say where you are, what state something
is in, or what to do next. If a thing is drawn only so the page looks
designed, take it out. The habits to watch for, each with its rule:

- **Labels over headings.** No small label above a title (an eyebrow or
  kicker), in any case or font. The title says what the section is.
- **Marks for the usual state.** A chip, dot or badge says something changed
  or needs someone: Waiting on you, Failed, Signed out, Overdue. What is
  normal gets no mark: an idle agent is its name, a passed check is a tick, a
  live connection shows nothing. Only something in flight moves (a spinner, a
  working agent's ring, writing dots, a loading shimmer).
- **Decoration.** Flat fills: no gradient, glass, glow or pattern, and no art
  beside a form. Icons come from the kit, one weight; an emoji is only ever
  someone's data (a reaction, a status, a project's icon).
- **Boxes.** Space and type separate things before a border does. One card
  surface, never a card inside a card, and no row of matching cards where a
  list would do.
- **Words about the product.** No slogan, greeting or sales word (seamless,
  effortless, supercharge and the like), and nothing about how the app is
  built unless the person has to act on it. A line under a heading earns its
  place by adding a fact; if it only says the heading again, delete it. The
  same goes for a hint beside a button.

`src/styles/designSystem.test.ts` and `src/copy.test.ts` hold the parts of
this a test can read (uppercase labels, gradient fills, endless animation,
sales words, emoji in components). The rest is the review each page gets.

## Theme

Quiet is the default: "Match system" shows Quiet in light mode and Quiet dark
in dark mode. It is calm and businesslike, and everything new is designed in it
first. A look is a theme and a few choices (`docs/theming.md`, "Choices"):
Workroom leads with conversation, Ledger with density and Paper with reading;
Desk puts everything on one screen, Studio and Arcade are the playful ones and
Terminal the plain one. A choice changes how a piece is drawn,
never what it can do, and a new piece has to hold up in every one of them.
The other built-in themes are Frame, Indigo, Midnight, Daylight, Evergreen and
Graphite, plus classic editor themes (Nord, Dracula,
Solarized and others) loaded only for people who pick one. Anyone can make a
theme of their own on the Appearance page. A theme sets any token for light
and dark, and can add CSS on the published part names. `docs/theming.md` is
the contract, and `docs/frontend/theme-and-tokens.md` explains how a theme
resolves. A new shared piece gets its part name in `src/theme/contract.json`,
and `src/theme/contract.test.ts` fails without it.

## Color

Tokens live in `src/styles/tokens.css`, generated from the design system's
`tokens.json`, and are grouped by region:

- Rail: `rail-bg`, `rail-fg`, `rail-tile`, `rail-tile-active`, `rail-indicator`.
- Sidebar: `sidebar-bg`, `sidebar-fg`, `sidebar-fg-strong` (unread),
  `sidebar-fg-muted` (labels), `sidebar-hover`, `sidebar-active-bg` +
  `sidebar-active-fg`, `sidebar-border`.
- Content: `content-bg`, `content-fg`, `content-fg-muted`, `content-hover`,
  `content-border`, `control-border`, `surface-raised`, `surface-sunken`,
  `highlight-bg` (messages that mention you).
- Accent: `accent`, `accent-hover`, `on-accent`, `accent-soft`, `link`,
  `focus-ring`, `mention-fg` + `mention-bg`.
- Signals: `badge-bg` + `badge-fg` (mentions, New, Needs you), `presence-online`,
  `agent` + `agent-soft` (the Agent tag), `agent-working` (activity),
  `success`/`warning`/`danger` with `-soft` fills.
- Identity swatches `swatch-*` color avatars and project tiles.

Components read `--r-bg`, `--r-fg`, `--r-fg-muted`, `--r-hover` and `--r-focus`,
which `data-region="rail|sidebar|content"` sets, so one control works in every
region. Menus, dialogs and the composer always use the content palette.

## Typography

Figtree (variable) for everything, JetBrains Mono for code, branches and IDs,
both self-hosted. Paper sets its titles in Source Serif 4 (`public/fonts`),
which loads only with Paper. Set type with one `font: var(--t-*)` shorthand; each follows
the text size setting through `--text-scale`. Sentence case everywhere; no
uppercase eyebrows.

| Style | Size / line | Weight | Use |
| --- | --- | --- | --- |
| `--t-display` | 28/36 | 700 | Document titles: a task, a page |
| `--t-headline` | 24/32 | 700 | Page titles (`PageHeader`) |
| `--t-title` | 18/24 | 650 | Dialog titles, page sections (`Section`) |
| `--t-heading` | 15/22 | 600 | Card titles, small sections |
| `--t-body` | 15/22 | 400 | Messages, descriptions, anything read |
| `--t-ui` | 14/20 | 500 | Controls, rows, menus |
| `--t-ui-strong` | 14/20 | 600 | Buttons, row titles, names |
| `--t-label` | 13/18 | 600 | Field labels, column headers |
| `--t-small` | 13/18 | 400 | Secondary lines, hints, meta |
| `--t-caption` | 12/16 | 500 | Timestamps, counts |
| `--t-caption-strong` | 12/16 | 600 | Group labels, small emphasis |
| `--t-tag` | 11/14 | 600 | Chips and tags |
| `--t-code` | 13/20 mono | 400 | Code blocks |
| `--t-code-sm` | 12/16 mono | 500 | Keys, branches, ids |

To change one part, follow the shorthand with a token:
`font: var(--t-small); font-weight: var(--weight-semibold);`. Weights are
`--weight-regular` 400, `--weight-medium` 500, `--weight-semibold` 600 and
`--weight-bold` 700 (titles only). Big titles take
`letter-spacing: var(--tracking-tight)`.

## Space, corners and depth

Spacing is a 4px grid: `--space-1` 4, `-2` 8, `-3` 12, `-4` 16, `-5` 20, `-6`
24, `-8` 32, `-10` 40, `-12` 48. The half steps `--space-half` 2, `--space-1-5`
6 and `--space-2-5` 10 are for dense controls (chips, menu items, rows). Lay out
siblings with `gap`, not margins. Between page sections 24 (`--space-6`), inside
a card 12–16, between a label and its field 6.

| Radius | px | Use |
| --- | --- | --- |
| `--radius-xs` | 4 | Tags, kbd, inline code |
| `--radius-sm` | 6 | Buttons, fields, menu items |
| `--radius-md` | 8 | Cards, row lists, menus, popovers |
| `--radius-lg` | 12 | Dialogs, page marks |
| `--radius-full` | — | Chips, avatars, badges, switches |

Depth is three shadows, each a theme slot: `--shadow-card` (a 1px lift for
cards and row lists in light themes, none in dark ones, where the border does
the work), `--shadow-popover` (menus, pickers, tooltips, toasts) and
`--shadow-dialog` (dialogs and drawers). Stacking uses the `--layer-*` tokens.

**Focus** is one ring everywhere: `outline: var(--focus-width) solid
var(--r-focus); outline-offset: var(--focus-offset)`, which `base.css` already
gives every link, button and field. Inside a box that clips its children use
`outline-offset: calc(-1 * var(--focus-width))` or `box-shadow:
var(--shadow-focus)`. Never remove an outline without drawing one of these.

## Layout

One sidebar (264px, or 72px narrowed to its icons) on every page. At its top
are the five places everything belongs to: Home, Chats, All my tasks, All docs
and Agents (`shell/places.ts`). Then your projects by name, each unfolding to its tasks,
docs and channels, and the people and agents you talk to. Where a place holds
more than one page, they are tabs over the page (`PlaceTabs`), not more rows.
Whatever has no row of its own is in the project's menu, so nothing is out of
reach and nothing unused takes space. Header 52px, details panel 420px, message line
length capped at 760px. Conversation pages own their scrolling: header and
composer stay put, the timeline scrolls and stays on the newest message.

Phones (860px and below): the five places are tabs at the foot of the screen,
and the sidebar is a drawer behind the menu button that stays open when you
unfold a project, so the next tap chooses a channel. Channels keep the menu button. Inside a thread or direct conversation, the
pinned back arrow returns to its parent and the composer takes the space of
the bottom tabs. Other pages get one thin bar that names the place or the
project and carries the page's own actions, so there is no second title row. Details open as a drawer on the right when the page's own
toggle is pressed. Swipe right to open the drawer, left to close it. Touch
screens get 44px controls and menu items (40px buttons), no tooltips or
hover-only controls, 16px fields (iOS zooms into smaller ones), and a tap on a
message shows its toolbar. Menus and pickers sit above drawers and dialogs
(`--layer-popover`). The app is installable (manifest,
`public/sw.js`), follows the keyboard on iOS, and keeps clear of the home
indicator.

Other pages use `.aw-page` with a `PageHeader`, at one of three widths
(`--size-page-*` tokens):

| Width | Class | Max | For |
| --- | --- | --- | --- |
| Reading | `.aw-page--reading` | 760px | One column to read or fill in: New project, New task, New message, Search, All projects, Pages and Decisions, archived conversations |
| Wide | `.aw-page` (the default) | 1120px | Everything else: Home, a project's overview, My work, Later, Runs, Whiteboards, Agents |
| Full | `.aw-page--full` | the window | Lists and boards: Tasks, Milestones, Timeline, Planning, Inbox |

Every page is centred in the space beside the sidebar. Tabs of one area share
a width, so their title and New button don't move when you switch tabs (Tasks,
Milestones, Timeline and Planning are all full; Pages and Decisions both
reading). Settings keep their own 880px column (`--settings`) beside the
settings navigation.

Page headers are quiet: an icon tile (or a mark), the title, and actions on
the right. What a page is for is said in its empty state, not under the title;
only settings pages keep one sentence there, and a page may show facts (a
version, a role). On phones the title and actions share a row while they fit.
Toolbars on phones keep one row (search, Filter and a View options button that
opens a sheet with the rest), and list rows go to two lines: the title, then
the key and status.

Settings are one area with its own navigation in three groups (Account,
Workspace, Project). Each lists the pages people change day to day; the rest
fold behind "N more", open while you are on one of them (`NAV_CLUSTERS`), and
search finds them all. A group's name opens and closes it and says which
workspace or project it is about; the group you're in starts open and the
others closed, so the list fits a window. A settings page's header shows the
icon its navigation row shows (`PageIconContext`). A page header's title is as
tall as a button, so tabs and lists under it sit at the same height whether
or not the page has actions; the first section under a header has no rule
above it. A task reads like a document: the
title and description are edited in place, a properties panel sits on the right
(under the title below 1100px), and a save bar appears at the bottom only when
there are unsaved edits.

### Recognition and reading order

- Render project identity with `ProjectInitials`. It understands a chosen
  symbol and color, an existing emoji and the project key fallback. Pair it
  with a name, or give an icon-only link the full accessible name. Let people
  change the mark with `ProjectIconPicker` wherever they create a project.
- In a work list, keep the title and its identifying key readable together.
  If every item in the section belongs to one project, the section can name
  it once. In mixed results each row needs its own context. Keep the fields
  lined up even when a short title leaves room on its line.
- Make the next action clear from the content. For example, a message preview
  needs the sender and the words they wrote. An agent directory needs a way to
  message the agent. Keep connection settings in management.
- Opening a preview and returning should preserve the filter, selected row,
  focus and unsent text. A phone's Back action should dismiss a preview once.
  Check the whole trip, including Back after following a link in the preview.

## Components

Below 1120px, details open over the workspace so the conversation keeps a readable width.
At 860px and below, navigation also becomes a drawer. A resize can dock an open panel
without changing its contents or the user's saved width. Menus, pickers, sheets and
composers follow the visible viewport when the keyboard is open.

When the latest linked task in the loaded messages is above the viewport,
one line above the message box jumps to it. Hide the line while its preview
is visible, new messages are waiting below or the phone keyboard is open.
From the message box, Shift+Tab reaches the action when there is a preview.
Focus lands on the link with the original message in view.
Enter opens the details. Back or Escape returns to that link, even if another
message has arrived. End on a message or link returns to the message box.
Keep task links usable in a new tab and honor the current layout and the
linked space’s layout.

The core set, with what each one is for. Their variants and states are all on
`/design-system`.

| Component | Variants and sizes | States | Notes |
| --- | --- | --- | --- |
| `Button`, `ButtonLink` | primary, secondary, ghost, danger; sm 28, md 32, lg 40 (36/40/44 on touch) | hover, pressed, focus, disabled (grey in every variant), busy (keeps its color, shows a spinner) | One primary per view. An empty state's button is secondary when the header already has the primary. Ghost in rows, toolbars and section headers. Danger only to confirm what can't be undone. Labels are verbs. |
| `IconButton` | sm, md; `pressed` | hover, pressed, expanded, focus, disabled | `label` is its name and tooltip. |
| `FormattingToolbar` | Editor tools in one horizontally scrolling row | One Tab stop, arrows, Home and End skip disabled tools | See the Markdown editor in the gallery. Keep the text selection when using a pointer. Touch targets are 44px. |
| `useRovingButtons` | Toolbars and groups of built-in theme choices | Tab enters at the last tool or active choice. Arrows, Home and End move focus. Enter or Space activates a button. | Keep theme browsing free of preference changes. Use the same keys in Appearance and the gallery. |
| `TextField`, `TextArea`, `SelectField` | 40px; `compact` 32px for toolbars; `prefix`, `mono` | focus, invalid (`error` replaces `hint`), disabled | Always a visible label, or an `aria-label` in a toolbar. |
| `Checkbox`, `Switch`, `SegmentedControl` | — | checked, focus, disabled | Checkbox saves with a form; Switch applies at once; SegmentedControl switches views (arrow keys move). |
| `PageHeader` | `icon` tile or a `mark` (project, avatar) | — | Title and actions on the right; a sentence under it only on settings pages. Every page starts with one. |
| `Section` | `description`, `actions` | — | A page's titled parts. `actions` are ghost `sm` buttons. |
| `RowList` + `Row`, `DetailList` | `flat` for a work list, framed for a self-contained group | hover and focus when a row links somewhere | Keep the full row clickable and leave secondary actions individually reachable. |
| `RowLabel` | single line or `wrap`, optional two-line preview | inherits selection and unread state | Use for names in navigation, notifications, conversations and settings. Show the name once, then context a reader can act on. |
| `.aw-card` | — | — | A single raised box (a form, a one-time token). |
| `StatusChip`, `Badge`, `ActorTag` | chip tones muted, agent, warning, success, danger; badge mention or neutral | — | Chips name a state; badges count; tags mark who (Agent, App). |
| `BoardColumnPicker` | native column list and counts | follows horizontal scroll | Let people jump between distant columns on narrow boards without moving the page vertically. |
| `ActivityRow` | summary, time, optional evidence | quiet, agent, success, warning, failure | Use in the timeline and runs. Let the result lead and keep command output behind a disclosure. |
| `Decision` | context, title, evidence, actions | waiting, actionable, settled | Use for questions, approvals and suggested edits. Mark attention only when the reader can act. Show the change and its reason before the buttons. |
| `Banner`, `EmptyState`, `ErrorState`, skeletons | banner tones info, success, warning, danger, agent, offline | — | Loading is a skeleton shaped like the page; empty names the next step; errors say the cause and offer Try again. |
| `CommandMenu` | a command (one line) or a result (`line`: two) | active, busy, empty | A result leads with its name, then where it is and the words that matched, with its age at the end. A person or DM shows their face. Results stand in one list, whatever their kind; `MarkedText` marks the words. |
| `Dialog`, `ConfirmDialog`, `Menu`, `Popover`, `Tooltip`, toasts | `Dialog detail` for reviewing a linked item | open, focus trapped and restored | Escape closes one layer. A detail supplies a pinned bar and returns to the initiating link without moving the timeline. |

In `src/ui/`: `Icon` (Lucide), `Button`, `IconButton` (with tooltip),
`Tooltip`, `Menu` (portal, arrow keys), `Dialog` (focus trap; `onSubmit` makes
it a form), `TextField`, `TextArea`, `SelectField` (all with an optional
leading `prefix`), `Checkbox`, `Switch` (for settings that apply at once),
`SegmentedControl`, `Avatar` (round for people, square for agents),
`AvatarStack`, `ActorTag`, `Badge`, `Dots`, `StatusChip`, `Banner` (takes a
ref, so an error can take focus; `onRetry` adds "Try again"), `EmptyState`,
`ErrorState` (`error` explains the cause in plain words, `onRetry` adds "Try
again"), `ConfirmDialog` (for what can't be undone; focus starts on Cancel),
`ConversationIntro`, `MessageSkeleton` (chat only), `PageHeader`, `Section`,
`PageTabs`, `ButtonLink`, `DetailList` (label and value pairs) and `RowList` +
`Row` (bordered lists of projects, members, repositories and links; a
`.aw-row__link` makes the whole row clickable). Text helpers: `countLabel`
("1 task", "3 tasks"), `plainPreview` (Markdown as one plain line for list
rows, quotes and toasts), `formatShortcut` ("⌘↩" on a Mac, "Ctrl+Enter"
elsewhere) and the date helpers in `ui/time.ts`.

Conversation pieces in `src/conversations/`: `ConversationHeader`,
`ConversationTimeline` + `TimelineEntries` (day dividers, New line, grouping,
hover actions, message links), `ActivityRow` for worker and system events,
`ReplyStatusList`, `StructuredComposer` (inline @mentions and # tasks),
`ThreadDialog`. Thread pieces in `src/threads/ThreadPresentation.tsx`:
`RunCard`, `ApprovalCard`, `RunBadge`, `ThreadDetails`. Task marks in
`src/work-items/WorkItemIcons.tsx`: `StatusIcon` (a circle that fills as work
moves from backlog to review, checked when done) and `PriorityIcon` (signal
bars, a red square for urgent). Loading and error states for project pages are
`ProjectPageLoading` and `ProjectPageError`.

## Loading

Opening a page should feel like turning to it. What a page needs is asked for
once and early, and what is known shows while it is freshened.

- **List a page's first reads on the server.** `GET /api/v1/start` answers
  everything a page reads in one request, before the app's code has loaded.
  Add a new page, or a new read, to its arm in
  `apps/server/src/start/screens.rs`, written as the page asks for it. The
  page's own queries don't change. `e2e/start.spec.ts` fails with the names
  of the reads a page still asks for itself.
- **Don't make one read wait for another.** Ask with what the address says.
  If a page needs an answer to know what to ask next, give it an operation
  that answers both.
- **Pages and large parts load with `lazyPart`** (`src/app/lazyPart.ts`), and
  say what waits in their place. React's `lazy` keeps a page back 300 ms once
  a fallback has shown; it is for dialogs, menus and extras.
- **Links warm themselves.** Resting on a link in the app loads the page's
  code and reads. For anything that opens a page without a link, call
  `warmPage(address)` when it becomes likely.
- **Keep what you have on screen.** A page that has been read shows at once
  from the cache and freshens. Share one query's options between the page and
  whatever warms it (`src/projects/homeQueries.ts`), so both mean the same
  entry. A skeleton is only for a page nobody has read yet.

## Motion

`--duration-fast` 120ms for hovers, `--duration-standard` 180ms for menus and
tooltips, `--duration-slow` 260ms for dialogs and drawers, all with
`--ease-out`; `--duration-fade` 1200ms for a highlight fading out. Motion reports state (writing dots, a working agent's
ring). Every animation has a reduced-motion fallback.

## Copy

Plain, specific, sentence case. Name things the way people see them: "Mention
someone", "Start a thread", "Message #design". Agent states are plain verbs:
"Muse is writing a reply…", "Muse passed", "Muse handed this back". Errors say
what failed and what to do ("The reminder wasn't set. Try again."), never just
"That didn't work", and only blame the connection when it's the connection.
Never "Actor", "durable" or "AI", and never a harness, provider or model name
that isn't the data being shown (Claude and Codex are examples, not the
product).

One word for each thing:

| Thing | Say | Not |
| --- | --- | --- |
| Unit of work | task ("New task", "3 tasks") | work item, issue |
| Container | project, lowercase in a sentence | Project mid-sentence |
| Top level | workspace | organization |
| Agent work | run (Launch is only a button verb) | launch as a noun, worker |
| Who does it | agent | bot, worker, Actor |
| A drawing | whiteboard (board is the task board) | board |
| Sign-in name | username | login name |
| Waiting on a person | Needs you | needs attention, waiting for you |
| Spelling | canceled | cancelled |

Buttons are verbs: "New X" opens a form and its submit says "Create X"; Cancel
in a dialog is secondary. Toast titles have no full stop. Reversible actions
(archive, trash, mark done) happen at once with Undo in a toast; ones that
can't be undone (delete, revoke, remove someone) ask in a `ConfirmDialog`.
