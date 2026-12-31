# Workspace for iPhone and iPad · offline sample (AWD-362)

Open [Workspace.swiftpm](Workspace.swiftpm) as an app playground in Swift
Playgrounds or Xcode with iOS 17 or later support. It starts in **Trail maps**
as Robin. The project, people, agents, messages and tasks are local fixtures.
There is no sign-in, network client, persistent storage, telemetry or package
download. Quitting discards everything. **Demo → Reset sample** asks before
resetting only the active sample.

[Browse the phone and tablet previews](Preview/README.md) or
[compare the native and hybrid options, feature gaps and install paths](PLAN.md).
Those previews run a SwiftUI subset in a browser. The app has also been built
with Xcode 16.4 and driven on iOS 18.5 simulators, an
[iPhone 16](Preview/native-phone.png) and an
[iPad Pro 11-inch](Preview/native-pad.png). VoiceOver, hardware keyboards and
real devices are still open.

## Try the app

The **Demo** menu becomes an ellipsis at accessibility text sizes. Each
step below can start from a reset Robin sample.

1. **Keep your place.** Tap the quote in Pico's reply to jump to its source.
   Reply to Pico and type a draft. Cancel the quote to keep the text. Follow
   **Ridge map proof**, start a separate reply and go back to Chats. Reopen
   it from **Unfinished replies** (shown as **Pending** at accessibility text
   sizes). A narrow window has independent Chats and Tasks histories.
   A regular window at least 720 points wide has a sidebar. Resize mid-reply.
2. **Track work.** Choose **Demo → Next agent update**. Pico answers while
   Lumen is still working. Repeat to see both findings in the thread.
   Follow **FG-12**, change the status to **Review** and check the thread,
   parent and task list. A paused connection disables task changes.
   **Field notes** has a waiting and a failed request.
3. **Switch accounts.** Leave a quoted draft in **Trail maps**. Switch to
   Jules. Only **Print studio**, its tasks and the Reed DM should appear.
   Post in **Bindery**. Switching back restores Robin's quote, draft and
   route. **Press notices** and **Select a paper stock** are read-only for
   both samples.
4. **Recover an unsent reply.** Pause updates, quote Pico, type and tap
   **Queue**. Start a second draft. Choose **Reconnect read-only**. Both
   entries remain visible. **Restore posting** leaves the first reply on
   hold. Use **Send now**, or **Dismiss** and confirm discarding that local
   copy. **Edit** is available when the composer is empty. Losing read
   access entirely evicts the room, its messages, drafts and queued sends.
5. **Check delivery.** Enable **Lose next send confirmation**, then send.
   Normal **Reconnect** reconciles one saved message. Repeat and choose
   **Reconnect after 24 hours** to simulate losing the receipt and event
   history. Inspect the chat first. **Dismiss** leaves the posted message
   intact. **Send again → Send as new** deliberately risks a duplicate.

| Shortcut | Action |
| --- | --- |
| ⌘ Return | Send, or queue while updates are paused |
| ⌘ . | Cancel the quote and keep the draft |
| ⇧ ⌘ R | Reconnect while paused |

## Portable verification

From the repository root with Swift 6.4 and Python 3, run

```sh
cd apps/ios
tools/check-core.sh
```

This parses all app sources, type-checks the [core](Workspace.swiftpm/Sources/Core)
in Swift 6 mode, checks formatting, exercises the simulator preparation
script with synthetic command results, and runs debug and release tests.
Coverage measures **core source lines only**. Use `swift test` or
`swift test -c release` for an individual build. The outer [package](Package.swift)
does not import SwiftUI. Run tests inside this checkout because they read
the [v2 schema](../../docs/api/v2.openapi.json), the web app's
[synthetic events](../web/src/realtime/live/fixtures/chat-burst.jsonl)
and the [simulator project](Workspace.xcodeproj/project.pbxproj).

To repeat the [deterministic replay scenarios](Tests/WorkspaceCoreTests/InterleavingTests.swift)
alone, run `swift test --filter InterleavingTests`. For each sample, 300 fixed
seeds combine 80 actions such as queuing, losing a confirmation, changing
posting rights and reviewing a held reply. Failures identify the account,
seed and step. These scenarios exercise the in-memory client only.

To copy the committed playground from `apps/ios`, run

```sh
mkdir -p .build
git archive --format=zip -o .build/Workspace.swiftpm.zip HEAD Workspace.swiftpm
```

Extract the archive and open the whole `Workspace.swiftpm` folder.

## Unsigned Apple Simulator

Use a Git checkout of the exact revision under review on a Mac with Xcode
16.4 and an installed iOS 18.5 simulator runtime. The script records the
commit and any uncommitted changes under `apps/ios`. Run from that folder,
selecting the local Xcode installation if its path differs.

```sh
export DEVELOPER_DIR=/Applications/Xcode_16.4.app/Contents/Developer
xcodebuild -version
xcrun simctl list runtimes
python3 tools/simulator_smoke.py --runtime 18.5
```

The [smoke script](tools/simulator_smoke.py) builds the same
[Swift files](Workspace.swiftpm/Sources) once with signing disabled.
It creates a temporary iPhone 16 and iPad Pro 11-inch (M4), one at a time.
It installs and launches the sample, captures the screen, checks the
process is still running, then shuts down and deletes just the device it
created. Inspect `phone.png`, `pad.png` and `launch.json` in the printed
`.build/simulator-…` directory. Reject a blank or stuck launch screen even
if the script passes. A successful launch still leaves interaction testing open.

For hands-on checks open `Workspace.xcodeproj` in Xcode and run the Workspace
target on an iPhone and iPad **simulator**. Repeat the walkthrough above.
Check back gestures, software keyboard avoidance, hardware shortcuts, pointer,
rotation, narrow windows, dark mode and Reduce Motion. At the largest text
size, verify the full room and thread headings and reachable recovery actions.
With VoiceOver, check agent names, independent states and progress, quoted
sources, the selected task status, and focus after editing or cancelling.
Record Xcode and runtime versions, screenshots and any failures.

The [workflow](../../.github/workflows/ios.yml) runs Linux checks on relevant
public pull requests. Its 20-minute macOS job requires a manual dispatch
whose reviewed SHA matches the selected ref, after the portable checks pass.
GitHub requires the workflow on the [default branch](https://docs.github.com/en/actions/how-tos/manage-workflow-runs/manually-run-a-workflow)
before manual execution. Verify the [runner image](https://github.com/actions/runner-images/blob/main/images/macos/macos-15-Readme.md)
and [cost boundaries](PLAN.md#cost-and-install-boundaries) first.
No images or builds are uploaded by this workflow. Use a local Mac to
retain launch captures. No device signing, account setup or deployment
is part of this path.

## Delivery boundaries

[OfflineDemo](Workspace.swiftpm/Sources/Core/OfflineDemo.swift) keeps a
separate committed sample. [Workspace](Workspace.swiftpm/Sources/Core/Workspace.swift)
consumes a draft once and reuses its immutable input and idempotency key
for eligible retries. Reconciliation waits for an authorized refresh and
the end of [resume](../../docs/contracts/live.md) pagination. A matching
event needs the current owner, author, conversation, client key and a
visible message. Text equality never identifies a send. Automatic retries
stop at 24 hours from the first attempt or on clock reversal. An explicit
new send gets a new key. Real access decisions, durable storage and live
reply acceptance for AWD-369 remain open.
