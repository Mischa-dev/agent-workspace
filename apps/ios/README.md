# The iPhone and iPad app

One app for both. Chats and tasks are screens of its own; everything else
(pages, sheets, whiteboards, settings, whatever ships next) opens as the web
app's own page inside it, already signed in.

## Why it is built this way

What was wanted was the best app to use that isn't a burden to keep up. The
server has over 500 operations and grows every week, so the question was how
much of it to build twice.

| Way | To use | To keep up |
|---|---|---|
| Everything in SwiftUI | The best | Every feature is built twice, for ever. The page, sheet and whiteboard editors alone are years of work |
| The web app in a frame (or added to the Home Screen, which works today) | Typing, scrolling, going back and losing the connection all feel like a web page | Nearly nothing |
| React Native | Close to SwiftUI | A third kind of interface beside the web's and the server's, and its own yearly upgrades |
| **SwiftUI for chats and tasks, the web's pages for the rest** | The best where the time goes | Small, and new features need nothing |

Five choices keep it small:

1. **One rule for what the app doesn't know** (`Core/Place.swift`). An address
   it has a screen for opens there. Any other opens as that page of the web
   app. Nothing is ever missing, only less native.
2. **It reads only what it shows** (`tools/api.json`, about 16 operations).
   The types are written from the server's own API description. The server may
   add anything; taking away something the app uses fails the server's checks.
3. **Live updates know no events** (`Core/Live.swift`). Whatever an event
   says, the ids in it changed, and a screen showing one reads again.
4. **Every screen is one or two `Query`s** (`Core/Query.swift`): what was last
   seen at once, then the server's answer, then again when it changes. That
   is also how it works without a connection.
5. **Nothing from outside.** No package but Apple's, no project generator, and
   new files need no change to the Xcode project.

**When to build a screen here:** when the web's page is clearly worse on a
phone and people open it every day. Otherwise improve the web page, and both
get it.

## Where things are

| | |
|---|---|
| `Package/Sources/Core` | The API, sign-in, live updates, sending. No screens, all tested without a simulator |
| `Package/Sources/Screens` | The screens |
| `App`, `Workspace.xcodeproj`, `Workspace.xcconfig` | The entry point, icon and settings |
| `UITests` | The app used on a simulator, against a real server |
| `tools` | The API types, and the server the tests run against |

On the server: `auth/app.rs` (signing in) and `styles/inApp.css` in the web
app, which takes the web's own menus off a page shown in here.

## Signing in

The app opens the system browser at the server's `/oauth/app`, so every way
in the server offers works, and the app never sees a password. What comes back
is a code that works once, within a minute, and only for the app that asked.
It becomes an ordinary session, kept in the device's keychain, listed with the
other devices in Account settings and ended there.

## Put it on your own iPhone or iPad

You need a Mac with Xcode 26 or later and an Apple account. A free one works,
with a limit Apple sets: the app stops opening after 7 days, until you do the
last step again. Nothing in it is lost.

1. In Xcode › Settings › Accounts, add your Apple account.
2. Connect the device with a cable once and trust the Mac. On the device, turn
   on Settings › Privacy & Security › Developer Mode.
3. Open `Workspace.xcodeproj`. Choose the Workspace target › Signing &
   Capabilities › your team. (To keep that out of Git, put it in
   `Local.xcconfig` instead: `DEVELOPMENT_TEAM = <team id>`.)
4. Choose your device at the top and press Run. The first time, the device
   asks you to trust yourself under Settings › General › VPN & Device
   Management.

After the first time, the Mac can install over Wi-Fi.

A paid developer account ($99 a year) makes that a year rather than 7 days,
and is the only way to get notifications while the app is closed.

## Changing it

```sh
swift build --package-path apps/ios/Package   # everything compiles, in seconds
swift test --package-path apps/ios/Package    # Core's tests
```

Both run on a Mac without Xcode. If `swift build` can't find `SwiftUIMacros`,
that is the newest command line tools missing a part that only Xcode has: set
`SDKROOT` to the older SDK beside it, in `/Library/Developer/CommandLineTools/SDKs`.

Simulators need Xcode. CI runs the app on an iPhone and an iPad for every
change here (`.github/workflows/ios.yml`) and keeps the pictures with the run.

### When the API changes

- **The server's check says the app uses something that is gone.** Installed
  apps use it too, so keep it if you can. Otherwise change `tools/api.json`
  and the screen, and run `tools/generate_api.py`.
- **The app should show something more.** Add the field to `tools/api.json`
  and run `tools/generate_api.py`.

## Not done yet

- Notifications while the app is closed: they need a paid developer account.
  The web app added to the Home Screen has them today.
- Sending a file or photo from a chat. Until then: More › Open as a web page.
- Downloading a file from a web page shown in the app.
- Answering an agent's question or approval has no screen of its own; it opens
  as a web page.
