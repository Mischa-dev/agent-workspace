# A Drive folder as a file source

An example of a file source for Agent Workspace: a small program that sits
between a workspace and one folder of a Google Drive. Once it is installed
as a connected module, people in the workspace can browse that folder,
bring a document in as a page or a spreadsheet in as a sheet, and send a
copy of a page or a sheet back as a new file. The contract it answers is in
[`docs/file-sources.md`](../../docs/file-sources.md); a connector for any
other store answers the same six calls.

It is an example, under the Apache License 2.0 like the rest of
`examples/`. It is not part of the app, the app doesn't know it exists, and
nothing in the app names Drive.

## What has and hasn't been checked

- **Checked here:** the connector against the contract, with a stand-in
  for the Drive API (`test/stand-in-drive.mjs`): signatures, replayed
  calls, the install exchange, listing with paging, export of Google
  documents, ranges, changes, uploads, a refreshed token, and that nothing
  outside the served folder can be read or written (`node --test
  'test/*.test.mjs'`, 15 tests). The workspace's own conformance suite and
  a browser walk (`apps/web/e2e/file-sources.spec.ts`) run against the same
  stand-in.
- **Not checked:** anything against Google itself. No Google account was
  available when this was written, so the addresses, queries and answers
  follow Google's published Drive API v3 reference and have not met the
  real service. Expect to fix small things on the first real run, and see
  "Scopes" below for the one known open question.

## How it works

- One OAuth grant, made once by whoever owns the folder
  (`src/authorize.mjs`), is kept by the connector as a refresh token. The
  workspace never sees it, and no Drive token is ever sent to the workspace
  or to a browser.
- Everyone in the workspace who may use connected file sources reads
  through that one grant, so **serve a folder that everyone in the
  workspace may read**. The connector refuses any file that isn't inside
  the served folder, whatever reference a call names.
- A Google document is answered as a Word file and a Google spreadsheet as
  an Excel file (Drive's own export), so they can be brought in. Slides,
  drawings and forms are listed but have no file to give.
- A copy sent from the workspace becomes a new file in the folder chosen.
  Nothing is overwritten and nothing is kept in step afterwards: a transfer
  is a copy, in both directions.
- Thumbnails aren't provided (Drive's thumbnail addresses need the grant).
  `changes` reports new and changed files alike as "updated".
- The only thing kept on disk is the signing secret of each install
  (`STATE_FILE`, readable by its own user only).

## Setting it up

You need Node 22 or newer, a Google Cloud project with the Drive API on,
and an address where the workspace's server can reach the connector over
https.

1. In the Google Cloud console, make an OAuth client of type "Desktop app"
   and note its id and secret.
2. On your own machine, as the folder's owner:

   ```sh
   DRIVE_CLIENT_ID=… DRIVE_CLIENT_SECRET=… node src/authorize.mjs
   ```

   Open the address it prints, allow it, and keep the `DRIVE_REFRESH_TOKEN`
   it prints with your other secrets.
3. Run the connector where the workspace can reach it:

   ```sh
   WORKSPACE_URL=https://workspace.example.com \
   PUBLIC_URL=https://drive-connector.example.com \
   DRIVE_CLIENT_ID=… DRIVE_CLIENT_SECRET=… DRIVE_REFRESH_TOKEN=… \
   DRIVE_FOLDER_ID=… \
   node src/server.mjs
   ```

4. In the workspace, as an admin: Settings, Connected modules, add
   `https://drive-connector.example.com/manifest.json`. The workspace runs
   its file source check against the connector and shows the result there
   ("Check its files" runs it again).

| Setting | What it is |
|---|---|
| `WORKSPACE_URL` | The address people open the workspace at. The connector exchanges an install code only with this origin. |
| `PUBLIC_URL` | The connector's own address, as the workspace's server reaches it. |
| `DRIVE_CLIENT_ID`, `DRIVE_CLIENT_SECRET` | The OAuth client. |
| `DRIVE_REFRESH_TOKEN` | What `src/authorize.mjs` printed. |
| `DRIVE_FOLDER_ID` | The id of the folder to serve (the last part of its address in Drive). |
| `PORT`, `HOST` | Where to listen. `8787` on `127.0.0.1` unless set; put a TLS proxy in front. |
| `STATE_FILE` | Where the installs' signing secrets are kept. `drive-file-source.state.json` in the working directory unless set. |
| `MODULE_ID`, `MODULE_NAME` | The module's id and the name people see. `example.drive_folder` and "Drive folder" unless set. |
| `DRIVE_API_BASE`, `DRIVE_TOKEN_URL` | Only for tests: another address for the Drive API. |

### Scopes

`src/authorize.mjs` asks for two scopes: `drive.readonly` (read the
folder) and `drive.file` (write the files the connector itself makes).
Google's reference doesn't say whether a token with those two may create a
file inside a folder the connector didn't make, and this hasn't been tried
against Google. If sending a copy is refused ("Drive refused that for this
connector's grant"), authorize again with the one broad scope instead:

```sh
DRIVE_SCOPES=https://www.googleapis.com/auth/drive \
DRIVE_CLIENT_ID=… DRIVE_CLIENT_SECRET=… node src/authorize.mjs
```

Both `drive.readonly` and `drive` are scopes Google calls restricted: fine
for your own account with a client in testing, and subject to Google's
review if you offer the client to other people.

## Trying it without a Google account

`test/demo.mjs` runs the connector against the stand-in, with a few sample
files that live in memory:

```sh
WORKSPACE_URL=http://127.0.0.1:5173 PORT=8787 node test/demo.mjs
```

A workspace installs a plain-http connector only from an origin its
operator trusts, so start the server with
`AGENT_WORKSPACE_WEBHOOK_TRUSTED_ORIGINS=http://127.0.0.1:8787`, then add
`http://127.0.0.1:8787/manifest.json` under Connected modules.

## Files

| File | What it is |
|---|---|
| `src/server.mjs` | Reads the settings and listens. |
| `src/app.mjs` | The manifest, the install exchange and the six signed calls. |
| `src/drive.mjs` | The Drive API: the grant, the served folder's boundary, export, upload. |
| `src/signing.mjs` | Signing and checking a call (Standard Webhooks). |
| `src/authorize.mjs` | The one-time consent that prints the refresh token. |
| `test/` | The stand-in Drive, the tests and the demo. |
