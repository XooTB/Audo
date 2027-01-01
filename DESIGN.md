# Audo (working name): design

A fast, native audiobook player for Linux, Android and Windows. You put your own files on each device. The app recognises the book and picks up where you last listened, on any device. Sync is a separate, optional service.

Items marked **(default)** were never discussed. They are my choices, so object to any of them.
Section 15 says what is built so far, and where it differs from this plan.

## 1. Decisions

| Area | Decision |
|---|---|
| Audience | Built for you first, then open source, with a central sync server anyone can join |
| Platforms | Linux, then Android (10 and up), then Windows 11. Apple later: nothing may rule it out |
| Native | Each platform's own UI toolkit over one shared Rust core |
| Files | M4B/M4A, MP3 folders, AAC, Opus, Ogg, FLAC. No unlocking of protected Audible files |
| Import | Watch folders. Files are played in place and never changed |
| Same book? | Join silently when sure, ask when unsure, always undoable |
| Editions | Different recordings always stay separate |
| Conflicts | The latest listening wins, with a button to jump to the other place |
| Also synced | Bookmarks and notes, speed per book, history and stats, finished status, shelves |
| Accounts | Email and password, or Google. Open sign-up. Optional: the app works fully without one |
| Server cost | Free for users, with fair limits |
| Own server | Allowed, through an advanced setting |
| Privacy | HTTPS, strict separation between users, no analytics |
| Look | Strict and typographic, with one calm field of colour taken from the cover |
| Licence | MPL-2.0 for core and apps, AGPL-3.0 for the server |
| Code | Private until the Linux app plays and syncs, then public |
| Commits | Only ever made as the owner, with no AI credit anywhere. Enforced by a gate (section 14) |

## 2. The parts

```
Linux app              Android app            Windows app
GTK4 + libadwaita      Compose + Media3       WinUI 3 + libmpv
+ libmpv
       \                    |                    /
        \___________ Rust core library _________/
                  scan, tags, chapters, matching,
                  library database, search, sync
                            |
                          HTTPS
                            |
                  Sync server (separate program)
                  Rust on one Fly VM, Postgres at Neon
```

- **The core does no playback and draws no UI.** It turns "3h 12m into this book" into "file 7, 4m 10s", and decides things like how far to rewind after a pause.
- **The core reads chapters, tags and covers itself**, so every platform shows the same ones whatever its audio engine does.
- **The core reads from open files, not paths**, because Android doesn't hand out normal paths.
- **The apps never wait for the server.** Everything is saved locally first and sent afterwards.

## 3. Reading a library

- One folder is one book. Subfolders such as "CD 1" and "Disc 2" are joined. **(default)**
- A folder holding several M4B files is several books, unless their tags say they are parts of one. **(default)**
- MP3 order comes from disc and track numbers if they are complete and unique. Otherwise it is natural filename order, so 2 comes before 10. **(default)**
- Chapters come from inside the file. If there are none, each file is a chapter.
- Folders are rescanned when the app opens and whenever you come back to its window.
- If files disappear, the book moves to "On your other devices" or is marked missing. **Its history is never deleted.**

**Missing details** are looked up automatically when a book is opened. This is explained on first run and can be turned off.
- Lookup only fills gaps. It never overwrites good tags or changes files.
- The source is Open Library. It asks not to be used for whole libraries at once, so only the opened book is looked up, once, with at most one request a second.
- A gap is filled only if the title is exactly the same and only one author fits.
- Title and author can also be edited by hand. This syncs. A file named `cover.jpg` beside the book sets its cover.
- An ID found by lookup is a guess, so it is never used to join histories.

## 4. Is it the same book?

This runs on the device, against the list of books already in your account.

| Evidence | Result |
|---|---|
| Same audio data (ignores tags, so re-tagging is harmless) | Join silently |
| Same ASIN inside the file, and length within 1% | Join silently |
| Same title, author and narrator, and length within 1% | Join silently |
| Similar title and author, length within 3%, or narrator unknown | Ask "Same book?" |
| Narrators known and different | Separate, no prompt |
| Anything else | Separate, no prompt |

- The percentages are starting values, to be tuned on real files.
- "Same audio" compares the length of the audio data and three samples from it. It doesn't read whole files, which would be slow on a phone.
- If two offline devices each add the same book, the two records are joined at the next sync. The join is itself a record, so it can be undone.

## 5. Where you are, and sync

**A place** is stored as chapter, time into the chapter, total time, and which copy it was measured in.
- Same copy: exact.
- Another copy with the same number of chapters: same chapter, with the time scaled to fit.
- Another copy with different chapters: scaled by total length, and shown as approximate.

**Listening sessions** are the source of truth: which book, which device, from where to where, when, at what speed. Your current place is the end of the latest session. Stats, history and undo all come from the same records.

**Everything else** (bookmarks, speed, finished, shelves) is one small record each, and the newest change wins. Deletions are records too, so a deleted bookmark can't come back.

**When it syncs**
- It sends on play, pause, seek, and every 30 seconds while playing. The current session record is extended, not duplicated.
- It fetches on opening the app and on pressing play.
- **Pressing play never waits more than about 0.3 s for the server.** If a newer place arrives late, you get a "Jump to chapter 9" button. The audio never jumps by itself.

**Taking over from another device:** while playing, a device keeps one request open to the server. If you press play elsewhere, the new device starts at the first one's estimated current spot, and the first one pauses.

**Wrong clocks:** "latest" depends on time, so the server compares each device's clock with its own at every sync and corrects the difference.

## 6. Server

- One Rust program on one small Fly VM, and a Postgres database at Neon, both in Singapore. The VM keeps nothing. Each device has its own SQLite file, as it has to work without a network.
- **Backups:** Neon can take the database back to an earlier moment, on its free plan for only 6 hours. The devices have everything as well, and fill in what is missing afterwards. It does not go live until a restore has been tested.
- **Encrypted** all the way to the database. The server refuses a remote one that can't.
- **Size:** about 10 sessions a day at 200 bytes is roughly 0.7 MB per person per year before indexes. Neon's free 1 GB goes a long way. Its free computing time runs out first: it lasts for some 13 hours a day at the smallest size, and the database is awake while anybody has the app open.
- **Limits:** caps on requests and storage per account, and on sign-ups per address.
- **Running your own copy:** the same program or Docker image, with any Postgres. Email and Google sign-in are optional there.

### Accounts
- You sign in with your email address; there is no separate username. **(default)**
- A code sent by email proves the address is yours. With it you choose a password. That is one and the same step for a new account and for a lost password, so nobody can find out which addresses have an account.
- Google sign-in opens the system browser on every platform, and the server handles it. That is one implementation, and self-hosters configure only their server.
- Google and password logins with the same email become one account only if both are verified.
- Each device gets its own random token, stored in the system's keychain (or, where there is none, in a file only you can read) and stored only as a hash on the server. Any device can be signed out remotely.
- You can export everything, and delete the account.

### Keeping users apart
- Every row carries its owner. The owner comes from the verified token and never from the request.
- Server code can't touch data without that verified user value, so forgetting the check is a compile error, not a leak.
- For every endpoint, a test signs in as user B and tries to read, change and delete user A's data. All must fail.
- Signing in as someone else on a shared device never uploads the previous person's history.

## 7. Player

**In the first version:** play and pause, chapter list, skip, speed at natural pitch, sleep timer (minutes or end of chapter, with fade), rewind after a pause, bookmarks with notes, search and sorting, shelves, stats, media keys, lock screen and Bluetooth controls.

| Behaviour | Value **(all defaults)** |
|---|---|
| Skip | 15 s back, 30 s forward, adjustable |
| Speed | 0.5x to 3.5x in steps of 0.05, remembered per book |
| Volume, on computers | An icon in the player and the bottom bar. A click mutes, and a slider slides out under the pointer. Also mouse wheel, keys, and the desktop's own controls. Up to 100%, remembered per computer. Phones use their volume buttons |
| Rewind after a pause | None under 1 min, 5 s after 1 min, 15 s after 1 h, 30 s after a day |
| Finished | Under 1 minute left, or marked by hand |
| Language | English, with text kept translatable |

**Screens:** Library (continue listening, all books, on your other devices), Player, Chapters and bookmarks, Stats, Settings and account, First run.

**Look:** strict grid, big left-aligned type, no shadows or gradients, light and dark. One open-licensed typeface is shipped in all three apps so they read as one product. Standard platform navigation and controls sit underneath.

- **One field of colour.** It belongs to the open book: half of the player, and the band at the bottom of the library. It takes the cover's main hue, toned down, with light or dark words on it, whichever reads better. Grey covers get a grey field. Everything else is ink on paper, buttons and switches included.
- **Player:** the cover on its field, then a big title, a ticked progress line that fills up solid, a round play button, and chapters as plain lines. The current one is bold. The buttons are centred under the progress line, and the volume icon sits at the right end below them.
- **Library:** sections and shelves are big words along the top, and the covers get the full width. No sidebar, no boxes.
- **In a narrow window** the same parts stand one above the other.
- **On a phone** they do, too. A strip at the bottom of the player always shows how much is left and opens chapters, bookmarks and history. There is no volume icon. Sideways, the cover and the buttons stand side by side. On a small phone the cover shrinks before any button leaves the screen.

**Accessibility:** full keyboard use, screen reader labels, and respect for system text size and reduced motion.

## 8. What "super fast" means

Targets, measured with a generated library of 1,000 books. The Android figures are for your phone.

| Action | Linux / Windows | Android |
|---|---|---|
| Open the app to a usable library | 0.3 s | 1 s |
| Press play to hearing sound | 0.2 s | 0.3 s |
| Search results per keystroke | 0.05 s | 0.1 s |
| Rescan with nothing changed | 1 s | 5 s |

## 9. Testing

- **Generated books** in every format, with known chapters and lengths, including awkward ones: variable-bitrate MP3s, missing tags, odd numbering, no chapters, damaged files.
- **Your real books**, read only.
- **Seek accuracy:** jump to a known spot in each format on each engine and measure the error. This guards against Android's inexact MP3 seeking.
- **Sync:** simulated devices going offline, returning in random order, with wrong clocks. All must end up agreeing, and no session may be lost.
- **User separation:** section 6.
- **On real hardware:** background playback, Bluetooth, calls and battery on your phone; sleep and media keys on Windows.

## 10. Build order

Each step is finished before the next begins.

1. **Core.** Done when a command-line test lists your real books with correct order, chapters and covers, and matching passes its test cases.
2. **Mockups.** Library and player, phone and desktop. Done when you approve them.
3. **Linux app.** Done when you'd use it daily without sync.
4. **Server and sync.** Done when two separate copies of the Linux app stay in step, the separation tests pass and a backup has been restored. **The code can then go public**, but only through the commit gate.
5. **Android app.** Done after real use on your phone.
6. **Windows app.** Done after testing on your Windows 11 install.
7. **Public launch.** Final name, domain, stores, open sign-up.

**Releases:** Flatpak and AUR for Linux; GitHub, then Play Store for Android; Microsoft Store and GitHub for Windows.
All apps share one version, in `Cargo.toml`. `release.sh` raises it and makes the tag, and GitHub builds and publishes what is tagged.

## 11. Still unknown

| Unknown | Settled by |
|---|---|
| Whether the C# link to the Rust core is good enough | A small trial before the Windows app starts. Fallback: a hand-written C interface |
| How well both engines handle unusual files | Seek and playback tests in steps 3 and 5 |
| Final public name | You, before launch. An audio product called Audo Studio may already exist, and another app with the ID `com.audo.app` has data on the owner's computer. Files of this app are therefore kept under `dev.audo.Audo` |

## 12. What only you can do

Needed in steps 1 to 3:
- The path to your audiobook folder

Needed to make the commit rule watertight:
- The GitHub rulesets in section 14

Needed before the server goes live:
- The domain you own
- An account with an email-sending service. Fly and Neon are there.
- A Google Cloud project for Google sign-in

Needed before the first release on GitHub:
- The key that signs the Android app: `sh android/key.sh`, and a copy of it somewhere safe

Needed before store releases:
- An Android developer account, which asks for ID and a fee, and 12 testers for 14 days for the Play Store
- A Microsoft developer account

## 13. Left out of the first version

iPhone, iPad and Mac. Web player. Android Auto, widget, Chromecast, watch apps. Skip silence, volume boost, equaliser. Uploading or streaming audio. Protected Audible files. Linking different editions. Sharing and social features. Payments. End-to-end encryption.

## 14. The commit rule and its gate

The rule is in `AGENTS.md`, section 1. Two layers enforce it with the same script, `.githooks/check`:

1. **On this machine**, git refuses to create a bad commit, tag or merge, even with `--no-verify`. An agent running as the owner could still switch this off on purpose.
2. **The gate** (`gate/install.sh`) is a repository owned by a separate system account. Agents can push to it but can't change it. It holds the only key that may publish to GitHub.

**On GitHub, once the repository exists**
- Add the gate's key as a deploy key with write access.
- Add a ruleset covering all branches and tags that restricts creating, updating and deleting them, with deploy keys as the only bypass. GitHub enforces rulesets on public repositories for free, but on private ones only with a paid plan.
- Keep any GitHub login that can administer the repository off machines where agents run. This one has an SSH key that may be able to push directly, which the ruleset blocks.

**Limits:** identity is checked exactly, but wording is matched against known names and phrases, so an AI credit phrased in a new way could get through. The same rule also refuses commits by outside contributors; decide how to handle those before going public.

## 15. Built so far

Steps 1, 3 and 4 were built without the owner at hand, so these choices are still open to objection. Step 5 was begun on 1 January 2027.

**Waiting for the owner**
- **The look isn't approved yet.** The first version was turned down on 31 December 2026: loud blocks of accent colour, an empty sidebar and small covers. Section 7 describes the second.
- The gate is installed and publishes to github.com/XooTB/Audo, which is public, since 1 January 2027. The GitHub rulesets of section 14 are still to be added: until then an agent could push around the gate with the owner's SSH key.
- The server runs at audo.fly.dev since 1 January 2027, for trying out. The owner's account works there. Two devices haven't been tried against it yet, only in the tests. Without an email service, codes are only in the server's log.
- The Flatpak is built and started on GitHub with every change, but nobody has used it yet. No release has been published.
- **The Android app has never run on a phone.** Its tests run on the computer, with the real core but a stand-in for the phone's audio. Sound, seek accuracy, Bluetooth, calls, battery and the speeds of section 8 are unknown until it does.

**Not built yet**
- On Android: shelves, statistics, changing a book's details, telling joined copies apart, and any speed besides the nine in the menu.
- An address for Open Library to write to. It asks frequent users for one, and allows them more requests. It needs a public address first.
- Translations. All texts are plain English in the code.

**Decided along the way**

| Topic | What it does | Why |
|---|---|---|
| Records | Books, joins, sessions, bookmarks and all else are one table of small records. The newest version of each wins | One rule for syncing everything |
| The app's own guesses | Never overrule a person's answer, from whatever device it came | Otherwise a new phone could undo it |
| Same title, other number | "Book 1" and "Book 2" are never the same book | Their lengths can be close by chance |
| M4B files in a folder | Parts of one book if their tags number them, and they either count themselves ("3 of 58") or hold one chapter each and share a title or are short. Otherwise separate books. Different file types in one folder are separate copies | Seen in real folders |
| A new book in an old place | Keeps the history only if title and author fit. If the title fits only partly, it asks | Folders get reused, and books get replaced by better copies |
| A place picked while paused | Counts like listening: it is kept, and other devices follow it | You may set your place first and listen later |
| "Next" in the last chapter | Does nothing | It would skip the rest of the book |
| Taking over | Pauses the other device only if it plays the same book | Two people may share an account |
| "Jump to…" | Offered only if the places are more than a minute apart. While nothing plays and you haven't moved, the place simply follows | Fewer questions |
| "Elsewhere" | Lists only books you have listened to | Else it would repeat your whole library |
| Postgres for the server | Chosen by the owner on 1 January 2027, in place of SQLite with a streamed backup | Nothing that matters is on a machine of our own |
| Restored backup | `audo-server restored` makes the devices send again what the backup missed | A backup is always a little old |
| Server limits | 120 requests at once and then 2 a second for each device, twice that for all devices of a person. 1,000 records per exchange, 50 MB per person | One broken device must not lock out the others |
| AudiobookDB | Not used | Read on 31 December 2026: covers are excluded from its licence, and an app like this needs registration, plus a key from each user |
| Reading files | One at a time | Several at once took twice as long on a hard disk |
| Book colours and small covers | Made in the core | The same on every platform |
| Folders on Android | Android's own folder picker, for the phone's storage and its card. No permission to see all files | The Play Store hardly allows that one, and nobody has to trust the app with everything |
| Files on Android | The core gets names from the app and reads the open files itself | One reader for all platforms |
| Lock screen, headphones | Show the current chapter as if it were the whole track. "Next" and "previous" change the chapter | A 20-hour line can't be aimed at |
| The token on Android | In a file, sealed with a key from the phone's key store | Android has no keychain for apps, only for keys |
| Google sign-in on Android | The browser comes back through the link `audo:signin`. On computers the app listens on a local port | Android may stop or close the app while the browser is open |
| "Jump to…" on Android | Stays until it is answered | It may come while the phone is in a pocket |
| Typeface | Adwaita Sans, under the open OFL licence | Neutral, and good with numbers |
| Needs | GTK 4.16 and libadwaita 1.7. Older systems use the Flatpak. On Android a 64-bit phone | Released in 2024 and 2025 |

**Known limits**
- On Android, what couldn't be sent while offline goes out the next time the app is opened or plays, not as soon as the network is back.
- `.cue` files are ignored.
- Searching 1,000 books took 27 ms for the slowest key on 31 December 2026, on a fast desktop. A slow computer may miss the target of 50 ms: nearly all of it is GTK drawing the covers.
- After a restore, devices that were signed out, old passwords and deleted accounts since the backup are back.
- Anyone can use up the sign-in attempts for somebody else's address, and so keep that person from signing in for a while. Devices that are signed in don't notice.
- The server doesn't cut off very slow connections by itself. Fly's proxy has to.
