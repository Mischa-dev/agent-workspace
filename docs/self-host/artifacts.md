# Artifacts and the content site

An artifact is a small interactive page that a person or an agent made: a
few HTML, CSS and script files kept in a space, with each saved design
numbered. Its code was written by whoever made it, so the server treats it
as untrusted and never serves it from the address people are signed in at.
It is served from a second address, the content site, inside a frame that
has no way out.

Artifacts work without any setup except for opening one: until a content
site is set, artifacts can be made, listed, read and checked, and the viewer
says the server has no content site. Nothing falls back to the app's own
address.

## Setting it up

1. Pick a second host name that reaches this same server, such as
   `content.example.net` beside `workspace.example.com`. A different
   registrable domain is the safest choice; a sibling name
   (`content.example.com`) also works. It needs a certificate, like the
   public address (see [TLS](tls.md)).
2. Send that name to the same port as the app. With a reverse proxy this is
   one more server name on the same upstream; the proxy must pass the
   `Host` header through unchanged, because the server decides by it.
3. Set `AGENT_WORKSPACE_CONTENT_ORIGIN=https://content.example.net` and
   restart.

The server refuses to start when the content origin's host is also the host
of `AGENT_WORKSPACE_PUBLIC_ORIGIN` or of any of
`AGENT_WORKSPACE_ALLOWED_ORIGINS`.

On one machine for development, `http://127.0.0.1:3100` can be the content
origin while the app is opened at `http://localhost:3100`: the two are
different hosts to a browser.

## What the server does with it

- A request whose `Host` is the content site reaches one route only,
  `/a/<pass>/<file>`. The API, the web app, sign-in and the live connection
  don't answer there, and the app's address never answers `/a/…`.
- The pass in the address is made when someone who can read the artifact
  opens it. It names one saved design, lasts two hours, is stored as a
  digest, and stops working when the artifact is archived or moved. No
  cookie or token is read on the content site.
- An artifact someone shared by link (`docs/public-api.md`, "Sharing one
  thing by link") is shown the same way, to whoever holds the link, signed
  in or not: the pass belongs to the link and stops when the link is turned
  off or runs out, one link holds at most 400 passes at a time, and the
  page around the frame answers none of the bundle's requests for data,
  votes or responses.
- Every response carries a content security policy that sandboxes the page
  (scripts only; no forms, pop-ups, top-level navigation or same-origin
  access), lets it load files from the content site only, and lets only the
  app frame it. A request to load a file as a page of its own is refused.
- The app's own policy lets it frame the content site and nothing else.
- Two artifacts compared side by side run in two such frames. Each has its
  own pass, except that the same design shown twice shares one. Each is kept
  off the page's list of frames, so neither design can find the other or send
  it a message. What a person's own settings hold belongs to the artifact and
  not to one design: two designs of one artifact share them, and the last one
  to save wins.

What a bundle can ask for is a short list, sent as messages to the page
that frames it and checked on the server for the person looking: read a
sheet range its design declares (only if that person can read the sheet),
keep that person's own settings, send a response on a declared channel,
cast one vote per account in a declared poll, and ask to open a place in
the app. In a comparison that place opens in a new tab, and only after a
click. It can't make requests anywhere else.

## Limits and cleanup

A design is at most 200 files and 8 MiB, with no file over 4 MiB; files are
kept in the database and counted once per artifact however many designs
share them.

An artifact is kept until someone archives it. Whoever makes one can ask for
a temporary one (`scratch`), which is archived after
`artifacts.scratch_days` (7 by default) unless someone keeps it. An archived
artifact can be restored for `artifacts.recovery_days` (30 by default) and
is then removed for good, unless something still links to it or it holds
responses or votes. Both settings can be changed per workspace or per space.
One recurring job does this for every workspace; nothing runs per artifact.

Before this, temporary was the default. The upgrade
(`20261228022743_artifacts_are_kept.sql`) keeps every temporary artifact,
whatever time it was given: a row doesn't say whether someone chose
temporary, and its length doesn't settle it, since a space's setting gives
other lengths too. One that had expired and is still there comes back, even
past its removal date. One that somebody archived stays archived and is
removed when it was due. Archive again any you meant to be temporary.
