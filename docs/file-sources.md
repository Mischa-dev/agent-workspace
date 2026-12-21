# File sources

A file source is an outside store of files (a cloud drive, a file server,
a document system) attached to a workspace. People and agents browse it
from the workspace, bring a file in as a page or a sheet, and send a copy
of a page or a sheet back as a new file. The files stay where they are:
the workspace keeps no copy of the store and no credential for it.

A file source is a connected module: a program of yours, installed from
its manifest under Settings, Connected modules, that the workspace calls.
The app names no store and ships no connector.
[`examples/drive-file-source`](../examples/drive-file-source/README.md) is
a complete one, for one folder of a Google Drive, to run as it is or to
start your own from.

## What people and agents can do

| Operation | What it does | Who may |
|---|---|---|
| `file_store_list` | The stores connected to the workspace: each one's `moduleId`, name, whether it takes new files (`takesFiles`), and `problem` when its last check failed. | Anyone in the workspace. |
| `file_source_list` | One folder of a store, a page at a time (`folder`, `cursor`). | Anyone in the workspace; the store is told who asks. |
| `file_source_get` | One file's or folder's description. | The same. |
| `file_source_import` | Makes a page or a sheet in a space from a file. | A role that makes pages or sheets in that space. |
| `file_source_send` | Puts a copy of a page or a sheet into the store as a new file. | Anyone who can read that page or sheet, as with a download; the store decides whether it takes the file. |

In the web app: Docs, New, "From a file source…" brings a file in; a page's
and a sheet's menu has "Send a copy to a file source". Both appear only
where a store is connected and answering, and a layout can hide them (the
part `workspace.file_sources`).

**A transfer is a copy, never a sync.** Bringing a file in reads it once:
later changes to the file don't reach the page or sheet, and changes here
don't reach the file. Sending a copy writes a new file as the page or
sheet reads at that moment; nothing in the store is replaced. To pick up
changes, bring the file in again or send another copy.

| | Reads | Writes |
|---|---|---|
| Page | Word (`.docx`), Markdown, plain text, up to 20 MB. `setAside` names what the file held that a page can't (images and drawings, footnotes). | Word (the default, with the parts of other pages it shows written out) or Markdown. |
| Sheet | Excel (`.xlsx`) or CSV, up to 5 MB. | Excel (the default, every tab with formulas and formats) or one tab's values as CSV. |

A file sent out is at most 10 MB. The kind is read from the file's name
and then from the type the store reports; anything else is refused before
its content is asked for.

What the rules are:

- The new page or sheet is checked like any other: the caller's role in
  the space it goes to, that space's modules, and its title (one already
  taken there is numbered). It is open to whoever reads that space
  (`audience` in the answer). Nothing is granted by the store or the file.
- Sending needs the same read access a download needs, and writes the page
  or sheet as the caller reads it.
- `file_source_import` is not an automation action: a rule would bring in
  whatever a reference names at that moment with nobody looking.
  `file_source_send` is one.
- Both take a `clientRequestId`. A retry of an import that finished
  answers with the page or sheet the first call made. A send that stopped
  after the store may have taken the file is not run again by its retry,
  which is told the outcome isn't known: look in the store.
- The store is called with no database transaction held, through the
  server's outbound checks (a workspace can't point it at a private
  address), and its answers are size-capped.
- Events and the audit record carry ids, the store's module and a byte
  count, never a file's content or a page's text. A copy sent out is told
  to its sender as `module.operation_ran` (the module, and the call
  `fileSource.put`).

## Writing a file source

A connected module is a file source when its manifest declares
`fileSource`:

```json
{
  "format": "agent-workspace-module/1",
  "id": "example.team_files",
  "name": "Team files",
  "version": "1.0.0",
  "baseUrl": "https://files.example.com/workspace/",
  "install": "install",
  "fileSource": {
    "put": true,
    "calls": {
      "list": "files/list", "get": "files/get", "content": "files/content",
      "thumbnail": "files/thumbnail", "changes": "files/changes", "put": "files/put"
    }
  }
}
```

Each call is a `POST` to its path under `baseUrl` with a JSON body:

```json
{
  "format": "agent-workspace-files/1",
  "call": "list",
  "input": {"folder": null, "cursor": null},
  "caller": {"account": "…", "requestedBy": null},
  "workspace": {"id": "…"},
  "module": {"id": "…", "key": "example.team_files"},
  "requestId": "…"
}
```

| Call | Input | Answer |
|---|---|---|
| `list` | `folder` (null for the root), `cursor` | `{items: [item], nextCursor}` |
| `get` | `ref` | an item |
| `content` | `ref`, `range?` | the bytes (up to 25 MB), or `{url}`: a short-lived https address to fetch them from |
| `thumbnail` | `ref`, `size` | `{url}` or `{url: null}` |
| `changes` | `cursor` | `{changes: [{ref, change}], cursor}` |
| `put` (only with `"put": true`) | `folder`, `name`, `contentBase64` | the new item |

An item is `{ref, name, kind: "file" | "folder", size?, mime?, modifiedAt,
webUrl?}`. `ref` is yours to choose (500 characters at most) and is all
the workspace remembers of a file. Answers are read into these shapes and
written out again, so anything else an answer carries never reaches a
caller.

- **Check the signature of every call.** Calls are signed as Standard
  Webhooks are: headers `webhook-id`, `webhook-timestamp` and
  `webhook-signature` (`v1,` and the base64 HMAC-SHA256 of
  `{id}.{timestamp}.{body}`), with the signing secret the install
  exchange gave you. Refuse an old timestamp and an id you have already
  answered.
- **Keep your store's credential to yourself.** The workspace holds only
  the signing secrets. Whether one grant serves everyone or each `caller`
  is mapped to an account of the store is yours to decide; `caller` says
  who asked, and `requestedBy` the person an agent acts for.
- **Refuse with a status and `{"error": {"message": …}}`.** `404` for a
  file that isn't there or isn't yours to show; `400` or `422` for a
  request that can't be met (your message reaches the caller); `401` or
  `403` on `put` when the caller may not write there (it reaches them as
  "permission denied" with your message). Anything else reads as "not
  available now, try again".
- **Answer within 20 seconds**, and page long folders (1,000 items an
  answer at most).

When a file source is installed the workspace runs a check against it and
keeps the result: `list` of the root, `get` for the first item listed,
`content` and `thumbnail` for the first file, and `changes`. It never calls
`put`, so nothing is written to your store by the check. A source that
fails is listed with its `problem` and can't be used until the check
passes again (Settings, Connected modules, "Check its files", or
`connected_module_test`).

## What is not there

- No sync in either direction, and no notice here when a file changes in
  the store (`changes` is part of the contract and checked, but nothing in
  the app follows it yet).
- Whiteboards and artifacts don't go to or come from a file source.
- A file is not attached or embedded by reference from a store: it comes
  in as a page or a sheet, or it stays outside.
