# Audo (working name)

An audiobook player for your own files that keeps your place on all your devices.
What it is and why it is built this way: [DESIGN.md](DESIGN.md). Rules for changing it: [AGENTS.md](AGENTS.md).

| Folder | What it is |
|---|---|
| `core/` | Everything the apps share: reading files, recognising books, history, syncing. No screen, no sound |
| `linux/` | The Linux app: GTK 4.16, libadwaita 1.7, libmpv, libsecret |
| `android/` | The Android app: Compose, Media3. Android 10 and up, 64-bit ARM |
| `bridge/` | The core for Kotlin, through UniFFI |
| `server/` | The sync server: one program, one SQLite file |
| `gate/`, `.githooks/` | What keeps the commit rule |

## Linux app

```sh
cargo run --release -p audo-linux                                      # try it
cargo build --release -p audo-linux && sh linux/install.sh             # put it in your menu
sh linux/install.sh remove                                             # take it out again
```

`AUDO_SERVER=https://…` while building sets the server the app offers. Without it, people type an address.

## Android app

Needs JDK 21, Gradle 9.9, `rustup target add aarch64-linux-android`, and in `ANDROID_HOME`: platform 37.0, build-tools 36.0.0,
NDK 28.2. Gradle builds the core by itself.

```sh
cd android
gradle assembleRelease                                                 # build/outputs/apk/release/audo-release.apk
adb install -r build/outputs/apk/release/audo-release.apk              # onto a phone with USB debugging
gradle testDebugUnitTest                                               # no phone needed, but ffmpeg
AUDO_BOOKS=/a/folder AUDO_SHOTS=/tmp/pictures gradle testDebugUnitTest --tests '*ScreensTest*'     # pictures of a real library
```

It is signed with the test key of the computer that built it. An app from another computer has to be removed before it installs.

## Server

```sh
cargo run --release -p audo-server     # on 127.0.0.1:8080; codes that would be mailed are printed
```

Its settings are listed at the top of [main.rs](server/src/main.rs). Files for putting it online are in
[server/deploy](server/deploy); they have not been used yet.

## Tests

```sh
cargo test                             # needs ffmpeg and gtk4-broadwayd; opens no windows on your screen
AUDO_BOOKS=/a/folder AUDO_SHOTS=/tmp/pictures cargo test -p audo-linux tour -- --ignored       # pictures of a real library
AUDO_BOOKS=/a/folder cargo test --release -p audo-linux speed_targets -- --ignored             # the targets of DESIGN.md
```

The core and the apps are under the [MPL-2.0](LICENSE), the server under the [AGPL-3.0](server/LICENSE).
The typeface in the apps is Adwaita Sans, under the [OFL](linux/assets/AdwaitaSans-LICENSE).
