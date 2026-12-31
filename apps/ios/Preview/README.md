# Offline Workspace in the SwiftUI web preview

These PNGs are direct captures of the running app frame in Chromium. The
offline preview compiler builds a SwiftUI subset as WebAssembly. The sizes
below refer to browser viewports. They demonstrate the sample's behavior
and layout in that renderer. Apple Simulator, physical devices, VoiceOver,
hardware keyboards and the Apple SDK build still need separate checks.

## Making room for a title

At 320 × 754 and `.accessibility5`, the original bar clipped “Trail maps”.
The new scrollable heading shows the whole name. “Ridge map proof” wraps to
a second line. Both headings fit their available space, 266 × 78 and
288 × 162 respectively. Conversation content below these headings scrolls.

| [Before · #496](before-320.png) | [Room](large-room.png) | [Thread](large-thread.png) |
| --- | --- | --- |
| <img alt="Earlier preview with the title shortened to Tra…" src="before-320.png" width="240"> | <img alt="Full Trail maps heading" src="large-room.png" width="240"> | <img alt="Full Ridge map proof heading on two lines" src="large-thread.png" width="240"> |

At 600 × 770, the full-width chat keeps Reconnect on one line. In a
1024 × 1024 window the sidebar returns, the unfinished thread is marked
as pending and all three recovery actions stack vertically. Moving the
reply back into the composer preserved its text through another resize.

| [Narrow window](large-split.png) | [Wide recovery controls](large-review.png) |
| --- | --- |
| <img alt="Reconnect and Queue fit in the narrow tablet window" src="large-split.png" width="310"> | <img alt="Send now, Edit and Dismiss appear on separate lines with the sidebar open" src="large-review.png" width="450"> |

The [320-wide thread at `.xxxLarge`](thread-text.png) shows the largest
ordinary type setting. It keeps an inline composer. The walkthrough checks
the title, draft and Reconnect button at six widths between 320 and 1024.

## Phone layout · 390 × 844

Pico answered while Lumen continued working. A quoted question was queued
before posting rights changed. The saved second draft remained separate.
Restoring posting did not send the held reply or replace the newer draft.

| [Agent updates](phone-agents.png) | [Read-only](phone-read-only.png) | [Posting restored](phone-restored.png) |
| --- | --- | --- |
| <img alt="Independent Pico and Lumen statuses" src="phone-agents.png" width="240"> | <img alt="A held quote and a separate saved draft" src="phone-read-only.png" width="240"> | <img alt="Send now and Dismiss above the newer draft" src="phone-restored.png" width="240"> |

The sample then lost a write confirmation and simulated a full refresh
after 24 hours. The existing post remains in the chat. A fresh send
requires confirmation. Dismissing discards only the local copy.

| [Delivery unknown](phone-expired.png) | [Confirming a new send](phone-confirmation.png) | [Narrow tablet · 507 × 900](split-queue.png) |
| --- | --- | --- |
| <img alt="Ambiguous delivery with a warning and two choices" src="phone-expired.png" width="240"> | <img alt="Warning that sending again may create a second copy" src="phone-confirmation.png" width="240"> | <img alt="Compact tabs, quoted draft, Reconnect and Queue after a resize" src="split-queue.png" width="270"> |

## Tablet layouts

In a 1194 × 834 window Robin has two projects and a DM with Pico. Jules
has Print studio, Bindery and a DM with Reed. Switching back restored the
quoted reply. Confirming a reset for Jules left Robin's thread draft and
task edit in place.

[![Robin composing a quoted reply with the sidebar visible](pad-reply.png)](pad-reply.png)

[![Jules in Bindery with Print studio and the Reed DM](pad-jules.png)](pad-jules.png)

The task changes to Review in portrait. Returning to its discussion shows
the same status, both agent findings and the unsent thread draft. The
sidebar keeps this discussion under Unfinished replies.

| [Task · 834 × 1194](pad-task-dark.png) | [Thread · 1180 × 820](pad-thread-dark.png) |
| --- | --- |
| <img alt="Review selected in the task and shown in the sidebar" src="pad-task-dark.png" width="300"> | <img alt="Dark thread, matching task state and draft" src="pad-thread-dark.png" width="520"> |

## How these were captured

All images are unedited. Two PNGs include one additional pixel row at the
browser frame boundary, 1180 × 821 for the dark thread and 1024 × 1025
for the large-text recovery controls.

The earlier frame uses the [original app source](https://github.com/Mischa-dev/agent-workspace/tree/046c9485f712ba1bd45146a9fe3a7a4c4bf7135f/apps/ios/Workspace.swiftpm/Sources).
The current frames use the [updated source](https://github.com/Mischa-dev/agent-workspace/tree/03350ad10437b5d83e935fd87703adb2b8a2bb2d/apps/ios/Workspace.swiftpm/Sources).
The regular build used the committed scene unchanged. The large-text builds
used temporary copies that changed only the scene root to
`WindowGroup { WorkspaceView().environment(\.dynamicTypeSize, .accessibility5) }`
or the equivalent with `.xxxLarge`. The earlier frame used `.accessibility5`.

To repeat in a Cloud environment with the SwiftUI preview runner, build
`Workspace.swiftpm/Sources` and both temporary copies. Serve each build
privately on a different loopback port. Finish compiling before running
Chromium. From `apps/ios`, substitute the regular, `.accessibility5` and
`.xxxLarge` ports respectively.

```sh
python3 -B tools/preview_checks.py --port 4331 --large-port 4332 --text-port 4333
```

The [walkthrough](../tools/preview_checks.py) uses Python Playwright with
Chromium, blocks requests outside each local preview origin, and writes
app frames to `.build/browser`. The reference run used preview runner 0.1.4,
Playwright 1.62.0, Chromium 156, 1× scale and reduced motion. The script
checks the rendered controls, counts posted replies separately from sidebar
snippets and tests both choices for an expired confirmation. To run one
check, pass `--only compact`, `--only adaptive`, `--only accessibility` or
`--only large_text` and the corresponding port. For the Apple
verification path see [Unsigned Apple Simulator](../README.md#unsigned-apple-simulator).
