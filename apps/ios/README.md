# Workspace for iPhone and iPad · offline sample (AWD-362)

Open **Workspace.swiftpm** as an app playground in Swift Playgrounds or Xcode
with iOS 17 or later support. The sample opens in **Trail maps**. All names,
messages and tasks are invented. There is no network client, account setup,
persistent storage, telemetry or package download. Closing the app or
confirming **Demo → Reset sample** discards the changes.

The app uses SwiftUI for navigation, reading, replying and task edits. A
regular-width window has a project and DM sidebar with a detail stack. A
compact window has separate Chats and Tasks histories. Resize the window
mid-reply to try the same draft and route in both layouts. At accessibility
text sizes the Demo menu uses the ellipsis button, and Send or Queue moves
below the field. The playground and the simulator target use exactly the
same [source files](Workspace.swiftpm/Sources).

## Try it

1. Read Pico’s short answer and tap the quoted question to find its source.
   Reply to Pico, type a draft and switch to the Pico DM. The draft stays in
   Trail maps. Cancel the quote to keep the text. Send with the button or
   Command-Return.
2. Follow the print request to **Ridge map proof** and **FG-12**. Choose
   **Review** and go back. The thread, parent message and task list should
   agree. **Press notices** and **Select a paper stock** are read-only.
3. Choose **Demo → Next agent update** once. Pico answers while Lumen is
   still working. Step again to finish the second check. Open the thread
   for their findings. **Field notes** shows waiting and failed requests.
4. **Pause updates**, queue a message and try to change a task. Task edits
   wait for a connection. **Reconnect** should show one copy of the message.
5. Enable **Lose next send confirmation** and send another message. The
   local fixture saves it while the client shows *Waiting for confirmation*.
   Reconnect to reconcile the saved row without adding a second one.

## Run the portable tests

From the repository root with Swift 5.9 or later on Linux or macOS, run

```sh
cd apps/ios
swift test
swift test -c release
```

The outer [Swift package](Package.swift) builds the app’s [core](Workspace.swiftpm/Sources/Core)
without SwiftUI. Run the tests in this checkout because two contract tests
read the [v2 operations](../../docs/api/v2.openapi.json) and the web client’s
[synthetic events](../web/src/realtime/live/fixtures/chat-burst.jsonl).
To copy just the app playground, run this in `apps/ios` after committing.

```sh
mkdir -p .build
git archive --format=zip -o .build/Workspace.swiftpm.zip HEAD Workspace.swiftpm
```

## Verify both layouts in Simulator

On a Mac with Xcode 16 or later selected and an iOS 17 or newer Simulator
runtime installed, run the following from `apps/ios`. The small Xcode
project is a simulator-only build target. It uses no team or signing profile.

```sh
xcodebuild -project Workspace.xcodeproj -target Workspace \
  -configuration Debug -sdk iphonesimulator ONLY_ACTIVE_ARCH=NO \
  CODE_SIGNING_ALLOWED=NO CODE_SIGNING_REQUIRED=NO \
  SYMROOT="$PWD/.build/simulator" OBJROOT="$PWD/.build/sim-objects" \
  CONFIGURATION_BUILD_DIR="$PWD/.build/simulator-app" build
xcrun simctl list devices available
```

Pick one iPhone and one iPad UDID from that list. Replace both placeholders
below with the chosen simulator IDs and run the block after a successful build.

```sh
phone="IPHONE_UDID"
pad="IPAD_UDID"
app="$PWD/.build/simulator-app/Workspace.app"
open -a Simulator
for id in "$phone" "$pad"; do
  xcrun simctl bootstatus "$id" -b &&
  xcrun simctl install "$id" "$app" &&
  xcrun simctl launch --terminate-running-process "$id" example.workspace.offline || break
done
```

Repeat the walkthrough on both. Check the keyboard and back gestures,
rotate the iPad and resize to a narrow window while editing. Try dark mode,
Reduce Motion and accessibility text sizes. With VoiceOver, check that each
agent’s name, status and progress are readable separately and the reply,
send, queue and reconnect controls have meaningful names. Once the desired
screens are visible, capture them with

```sh
xcrun simctl io "$phone" screenshot .build/phone.png
xcrun simctl io "$pad" screenshot .build/pad.png
```

The Linux tests and browser preview leave the Apple SDK build, opening the
playground on the target iPad, accessibility checks and device acceptance
outstanding. The sample cannot establish live reply behavior for AWD-369.

## Boundaries for a connected client

- `OfflineDemo` holds the committed sample separately from the client cache.
  `Workspace` consumes a draft once, keeps the same immutable input and
  `Idempotency-Key` for retries, and stops automatic retries after 24 hours
  from the first attempt or on clock reversal. It never deduplicates by text.
- On [resume](../../docs/contracts/live.md), apply membership losses, refetch
  authorized rows and use the returned position. Drain all pages before
  retrying. For `message.created`, match `clientMessageId`, owner, author
  and conversation to a saved row. A full resync uses the original write
  receipt when no event is available. Restricted threads inherit their root.
  Progress belongs to one request, agent and claim generation.
- Task status uses the supplied workflow, direct-edit capability and
  `expectedVersion`. The sample has no proposal flow. The server must
  decide permissions for every real read and write.
- A connected version still needs generated operation types, a revocable
  device session accepted by [live ticket and resume](../server/src/realtime/contract/http.rs),
  Keychain storage, a durable account-scoped outbox and cache eviction on
  sign-out or lost access. Push and document editors are outside this slice.
