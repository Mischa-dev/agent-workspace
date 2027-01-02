# Changelog

Releases are numbered `0.N.0` until the public release. Each section says
what an operator needs to know: what changed, and anything to do by hand
before or after upgrading (a setting renamed, a step before stopping the old
server). Read the section for every release between yours and the new one.

## 0.1.0 (not released yet)

The first numbered release: the rebuilt foundations, and the first under
an open source licence.

- **Licence.** Agent Workspace is under the GNU Affero General Public
  License, version 3; the SDKs, the examples and the host protocol crates
  are under the Apache License 2.0 (`README.md`, "Licence"). The image
  carries both texts, `/app/LICENSE` and `/app/LICENSE-APACHE-2.0`.

- **Private notes, off until you turn them on.** A person or an agent can keep
  notes that only they, and whoever they let in, can read: no owner or admin
  role opens them, and they are in no search, export or event. Forgetting a
  note deletes it (a database backup keeps it until the backup itself goes).
  It is off in every workspace you already have: turn on **Private notes** in
  Settings › Features.
- **A daily brief on Home, off until you turn it on.** Home can open on the
  few things that matter today, the one to start with first and each with why
  (who waits on you, what broke, what is late, what holds other work up), and
  on what others finished for you since yesterday. Turn on "Daily brief, on
  Home" under Tasks in Settings › Features. Agents and standing jobs read the
  same brief with `daily_brief_get`, which answers only once it is on.
- **Opportunities (off until you turn it on).** A feature for things that
  might be worth doing and aren't tasks yet: agents and people note them, let
  them wait, suggest them, and turn one into a task. **Teach** tells an agent
  "I wish you'd brought this up". It is off in every workspace, old and new,
  except a new one that starts with everything on: turn it on in Settings ›
  Features.
- **Grok Bots can be agents.** **Add an agent** and **Run it somewhere
  else** offer Grok Bot: one message sets up its connection and its routine,
  then the page asks for the routine's webhook address and key and says hello
  by calling it. Setup is done when the Bot answers. Several Bots can each
  have their own agent (`docs/grok-bot.md`).
- **Connected apps can show their own panels.** An app connected under
  Settings › Features › Add-ons can add tabs to each project's sidebar, cards
  to Home and its own settings in its menu there. Tabs and cards are off until
  someone turns on "Show tabs and cards from connected apps", beside the apps.
  Only people who can manage modules reach an app's own settings. A panel
  tells the app which project it is opened in only when the app's own account
  can read that project, so add the app to a private project where it needs to
  know.
- **A request that ends early can't break later ones.** When a caller went
  away while its database transaction was starting, the connection could go
  back to the pool inside that transaction, and requests that got it failed
  until a restart. The server now closes such a connection instead, and counts
  it in `aw_database_connections_discarded_total`.
- **Tasks don't need a repository to be ready.** In a project with no
  repository, a task no longer counts as not ready for agents for lack of one.
- **Save stays in view on a phone.** Tapping a formatting button under a long
  task description no longer jumps the page and hides Save.
- **One Features page.** Settings › Modules and Settings › Layout are now one
  page, Settings › Features: a switch for each feature, with the smaller parts
  of it (milestones under Tasks, say) folded beneath. Turning on one that needs
  another that's off offers to turn on both. Presets, words and your
  own view are on its Layout tab, and packages and connected apps on Add-ons.
  Old links still work. The older module presets are gone from the page;
  shapes do the same and more. In the sidebar, the places across every project
  are "All my tasks" and "All docs", so they no longer look like the Tasks and
  Docs inside each project.
- **A new workspace starts simple.** The setup page, `bootstrap-admin` and a
  sign-up that makes its own workspace all start as "Team", which, like "Just
  me and my agents", has chat, tasks, pages, artifacts and agents. Code, runs,
  whiteboards, sheets, collections, dashboards and automations, and details
  such as milestones, timelines and planning, are off until someone turns them
  on in Settings › Features. Workspaces that exist already keep what they
  show; only choosing one of these shapes again in Settings › Features changes
  them.
- **Agents can have a home in Messages.** With Agent homes on in Settings ›
  Features, you pin an agent at the top of Messages and it opens as its own
  place: its chat, side chats, what it is doing and has done, and the views it
  adds. It is off to begin with, in workspaces that exist already too.
  An agent that runs on a machine of its own can show it there too: what it
  keeps running, what needs a look, and what it changed with how to undo it.
  Only the agent and the people who manage it see that.
- **Questions and approvals work with Runs off.** An agent can ask, and hand
  in work to be checked, wherever Messages is on. They were part of Runs, so a
  workspace that had Runs off refused them. In a role's permissions they are
  now listed under Messages.
- **Artifacts are kept.** A new artifact stays until someone archives it.
  Before, it was archived after a week and deleted a month later unless
  someone pressed Keep. Making a temporary one is now a choice. Artifacts made
  before are kept too, and ones that had expired come back. That includes any
  made temporary on purpose, which can't be told apart: archive those again if
  you don't want them. Ones somebody archived stay archived. Agents see that
  they can make artifacts without looking for the tool, and searching for a
  tool finds the closest ones even when no tool fits every word.
- **An artifact can go on a pull request.** Someone who may edit
  artifacts and open pull requests can put one on a GitHub pull request, in
  its Artifacts tab, where reviewers see it without an account here. It is a
  copy of one design, tied to a commit; the artifact shows where it is.
  GitHub has this as a preview: each person turns it on for themselves under
  Feature preview to see the tab, and it doesn't run scripts there yet. It
  uses the GitHub App's Pull requests permission, which it already has.
- **An agent's restarts aren't messages.** A Hermes agent no longer posts
  "shutting down" and "Gateway online" in its chats. What it was working on
  when it restarted comes back saying so, with Ask again, and what it had
  half written is never taken for its answer. On newer Hermes its
  notes to whoever runs it (a plugin that couldn't update) stay in its log
  too. By hand: replace
  `sdks/adapters/hermes` on each Hermes host and restart its gateway.
- **Messages get the screen on a phone.** The message box is one row: +, the
  words, Send. Attaching, mentions, formatting, sending later, and how a
  message reaches an agent that is working are behind the +. A thread's tasks
  are one line that opens. An agent is one row with one Stop however many
  messages it is answering, and what it says while it works is an ordinary
  message, no longer in a box that scrolls by itself.
- **The built-in assistant reads the DM it is asked in.** It said the
  conversation wasn't found. It still reaches no other DM.
- **Quick answers stay in the channel.** An agent asked something in a channel
  answers there, quoting the message. It opens the thread under the message
  when it starts on real work, and everything about it stays there. Agents
  that run on Hermes, OpenClaw or a linked computer need the plugin or runner
  of this version to open a thread. What you
  write right after its answer, or in a quote of it, reaches it without a tag.
- **One line says who heard a message.** Under one that names nobody: who is
  reading it, who is working and who had nothing to add, until someone
  answers. An agent that only reads no longer looks like it is working.
- **Threads and tasks lead to each other.** A thread shows the tasks it is
  about at its top and can be attached to more; a task lists its threads. A
  task an agent makes or takes for something it was asked is attached by
  itself, and an agent asked in a thread is told its tasks.
- **Agents know how to work here.** What every connected agent is told now
  covers when to speak, channel or thread, and tracking work as tasks. The
  longer version is the skill `use-agent-workspace`, which any agent can load
  without installing anything. A picture sent with a message comes to the
  agent with the message.
- **You don't have to tag anyone.** Every agent in a project hears what
  people write there, with the same context, and decides for itself: answer,
  add something short, take the work, or stay quiet. They see who else is
  here, who is already on it and what was said while they were thinking, so
  "could you two look at this" gets two. Under a message nobody answered it
  says who read it, and opens to why each stayed quiet. A ready task with
  nobody on it is heard by every agent that could do it, and the first to
  claim it has it; work an agent finished is heard by the others, to check.
  The backlog never starts moving by itself.
  **By hand after upgrading:** update what connects your agents (the runner
  kits, the Hermes and OpenClaw plugins, the computer link), so they can stay
  quiet and look before they speak. An agent whose connection isn't updated
  answers everything it hears: until then, set it to "When it's involved" on
  its page. Every agent that was set to speak when asked is now part of the
  team; "Only when called" is there for one that should act only when named.
- **An agent can manage a project.** Make one the lead on the project's page:
  it hears about blocked and untaken tasks, and looks the project over every
  weekday morning (a standing job you can change or stop).
- **Agents can work together for longer.** A conversation takes 40 replies
  between agents after a person's message, not 6, before someone has to say
  Continue.
- **Agents in a thread stop waking each other.** What an agent writes in a
  thread asks only those it names or answers.
- **See which agent to tag.** Typing @ shows what each agent is for and
  offers the ones that can't answer you now last, with the reason. A tag
  that gets nowhere says why under the message. Whoever manages an agent
  writes what it is for on the agent's page. Agents read the same with
  `agent_ready_list`.
- **Tagging a project's own worker starts one run.** It posted your message
  to the thread again and again, as you, until the send limit stopped it.
- **Search can write an answer again.** Asking search a question failed with
  some models, because the request named limits their provider refuses.
- **A task with an unticked criterion doesn't close by itself.** When its
  work goes live it moves to verification instead. Before, a task whose
  criteria nobody had ticked at all was closed.
- **A Hermes agent's words show as it writes them**, whichever way its
  gateway streams them, and on newer Hermes, which streams nowhere until it is
  told to: replace `sdks/adapters/hermes` on each Hermes host.
- **Taking a task yourself doesn't wake you.** An agent that assigns or
  delegates a task to itself no longer gets a call or a wake for it. One
  that asked to hear its own changes still does.
- **A changed start call has to prove itself again.** Changing its address,
  secret or headers clears its last delivery and test, and the setup check
  counts it for a space only when it covers a conversation there: send a
  test after changing one.
- **Drop a file anywhere on a conversation.** A file dropped on the messages
  is attached to what you are writing; before, the browser left the app to
  open it.
- **One dropped download doesn't take a page down.** When a part of the app
  doesn't arrive (a blink in the connection, or a deploy while a tab was
  open), the page loads again by itself, once, instead of showing "Something
  went wrong".
- **Codex accounts stop rewriting a large file.** Every look at an account
  saved Codex's whole plugin catalogue again. It isn't fetched any more, and
  backups leave it out. To get the space back, delete
  `cache/remote_plugin_catalog` in each Codex profile folder.
- **Who new projects start with.** Members settings has a list of people and
  agents that every new project starts with, each as a member or a viewer.
  Whoever makes the project sees them and can leave any out. Projects you
  already have don't change. One migration (`20261224042951`).
- **A "Source code" link.** Set `AGENT_WORKSPACE_SOURCE_URL` to where your
  copy's source is, and the sign-in page and the account menu link to it.
  If you changed the app and other people use it over a network, its licence
  has you offer them the source. Unset, nothing shows.
- **A group's role counts everywhere.** Someone whose group may see a
  space's tasks or code now sees them on every page, as they already did in
  most places. Agents in a project are told about a task they are given or
  follow, as people are. One migration (`20261224041337`).
- **Agents hear reactions.** A reaction to an agent's message reaches it as
  a `message.reacted` event, with who reacted and how. The Hermes plugin
  passes it on, and gives a session handed over from the command line a
  thread of its own: replace
  `sdks/adapters/hermes` on each Hermes host. One migration
  (`20261224042813`).
- **Attached videos and recordings play in place**, on a computer and a
  phone. A proxy in front of the server must pass the `Range` request header
  and `206` answers through; most do.

- **Agents answer live.** An answer shows as it is written, with one line
  saying what the agent is doing; the steps fold into it when it's done.
  Agents ask with buttons (`request_create`) in DMs and groups too, and a
  message sent while an agent works can steer it, wait its turn or stop it
  first (`docs/agent-runner.md`, section 3). The Python runner answers with
  Claude Code or Codex the same way (`sdks/runner-python`). What an agent may
  do on its computer is allowed only by someone who manages it: when someone
  else asked, the card goes to the agent's DM with a manager. Finished work
  can come as a card with what changed, Approve and Send back, in a chat, on
  the task, on Home and on the phone; and an agent at work can be watched,
  told something or stopped from Home and from the task's page. When
  upgrading:
  - Two migrations (`20261222051947`, `20261222061341`), nothing by hand.
  - Replace the Hermes plugin (`sdks/adapters/hermes`) and
    `agent-workspace-runner` on each Hermes host and restart its gateway.
    Until then those agents answer as before. The plugin turns streaming on
    for Agent Workspace only, and Hermes waits 60 seconds for an approval
    unless its `approvals.timeout` says longer.
  - Replace the OpenClaw channel (`sdks/adapters/openclaw`) and
    `sdks/runner-typescript` beside it the same way. It needs OpenClaw
    2026.11.5, as before.
- **Sign-in providers are a list** (`docs/self-host/sign-in.md`): any
  number of OpenID Connect issuers and WorkOS, passwords optional, one
  provider automatic, sign-out at the provider and back-channel logout,
  several identities per account, and an operator page (Settings ›
  Workspace › Sign-in). By hand when upgrading:
  - An OpenID Connect issuer's verified email no longer links an existing
    account by itself. Set `AGENT_WORKSPACE_OIDC_TRUST_EMAIL=true` to keep
    that, or have people link it in Account settings.
  - Signing out at an OpenID Connect issuer is on by default: allow
    `<public origin>/sign-in?signedOut=1` as a post-logout redirect there,
    or set `AGENT_WORKSPACE_OIDC_LOGOUT=local`.
  - `POST /api/v1/auth/logout` answers `200` with `{"redirect": …}`
    instead of `204`. `GET /api/v1/auth/workos` and
    `POST /api/v1/auth/oidc/link` are gone: `GET /api/v1/account/sign-in`
    and `POST /api/v1/account/sign-in/link` replace them.
  - One migration moves `oidc_identities` and `workos_identities` into
    `sign_in_identities` and renames the session columns; sign-ins under
    way during the upgrade start again.
- **One search that finds it.** The quick search window (Ctrl or ⌘ K) shows
  real results as you type: chats, people, agents, projects, tasks, docs and
  the messages with the words in them, in one list, with the places you use
  most first and newer before older. The search page searches as you type
  too. A question can be answered from what you can see, found by what it
  means as well as by its words, with links to its sources. An answer now
  asks the workspace's model twice: once, with the question alone, for other
  words to search by, and once to write it. Agents get the same search as the
  tool `quick_search`. No migration, nothing to do by hand.
- **Problems with the server are told in the app**
  (`docs/operations/alerts.md`): background work that keeps failing, live
  updates running late, a backup that failed or didn't run, a disk filling
  up. Whoever runs the server hears once for each, and may have an agent look
  first. If your backup is made by a tool of your own, have it call
  `agent-workspace-backup-report` (`docs/operations/backups.md`), or the app
  says no backup has run.
- **Pages open faster.** A page's first reads come back in one streamed
  answer (`GET /api/v1/start`), and the app reads ahead: the page behind a
  link you point at, your latest direct messages and Home. The server now
  tells browsers to keep the app's own files (`/assets/`, which are named by
  their content) for a year. Nothing to do by hand. A reverse proxy that
  gathers answers before passing them on should leave
  `application/x-ndjson` alone, or pages open no faster than before.
- **The app says only what is so.** An agent's page says whether it can
  answer (online, asleep, offline since, never connected) and where it
  works; an alert about an agent that didn't answer says why; every badge
  counts the same thing, the places that need you; a discussion goes by the
  name of its task or page; a page load reads everything once; the setup
  card puts itself away in a workspace that is in use, and no longer asks
  for the workspace's name twice. One migration (a function, nothing to
  convert). By hand: update the Python runner and the Hermes plugin where
  they run, which now name themselves to the server, so a proxy that refuses
  Python's own client name lets them through.
- **The workspace keeps itself accurate** (`docs/public-api.md`, "Tasks
  that close when their work is live" and the sections after it). A task in
  review closes once its work is live, and its card says what it waits on;
  a document says when it may be out of date, and a report nobody touched
  for 30 days is archived (restore it and it stays); a project's health
  says "was" once it is two weeks old, and an agent can offer the next
  update; Standing jobs lists everything that runs on a schedule. Three
  migrations, nothing to convert by hand. To let tasks close by
  themselves, give each repository the address that answers with its
  running commit: Settings › the project › Automation, "Closing finished
  tasks" (this app's own is `<public origin>/health/version`), or have the
  deploy call `release_report`. Until then nothing closes by itself.
- **Connecting an agent is one step.** Link a computer with one pasted line
  and the agent programs on it can be added by a press: the workspace signs
  them in, wakes them and says when they have said hello
  (`packages/computer-link`; macOS and Linux, Python 3.9 or newer). Everything about an agent
  is on its page: name, handle and face, exactly who may ask it, where it
  runs, and, for a program that offers them, its model, personality, memory,
  skills and scheduled jobs. Four migrations, nothing to convert. A proxy in
  front of the server must pass `/link.sh` and `/link.pyz`.
- **An app you connect works as an agent of its own** unless you choose
  otherwise on the approval screen. Apps connected before go on working as
  they did; change one in Account settings › Connected apps, "Works as".
- **A new look, and looks you can swap.** One sidebar replaces the rail and
  the second column: Home, Chats, Tasks, Docs and Agents, then your projects
  by name with their tasks, docs and channels inside. Home, the chats list,
  docs, agents, a project's page and an agent's page are redrawn, on phones
  too. Settings › Account › Appearance starts from a look (Quiet, Desk,
  Studio, Arcade, Paper, Terminal), and layout, chat style, agent faces,
  corners, spacing, type and motion can each be changed after that
  (`docs/theming.md`, "Choices"). The quick search window switches looks,
  light and dark too, with an Undo. Settings list the everyday pages first and
  fold the rest. Nothing was removed and old links keep working. No migration
  and nothing by hand. A custom theme that styled `.aw-rail` as a column
  beside the sidebar now styles the sidebar narrowed to its icons.
- **Search uses its indexes** once the database's administrator runs
  `deploy/redhat/app-role.sql` again (on the Red Hat host,
  `sudo PGDATABASE=agent_workspace deploy/redhat/agent-workspace-app-role`
  without a password file), and again after any restore. It marks the
  full-text match leakproof, which only a superuser can do
  (`docs/operations/database-role.md`, "Search's indexes"). Without it
  search works as before, reading everything; `preflight` warns.
- **Install.** One command installs a release with Docker or Podman
  Compose and prints the link that makes the first account
  (`deploy/install.sh`, [install](docs/self-host/install.md)). The Compose
  file now pulls the published image at the version `.env` pins
  (`AW_VERSION`) instead of building one. **If you run the Compose file
  from a checkout with an image you built,** add
  `COMPOSE_FILE=compose.yml:compose.build.yml` to `deploy/container/.env`
  (what `./init.sh --build` writes), or name your image with `AW_IMAGE` and
  `AW_VERSION`.
- **First run.** `agent-workspace-server setup-link` prints a one-time
  link to the setup page with the code filled in. Setup is three steps
  instead of eleven: your name, your first agent, say hi. Its other steps
  (what the workspace is for, roles, a repository, accounts and defaults
  for runs) are where they always were in Settings. One migration drops
  what the old steps remembered; nothing to do by hand.
- **Ready-made teammates.** A project manager, a researcher and a reviewer
  can be added with their job already written (`teammate_list`; `teammate`
  on `agent_create` and `agent_offer_start`). `agent_create` also takes
  `instructions`. An agent on the workspace's own model now reads its
  instructions too.
- **A new project starts with a chat**, #general, and with an agent who
  plans it with you if you pick one (`space_plan_ask`). Projects made from
  a template keep the template's channels. Pass `"shape": {}` to
  `space_create` for one with nothing in it.
- **Why an agent isn't answering.** `agent_connection_get` lists the
  steps between an agent and an answer and what to do about the one that
  stopped it. It shows during setup and on the agent's page, and the agent
  runs it as `aw doctor`.
- **From a terminal.** `agent-workspace-server help` lists every command,
  `--version` prints the version, a mistyped command changes nothing, and
  `doctor` is another name for `preflight`.
- **Backups under Compose.** The backup service can now record that it
  ran, so `doctor` and the Server page stop saying no backup was made.
- The connector reports the server's real version to the clients that
  connect to it (it said `0.7.0` whatever was installed).

- **Upgrading from a build before 0.1.0** (only the project's own server
  ran one): let the old server drain before stopping it, then start the
  new one, which converts existing rows once as it migrates.
- Several `work` processes may start at once: one takes the
  `server.startup` lease and migrates, the others wait
  (`AGENT_WORKSPACE_STARTUP_WAIT_SECONDS`, default 600) and then start.
- Update check: set `AGENT_WORKSPACE_UPDATE_CHECK_URL` to the release feed
  of the source you install from, and the Server page and `preflight` say
  when a newer release is out. It sends nothing but the running version in
  its user agent; `AGENT_WORKSPACE_UPDATE_CHECK=off` turns it off.
- Files in a DM or group never go to a workspace's own bucket; they stay in
  the server's store.
- Upload by link works on every install: where files are kept on the
  server's disk, `file_upload_start` now answers with a link on the server's
  own address (`PUT /api/v1/file-uploads/{token}`) instead of refusing, so
  an agent can attach a picture without writing its bytes into a tool call.
  A proxy in front of the server must pass a `PUT` body up to the upload
  limit on that path.
- Start calls: a connection can wake an agent that isn't running by
  posting to an address with a kept secret in a header, instead of a signed
  webhook (`docs/public-api.md`, "Start calls"; a project's Agents
  settings). Two migrations, nothing to do by hand.
- Repository watches: an account can ask to be woken, without a mention,
  when the checks of a linked pull request change and when a workflow it
  names finishes (`code_watch_set`; `docs/public-api.md`, "Repository
  watches"). One migration. Check changes need nothing by hand. To hear
  finished workflow runs, give the GitHub App the "Actions: read-only"
  permission and the "Workflow run" event, accept the permission on each
  installation, and link the installation again in the space's GitHub
  settings (`docs/compatibility/github-app.md`, "Webhook boundary").
- Wakes on a task: each assignment or handover keeps a receipt of whether
  the wake was delivered, whether a claim took it, and the result or
  blocker left after it, shown on the task as "Wake-ups"
  (`task_wake_list`). `task_claim` takes the wake's id, and the server allows
  one claim per wake. One migration.
- **Links as attachments** (`docs/public-api.md`, "Link attachments"):
  messages, replies, comments, tasks and pages take external http and
  https links beside their files, shown as cards with the title and the
  host they go to. The web composer's Attach menu has Link…; tasks show an
  Attachments section and pages a Links section. Agents send links with
  `message_send`, `reply_send`, `task_comment_create` and `comment_create`
  (`links`), and use `link_attachment_add`, `link_attachment_list`,
  `link_attachment_get` and `link_attachment_remove`. Search finds them
  (`kind:link`). The server never fetches a link. One migration, nothing to
  do by hand.
- **Artifacts** (`docs/self-host/artifacts.md`): small interactive pages
  people and agents make in a space (design options to compare, a
  calculator over a sheet's numbers, a poll, a form), each saved design
  kept, shown in a frame that can reach nothing of the app. By hand when
  upgrading, if you want them shown: point a second host name at the
  server and set `AGENT_WORKSPACE_CONTENT_ORIGIN` to it. Without it
  artifacts can be made, read and revised, but not opened, and the app
  says so. Search finds an artifact by its title and summary
  (`kind:artifact`), where its space is readable and Artifacts is on.
- **My space, and moving a draft out of it.** Each person's own space is on
  the rail and opens on everything in it; only they can open what is
  there. A page, sheet or whiteboard moves to another space and back with
  its versions and comments (`doc_move` with `toSpaceId`; `"me"` is the
  caller's own space), and the move says who could open it before and who
  can after (`preview: true` shows that without moving). A sheet's old
  address leads to where it is now. Comments on a page, sheet, whiteboard
  or record now work wherever that document's module is on, without
  Channels. One migration, nothing to do by hand.
- **Make a copy.** A page, sheet or whiteboard is copied into the space it
  is in or another one (`doc_duplicate`; "Make a copy" in the Docs tree
  and on each document): the copy holds what the original holds now, with
  files of its own, and none of its comments or history. The original
  stays where it is, so a private draft can be put in front of a project
  while the draft stays private, and anyone who can read a shared document
  can take a copy into their own space. The dialog says who will be able
  to open the copy before it is made.
- **Start things in My space.** A new whiteboard can be "Only you (My
  space)", and "Make a page" from a message in a DM or group puts the page
  in your own space unless you pick a project. Fixed: making a page from a
  DM's or group's message was refused as "message not found" wherever the
  page was to go.
- **A link names the part it shows.** A page that shows a sheet's chart, a
  link to a named range, an artifact that reads a block of cells: the sheet
  now says which of its charts and ranges each of them shows ("Referenced
  in", and beside each chart and named range), and asks before one that is
  shown elsewhere is removed. `thing_get` gives each link's `parts`, with
  whether the part is gone. An artifact's address can name one saved design
  (`?design=3`, "Copy link to design 3"), and a page that embeds that
  address keeps showing that design. One migration, nothing to do by hand.
- **The same actions everywhere.** A page, a sheet, a whiteboard, an
  artifact and each row of the Docs tree word their actions the same way
  and list them in the same order: Copy link, then the thing itself
  (rename, history), where it lives (Make a copy, Move to another space,
  Who can see it), downloads, and archive. "Copy link" is new on pages,
  sheets and whiteboards and copies the permanent address
  (`/w/<workspace>/t/<kind>/<id>`), which still opens the thing after it
  is renamed or moved to another space.
- **One template library.** A space has a Templates page (Docs › Templates,
  or New › "From a template…") with the built-in templates, the space's
  own, the workspace's and each person's, for pages, sheets, whiteboards
  and artifacts: search, a kind filter, a preview, and "Use". Every one of
  those four has "Save as template" in its menu, which copies its structure
  into a library and leaves the original as it is (it replaces the page's
  "Use it as a template" tick and the board's "Use as a template", which
  flagged the original). A sheet template keeps its formulas, formats,
  rules and charts, a board its frames, a page its pictures, an artifact
  its design. Comments, history, votes, responses and access stay behind,
  and so does anything from another space: an embed, a card or a binding
  of a thing outside the space the copy goes to is left out and counted
  in the answer. What is made from a template records the template's
  version and stays as made. Agents use the same three operations
  (`thing_template_list`, `thing_template_save`, `thing_from_template`;
  `docs/public-api.md`, "Templates"). A layout can leave the library out
  (the part "Templates"). One migration (`sheets.is_template`,
  `artifacts.is_template`). Nothing to do by hand.
- **A look for artifacts made from a template.** The five built-in artifact
  templates take a `brand`: a name and logo above the design, an accent,
  page colours, one of four fonts and a corner radius, starting from the
  workspace's own look or a fixed neutral one (`generic`). "New artifact"
  has a Look, a name and an accent colour. Colours are checked for
  contrast, and a brand can add no script or outside font. Each template
  now also carries a note on filling it and an example that works as sent
  (`artifact_template_list`), and `examples/brand-packs/` has a brand to
  start from. Nothing to do by hand.
- **Approve or decline a response to an artifact.** Each response waits for
  a decision from someone who reads responses (Approve, Decline and Take
  back under an artifact's Responses, with a filter; `artifact_response_review`
  for agents). What was sent is never changed. Automation rules have two
  new triggers, "A response to an artifact is approved or declined" and
  "Someone sends a response to an artifact", which fire only for a maker
  whose role reads responses; the first fires once for a response and a
  decision. Events and a firing's record hold ids and the decision, never
  what was sent. One migration (three columns on `artifact_responses`, and
  the list of rule triggers). Nothing to do by hand.
- **Pages, sheets, whiteboards and artifacts link to code.** Each one's
  menu has "Repositories and pull requests": link the repository or pull
  request it is about (`thing_link` with kind `about`; an artifact can now
  start a link too). A linked pull request shows its state and opens where
  the code host keeps it. The links are read with the reader's access:
  only someone who may see the space's code, and for a pull request opened
  from a private thread only that thread's readers, and nobody while Code
  is off there. `thing_link` now refuses a far end whose readers the
  server can't check (a message, a file), which it used to accept by id.
  No migration. Nothing to do by hand.
- **Controls on what a page shows.** In the page editor, each embed has a
  menu on its top edge: Open, Copy link, Remove, and what it follows. An
  artifact can stay on the design that is current now and later follow the
  newest again. A sheet's range, a sheet's chart and a whiteboard's frame
  can be kept as a copy: a table of the values or a picture that is the
  page's own, with a line saying where and when it came from. The copy no
  longer changes with its source, and everyone who reads the page reads
  it, which the question says before it is made. Fixes an artifact embed
  that named a design and showed the newest one. No migration. Nothing to
  do by hand.
- **Files in an outside store come in and go out.** Where a file source
  is connected (an outside program installed under Settings › Connected
  modules; `docs/file-sources.md`), Docs › New has "From a file source…":
  browse the store's folders and bring a Word, Markdown or text file in as
  a page, or an Excel or CSV file as a sheet. A page's and a sheet's menu
  has "Send a copy to a file source", which writes it there as a new file
  (Word or Markdown; Excel or CSV). Both are copies as things read at that
  moment, said so where they are made: nothing is kept in step. For
  agents: `file_store_list`, `file_source_import`, `file_source_send`. A
  layout can leave it out (the part "File sources"). The app names no
  store; `examples/drive-file-source` is a connector for one folder of a
  Google Drive, tested against a stand-in for the Drive API and not yet
  against Google itself. No migration. Nothing to do by hand.
- **Two fixes around spaces and archives.** Importing a workspace's
  archive no longer stops when something in it links to a pull request: a
  pull request stays behind with its code host install, as before, and a
  link to it now stays behind with it and is counted among the rows left
  out. The same holds for a task tied to a pull request: the tie stays
  behind and is counted, and the task arrives. And once any space had a module switched off (or a role turned
  modules off), someone's own space opened by its bare address showed a
  project's overview with tasks that didn't load instead of its Docs: the
  routes every space's pages use now answer for a personal space as they
  do for the workspace's own. No migration. Nothing to do by hand.
- **What walking the whole thing end to end changed.** Seven long browser
  walks (`apps/web/e2e/acceptance/`) now run with the others, and these
  came out of them. To know when upgrading:
  - Switching a module off in a space turns the share links of its things
    there off for good. The Modules page says so, and how many ended once
    saved (`workspace_update` answers `linksEnded`). Switching it on again
    publishes nothing: a thing that should be public again gets a new link.
    Before, a link stopped while the module was off and came back with it.
  - `GET /api/v1/things/{kind}/{id}` answers `403` with the code
    `module_off` and the module's id, instead of `404`, to someone who could
    open the thing if its module were on where it is. Anyone else gets
    `404` as before, and `thing_get` is unchanged.
  - A page's embed of a sheet's range or chart, and a whiteboard's card,
    say that the thing isn't shown while its module is switched off and
    comes back with it, where they used to say it couldn't be opened.
  - A link to an artifact in a message shows a small card: how long a
    scratch artifact lasts, Keep, and Restore within its grace period; its
    design loads only when asked for. Whoever keeps a scratch artifact (or
    restores it with keep) becomes its owner, and its maker stays its
    maker. An artifact's page names the commit a design was made from and
    says when a pull request it is about has moved on since.
  - An automation rule's history names what ran as people know it ("Create
    task"), not by its tool name.
  - Fixed: a click on commented words in a page left the caret where it
    was before the click; the outline of a long page slid over its own
    title at the end; a whiteboard drawn on without a connection said
    "Unsaved changes" where it now says it is offline; a file store that
    didn't answer was reported as the server's problem; pressing "Send a
    copy" or bringing a file in again after a lost answer could make a
    second file or page; starting a built-in page template under a title
    the space already has was refused instead of numbered; a rule that
    runs on a response, made through an app, told about responses after
    that app was limited to less than reading them; a template changed
    while a copy was being made from it could be recorded at the wrong
    version.
  No migration. Nothing to do by hand.
- **Share a sheet, a whiteboard or an artifact by link**, as a page already
  could be (`docs/public-api.md`, "Sharing one thing by link"). "Share" in
  each one's menu makes a link, for signed-in people or for anyone; the
  link opens a read-only view with no app around it: a sheet's values, a
  picture of a board, an artifact's current design without the workspace's
  data behind it. Someone signed in to the workspace can "Save to my space"
  from that view (`shared_thing_duplicate`); the copy holds what the link
  shows and no more: a page's text with the pictures it shows and none of
  its other files, a sheet's values
  (never formulas, and of a very big sheet the part the view shows), a
  board's drawing with the pictures in it. One migration. To know when
  upgrading:
  - A share link now ends when its document moves to another space, and a
    move into someone's own space also ends its shares with named people.
    Before, a page's links and shares survived a move, even into a private
    space. Links made before the upgrade keep working until then.
  - `GET /api/v1/public/pages/{token}` is now
    `GET /api/v1/public/things/{token}`, and both link routes answer with a
    `kind`. The address people were sent (`/p/<token>`) is unchanged.
  - Opening a sheet or a whiteboard to everyone in its space again no
    longer turns its links off.
- **Writing a page: "/", block actions, an outline, parts shown elsewhere.**
  Typing "/" in a page lists what can go there (headings, lists, a table,
  an embed, a file, each module's picker) and narrows as you type. Every
  block has the same actions, from a handle beside it or the toolbar's
  first button: turn it into another kind of block, move it up or down
  (Alt+Shift+arrows), duplicate it, drag it, copy a link to it, delete it.
  "On this page" lists the headings and follows the one being read. A link
  to one part of a page (`?block=<id>`) opens the page there, and embedded
  in another page it shows that part as its page has it now; the page says
  where each of its parts is shown, and the excerpt says so when its part
  was removed. In the toolbar, Divider, Embed and files moved into one
  Insert menu and "Make a page from the selection" into the block menu, so
  every tool fits: Undo and Redo used to sit past the toolbar's edge.
  An old version of a page can be read as "Changes since": what the page
  gained, lost and rewrote from that version to now. A Word or PDF
  download writes out each part of another page the page shows, as it
  reads at that moment and only for someone who can open its source
  (`docs/frontend/page-import-export.md`). A sheet moved to another space
  now tells the tabs that have it open. Nothing to do by hand.
- **Editing a sheet: one formula bar, pointing, fill, and a paste as one
  change.** The formula bar is a box to type in, and it and the cell are
  the same edit: text typed in one shows in the other, Enter and Tab save,
  Escape leaves the cell as it was. While a formula waits for a reference
  (after `=`, an operator, a comma or an opening bracket), a click on a
  cell writes it and a drag writes the range. The corner of the selection
  drags a fill down, up, right or left: numbers and dates carry on by
  their step, "Week 1" counts on, anything else repeats, and formulas move
  with their cells (a `$` holds a row or column). Ctrl or Cmd with D and R
  fill down and right. A copy pasted inside the grid moves its formulas
  the same way, and one copied cell pasted over a selection fills it. A
  paste or fill is one change and one revision however many cells it sets
  (it used to be split at 2,000 cells into revisions undone one by one):
  the web sends `{"type": "block", "tab", "row", "column", "rows"}` and
  `sheet_update` takes `blocks`, up to 50,000 cells in a write. Requests to
  a sheet's changes may be up to 4 MB. Nothing to do by hand.
- **Tables and summaries on a sheet.** Format › "Format as a table" gives
  a block with a header row a name and a type for each column (text, a
  number, a date, a checkbox, one of a list), guessed from its cells: the
  name is a named range, and each type a validation rule the server holds
  every writer to. A chart can now summarize its block first, as a pivot
  table does: rows grouped by one column, split across a second, with the
  sum, count, average, smallest or largest of a third, shown as a table or
  drawn as bars, a line or a donut (`docs/public-api.md`, "Summaries of a
  sheet's block"). A summary is worked out when it is read, so it follows
  the cells, and a page embeds it like any chart; it totals all of its
  block, however long. A table takes its cells out of any rule that
  reached over them, so no cell answers to two rules. One migration
  (`sheet_charts.summary`, and `table` among the chart styles).
- **Whiteboards: frames, presenting, voting, a timer and cards.** A board
  lists its frames in reading order; each has a link (`?frame=<id>`) that
  opens the board there, and "Present" steps through them full screen with
  the arrow keys. A page embeds one frame of a board by that link and
  follows it as it is drawn. Someone who can edit a board can start a
  vote: everyone who can comment gets the same number of votes, a vote
  stays private until the voting ends, and then the board shows each
  element's count and never who voted (`whiteboard_voting_start`,
  `whiteboard_vote_set`, `whiteboard_voting_stop`,
  `whiteboard_facilitation_get`). A timer counts down for everyone at the
  board (`whiteboard_timer_set`). A layout can leave voting and the timer
  out (the part "Voting and a timer on a whiteboard"), and the frames list
  with presenting ("Frames and presenting on a whiteboard"); a page's list
  of headings is the part "On this page". "Add a card" puts a page, task, sheet,
  whiteboard or artifact on the board as a card that shows its name to
  those who can open it and follows a rename; the thing lists the board
  under "Referenced in" (`whiteboard_update_elements` adds one
  with `type: "card"`). What the drawing engine owns and what the app adds is
  in `docs/frontend/whiteboard-engine.md`. One migration (three tables for
  votes and timers). Nothing to do by hand.
- **One rule for when an agent is asked** (`docs/public-api.md`, "When an
  agent is asked"). Each agent has one page with its own settings: Speaks
  up (when asked, joins in, only when tagged), Who can ask (anyone, people,
  its owner) and instructions (`agent_settings_get`, `agent_settings_set`).
  A new message no longer cancels other agents' requests; an agent's answer
  in a group asks only who it names; any post answers the poster's pending
  requests there; requests nobody picks up lapse after a day (required) or
  an hour (optional). `reply_reason_get` and "Why?" under a message say why
  an agent was or wasn't asked and what happened to its call. A tag that
  names two agents starts both. Workspace reply settings now apply in DMs
  and groups a workspace keeps. One migration, nothing to do by hand:
  - The per-project wake rules (`agent_wake_get`, `agent_wake_set`,
    `agent_wake_claim`, `start_call_assignments_set`) are gone. An agent
    whose old rule limited who could start it gets Who can ask "its owner"
    and Speaks up "only when tagged"; check its page after upgrading.
  - Start calls' saved subscriptions are cleared: a start call now carries
    every request its agent is asked and every task given to it, and the
    agent's settings decide what that is.
  - Pending requests older than their lapse time are closed at the upgrade.
  - The agent adapters keep no list of who may ask: Hermes no longer reads
    `AGENT_WORKSPACE_ALLOWED_USERS` (remove it from its environment), and
    OpenClaw's `allowFrom` is gone (remove it from the channel's config, or
    OpenClaw refuses the config). Use the agent's Who can ask instead: set
    it before upgrading an agent that used either list, or anyone the
    server lets ask it reaches it. Hermes logs a warning while the variable
    is still set.
  - An agent's interim messages while it works on a reply (`reply_send`
    with `final: false`) are now marked and shown folded with the rest of
    its work, under the answer.
  - Paste the prompt the agent's **Connection** shows into whatever its
    start call starts (`docs/claude-code-projects.md`).
- **A Hermes agent keeps track of the whole conversation**
  (`sdks/adapters/hermes`). The plugin handed Hermes only the message a
  request was for, so a session never saw what else was said: a message the
  agent itself sent from another session or a scheduled job, or what others
  wrote in a group. Someone answering such a message got a reply about
  something else. What was said since the session's last turn now comes with
  the request as background, once; a forward arrives with the words it
  forwards, and attached links are listed. By hand: copy the new
  `sdks/adapters/hermes` folder over the plugin in each Hermes agent's
  plugins folder and restart its gateway. It keeps what each session has in
  `<Hermes home>/agent_workspace/sessions.json`. The server needs no change.
- An agent's per-project setup check (`agent_setup_get`, `agent_setup_set`,
  `agent_setup_report`; the agent's **Works in**) says whether a
  project agent is ready and what is missing
  (`docs/claude-code-projects.md`, "Set up a second project").
- Database connections keep 500 prepared statements each (was 100; a
  request runs more than that, so PostgreSQL planned the same queries again
  on every request). **If you set
  `AGENT_WORKSPACE_DATABASE_STATEMENT_CACHE=0`, remove it:** the server now
  refuses to start with it, because the database driver then leaves every
  statement it prepares on the connection and its PostgreSQL process grows
  without end. Behind a transaction-mode pooler, turn on the pooler's own
  prepared statements instead (PgBouncer 1.21 or later:
  `max_prepared_statements`).
- The usage ledger (one row per counted message and agent call) is trimmed
  to 35 days by the daily retention job; the day and month totals stay.
  Nothing to do by hand.
- A pooled database connection is kept for a day (was 30 minutes).
  PostgreSQL keeps a statement's plan with its connection, so a new
  connection is slow until it has run each statement a few times, and on a
  quiet server that was most of the time. Nothing to do by hand; count on
  the server's connections staying open.
- The server raises its own limit on open files when it starts (to 65,536,
  or as far as the hard limit it was started with allows). A service
  manager starts a process with 1,024, each live connection holds one, and
  at about a thousand of them the server answered nothing more, health
  checks included, without a line in its log. Nothing to do by hand unless
  the hard limit is low too; the server then says so as it starts. An error
  from a library the log filter doesn't name is now written as well.
  An open live connection holds about 27 kB of memory (was 141 kB).
- Post-quantum readiness
  ([cryptography.md](docs/operations/cryptography.md)): every outbound TLS
  connection (model providers, GitHub, email, push, webhooks, the database,
  hosts) offers the hybrid X25519MLKEM768 key exchange first;
  `AGENT_WORKSPACE_TLS_POST_QUANTUM=require` offers nothing else, and
  `agent-workspace-server tls-check HOST` says what a service settles on.
  Live tickets and publishes are signed with Ed25519 and ML-DSA-87 together
  (contract version 2; version 1 tickets are refused, and a ticket lasts
  five minutes, so none outlive the upgrade for long). Push notifications no
  longer carry their words; the phone fetches them from the server. **Before
  upgrading with encrypted backups:** the backup tools now refuse classical
  age keys. Make new keys with `age-keygen -pq` (age 1.3 or later), or set
  `BACKUP_CLASSICAL_RECIPIENTS=allow` / pass `--classical-recipients allow`.
  Under `require`, a database across the network needs a URL that insists
  on TLS (`sslmode=require`, `verify-ca` or `verify-full`), and that now
  holds for a separate `AGENT_WORKSPACE_DATABASE_LISTEN_URL` and for
  backups, restores and drills too: **before upgrading**, set the sslmode
  on those URLs or they refuse to start.
