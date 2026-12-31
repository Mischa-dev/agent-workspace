# A universal Workspace client

**Decision for the next slice** — Keep SwiftUI for the iPhone and iPad shell,
conversations, outbox, task changes and search. Start document work with
read-only links. Trial an embedded version of the existing page editor before
committing to any native collaborative editor. This is the proposed engineering
direction for review. No editor, sign-in or connected transport ships in the sample.

## Why this split

| Approach | What it buys | Main cost and evidence |
| --- | --- | --- |
| SwiftUI throughout | One navigation, keyboard, accessibility and local-state model. Offline document editing could eventually feel native. | The sample exercises this for chat and tasks. It gives no evidence that a second page, spreadsheet or drawing engine can round-trip concurrent web edits. |
| SwiftUI with selected web editors | Keep the tested chat and task interactions. Reuse document rules and editing behavior where replacement is costly. | Requires a safe session handoff, same-origin navigation boundaries, accessibility checks, and recovery from a suspended web view. No handoff or embedded editor has been tested. |
| Entire web client in a wrapper | Reuses today's web features and deliveries. | Leaves compact navigation, external keyboard focus, private storage and reconnect behavior dependent on the embedded browser. The offline prototype already demonstrates useful independent tab histories and scoped reply recovery in Swift. |

The [page editor](../web/src/memory/live/LivePage.tsx) uses Tiptap and Yjs.
The [sheet grid](../web/src/sheets/SheetGrid.tsx) and
[board canvas](../web/src/whiteboards/BoardCanvas.tsx) have different input
and collaboration needs. Evaluate them separately. The page trial must
round-trip a seeded document with a concurrent web edit, preserve undo,
comments, embeds and selection, handle a disconnect, and revoke access in
both surfaces. Check VoiceOver order, keyboard focus and memory after closing.
Keep the editor out of the app if any gate fails. Reconsider a native editor
only against that same fixture and the time it takes to maintain parity.

## What the sample establishes

| Area | Working offline | Next proof needed |
| --- | --- | --- |
| Accounts and spaces | Two independent sample sessions, space-filtered chats and tasks, separate DMs, queues and routes. Reset affects only the active sample. | Real server selection, device session, sign-out erasure across processes and revocation on resume. Authentication remains untested. |
| Chat and replies | Read a channel, DM or existing thread. Quote, cancel or send, follow links, inspect two agents independently, return to a thread draft. | Create threads, real reply requests and approvals, incoming changes, pagination, attachments and notification/deep-link routing. |
| Delivery | Retain multiple unsent replies and an independent draft when only posting changes. Drop local data on lost visibility. Replay a stable key, reconcile an event or review an expired result. | Persist a scoped outbox transactionally, recover after process death, prove the real receipt and live-event paths with seeded clients. |
| Tasks | Follow a thread to its task, use supplied choices and version, reject stale or read-only changes. | Live cross-client updates, conflict and proposal flows, assignment, boards, saved views and search. |
| Adaptation | Compact tabs, regular sidebar, shared route history across resize, large-text headings, keyboard commands and reduced-motion scrolling in the preview. | Apple's SDK, focus and back gestures, VoiceOver, touch, pointer, hardware keyboard, drag and drop, split windows, rotation, cold launch and memory. |

## Delivery order

1. **Verify the native shell.** Use the [unsigned walkthrough](README.md#unsigned-apple-simulator)
   at an exact revision. Inspect both launch images and repeat the interactions
   on each family. Record Xcode, runtime, sizes, elapsed launch time and failures.
   A successful build or a WebAssembly screenshot alone leaves this step open.
2. **Prove the connected core against an isolated fixture server.** Agree on a
   revocable device session first. Use a configurable HTTPS origin, system
   browser sign-in and Keychain entries scoped to origin and account. Generate
   the native client from the [v2 schema](../../docs/api/v2.openapi.json). Keep
   the web app and server as the authorities for module visibility, workflow
   choices, effective permissions and DM membership. Test identical IDs across
   sessions, a revoked DM, a task edit visible on the web, and one accepted
   message after a dropped response and restart. Measure catch-up latency.
3. **Make everyday work complete.** Add scoped search, new threads, files,
   previews and sharing, saved views, boards, approvals, requests and run
   detail. Add deep links with a fresh access check and foreground updates
   before proposing optional push. Test each flow in a narrow window and on
   an iPad with a keyboard.
4. **Try document parity.** Run the page trial above with synthetic data and
   an explicit, revocable editor session. Keep navigation, link handling and
   account changes in the shell. Clear the editor context on sign-out or
   membership loss. Evaluate sheets, whiteboards and settings in
   separate increments.
5. **Check hardware when the owner is ready.** Record iPhone and iPad results
   separately for install, background/resume, Files, keyboard, accessibility,
   offline recovery, performance and notifications. Device pairing, signing,
   paid enrollment and distribution remain outside this change.

## Where a connected implementation must stop

The [operations edge](../server/src/ops/web.rs) accepts either a browser
session plus request token or a supported bearer credential. It rejects a
mixture. Writes take an `Idempotency-Key`. The
[live endpoints](../server/src/realtime/contract/http.rs) resolve a
[signed-in actor](../server/src/auth/mod.rs). The public operations schema
alone does not establish a native device session for ticket and resume.
Do not extract browser cookies, embed an administrator token, or bypass TLS.
Confirm the supported sign-in and revocation contract before connecting.

Partition durable state by server, account, workspace, space and conversation
as applicable. DMs have their own membership scope. Reject stale callbacks
from old sessions. On [resume](../../docs/contracts/live.md), evict lost
audiences immediately, refetch authorized records, drain pages using the
returned position, then replay eligible writes. The event carries identifiers.
The client must obtain the current message with the viewer's access.
An ambiguous write beyond the receipt window needs a human decision because
even a matching line of text cannot prove which write produced it.

## Cost and install boundaries

Use a standard public-repository Linux runner for the portable checks. The
manual job uses one standard `macos-15` runner for at most 20 minutes. Both
jobs require a public repository. GitHub lists standard public-repository
compute as free. Larger runners are billed. Review the repository's Actions
settings and current terms before dispatch. The workflow uploads no artifacts,
saves no caches, uses no signing secrets and requests only read access to code.
See [GitHub billing](https://docs.github.com/en/billing/concepts/product-billing/github-actions)
and the [runner table](https://docs.github.com/en/actions/reference/runners/github-hosted-runners).

An approved development Mac with Xcode can retain the screenshots and support
interactive inspection. Keep public pull request code away from personal
runners. Simulator builds need an installed runtime and no development team.
The included Xcode target is simulator-only. A device build would need a
separate signing setup. Apple's [Personal Team limits](https://developer.apple.com/help/account/basics/about-your-developer-account/)
include seven-day provisioning, after which an app must be rebuilt and
reinstalled. Pairing and wireless support depend on the actual devices and
toolchain. No recurring cable routine is assumed. Paid services, TestFlight
and production push require a separate decision.
