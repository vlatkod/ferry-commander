# Requirements for Freight Commander

What Freight Commander must do and how it must behave. Each requirement has an ID, such as
`TRF-4`, for use in issues, pull requests and tests. [architecture.md](architecture.md)
describes how the code is laid out.

These are goals, not a description of what works today. Most of them are for version 1.0.
What [version 1.1](#version-11-planned) adds has a part of its own.

- Losing a user's file is the worst thing this app can do. Where requirements
  pull in different directions, [data safety](#rules-that-protect-files-trf)
  comes first.
- "Assumption, to be measured on hardware" marks behaviour or a number that has
  not yet been proven on real phones. See the [hardware tests](#hardware-tests).
- The prototypes in `design/` show layout, states and wording. Where they differ
  from this document, this document wins.

Version 1.0 connects over USB only. It consists of a Mac app (macOS 14 or later,
Apple silicon and Intel) and a terminal app.

## Contents

- [Core architecture (ARC)](#core-architecture-arc)
- [Connection (CON)](#connection-con) and [access to Mac folders (ACC)](#access-to-mac-folders-acc)
- [Screens (SCR)](#screens-scr)
- [Transfers and data safety (TRF)](#transfers-and-data-safety)
- [Smart Import (IMP)](#smart-import-imp)
- [Previews (PRE)](#previews-pre) and [video (STR)](#playing-videos-from-the-phone-str)
- [Design values](#design-values)
- [Languages (LOC)](#languages-loc) and [accessibility (A11Y)](#accessibility-a11y)
- [Terminal app (TUI, CLI)](#terminal-app)
- [Open source (OSS)](#open-source-oss), [builds (CI)](#builds-ci),
  [website (WEB)](#website-web) and [releases (REL)](#releases-rel)
- [Version 1.1](#version-11-planned): [Wi-Fi (WIFI)](#wi-fi-in-the-core-wifi),
  [Android app (AND)](#android-app-and), [files on the phone (FIL)](#files-on-the-phone-fil),
  [pairing (PAIR)](#pairing-pair), [security (SEC)](#security-of-the-connection-sec),
  [only photos (SHR)](#when-the-phone-shares-only-photos-shr),
  [the same phone (SAME)](#the-same-phone-over-cable-and-wi-fi-same),
  [settings of the Android app (SET)](#settings-of-the-android-app-set) and
  [storage view (STO)](#storage-view-sto)
- [Hardware tests](#hardware-tests)

## Core architecture (ARC)

| ID | Requirement |
|---|---|
| ARC-1 | The core knows nothing about SwiftUI, ratatui, colours or translated text. It returns typed errors and states, and the apps do all wording and formatting. |
| ARC-2 | The boundary to Swift (UniFFI) is coarse: folder pages and state snapshots, not one call per file. Progress updates are limited to about 5 per second (assumption, to be measured on hardware). |
| ARC-3 | The core reads and writes through a stream interface or file descriptor, not only file paths. Sandboxed Mac folders need this, and so would Android. |
| ARC-4 | USB sits behind a transport interface, so that Wi-Fi can be added without touching the queue. |
| ARC-5 | Prefer pure-Rust dependencies, so that building for Android stays simple. |
| ARC-6 | Pin the `mtp-rs` version, because its interface changes between releases. Version 0.43.1 is MIT or Apache-2.0, needs Rust 1.90 and works with any async runtime. |
| ARC-7 | Each device has one session and one operation at a time. Two devices may work in parallel. |
| ARC-8 | The queue and the import history survive quitting and crashes. |

## Connection (CON)

A phone moves through these states:

- **Waiting**, then **Connecting**, then **Ready**. The first start shows Welcome
  before Waiting.
- **In use**: macOS or another program holds the phone. It connects once the
  phone is free.
- **Locked**: returns to Ready when the phone is unlocked.
- **Unplugged**: returns to Waiting. With two devices, unplugging one keeps the
  app in Ready.

| ID | Requirement |
|---|---|
| CON-1 | Waiting shows three steps: connect the cable, unlock, choose File transfer. The app connects by itself once the phone is available. |
| CON-2 | When macOS holds the phone, say so and name the app holding it if possible. The App Store version shows steps to follow, because sandboxed apps can't stop other processes. The Homebrew version, which can run outside the sandbox, offers "Fix Connection". The app keeps checking and connects by itself once the phone is free. (Assumption, to be measured on hardware.) |
| CON-3 | When the phone is locked, its pane says "Unlock [device] to continue". Its transfers wait and continue after unlocking. |
| CON-4 | Unplugging never crashes the app or loses the queue. Affected transfers become "Interrupted", and reconnecting the same phone resumes them. |
| CON-5 | Recognise a device by a stable ID, not its name. Two phones of the same model must not be mixed up. |
| CON-6 | Ejecting during a transfer asks first. "Keep Transferring" is the default button. Ejecting cancels the unfinished transfers on that phone, and the originals stay. |
| CON-7 | When the terminal app has the phone, the Mac app's pane says so and offers "Try Again". Copying, importing and ejecting are off for that phone, and everything else keeps working. If it can't be told which app has the phone, say "in use by another app". See TUI-5. (Assumption, to be measured on hardware.) |

## Access to Mac folders (ACC)

| ID | Requirement |
|---|---|
| ACC-1 | A sandboxed app can't browse the home folder freely. The welcome flow asks the user to choose a folder with the standard macOS dialog and explains why. The app remembers that access after a restart. |
| ACC-2 | Refusing is fine. The Mac pane then shows "Choose Folder", and the phone side still works. |
| ACC-3 | If a folder was moved, deleted or is on an unplugged drive, ask again. Never save somewhere else without saying so. |
| ACC-4 | "Open Freight Commander when an Android device is connected" needs a background item. It is off until the user turns it on, and it also appears in Settings. |
| ACC-5 | Copying or importing to a folder without access asks for that folder, then continues. Settings lists the chosen folders, and each can be removed. |
| ACC-6 | The App Store and Homebrew versions ask for access in the same way, so there is only one flow to build and test. |

## Screens (SCR)

| ID | Screen | Done when |
|---|---|---|
| SCR-1 | Welcome | Shows language, what the app does, folder access and connection help. Appears once and can be reopened from the app menu. |
| SCR-2 | Sidebar | Lists devices with each storage and its free space, phone shortcuts (Camera, Screenshots, Download and similar) and Mac folders. Only shows shortcuts that exist. |
| SCR-3 | File panes | List with name, date, size and kind, sortable by column, or icons. Keeps selection and scroll position when moving back and forward. Scrolls smoothly with 10,000 files. |
| SCR-4 | Two panes | The active pane is obvious. Copy and Move go to the other pane. Tab switches panes. |
| SCR-5 | Search | Filters the current folder as you type. The empty result offers "Clear". |
| SCR-6 | New folder, rename | Rejects empty and duplicate names, `/` and `:`. If the phone refuses a name, the dialog stays open with a clear reason. |
| SCR-7 | Delete | On the Mac, items go to the Trash. On the phone, the dialog says they can't be recovered. "Stop" ends it. Over Wi-Fi, that works in the middle of a folder. Over the cable, the phone deletes a folder in one step, so it ends after that. What is deleted stays deleted. |
| SCR-8 | Transfers popover | Shows each file's progress, speed and time left, with pause, resume, cancel and retry. Finished items can be cleared. |
| SCR-9 | Conflict dialog | Replace, Skip or Keep Both, with "apply to all". "Cancel All" and Escape stop the whole operation before anything is copied. "Keep Both" is the default button. |
| SCR-10 | Info inspector | Large preview, general details, and media details when known. Several selected items show a combined count, size and kinds. |
| SCR-11 | Quick Look | Space or F3 opens the real macOS Quick Look panel. Arrow keys move through the folder. Videos on the phone open in Freight Commander's own player instead (STR-1). |
| SCR-12 | Menu bar item | Shows devices, up to three transfers and overall progress. Offers eject, pause all, import, settings and opening the window. Works with the window closed. |
| SCR-13 | Notifications | One per operation for finished, failed and interrupted, not one per file. Uses in-app banners when permission is refused. |
| SCR-14 | Settings | Language, appearance, import destination, hidden files, conflict default, open on connect and folder access. There is no Wi-Fi row until Wi-Fi exists. |

### Keyboard shortcuts in the Mac app

| Action | Shortcut |
|---|---|
| Quick Look | Space or F3 |
| Copy to other pane | F5 |
| Move to other pane | F6 |
| New folder | F7 or ⇧⌘N |
| Delete | F8 or ⌘⌫ |
| Rename | Return |
| Switch pane | Tab |
| Search | ⌘F |
| Settings | ⌘, |
| Back, Forward | ⌘[ and ⌘] |
| Enclosing folder | ⌘↑ |
| Open | ⌘↓ or ⌘O |
| List, icons | ⌘1 and ⌘2 |
| Two panes | ⇧⌘D |
| Hidden files | ⇧⌘. |
| Inspector | ⌘I |
| Import | ⇧⌘I |
| Eject | ⌘E |

Mac keyboards usually need the Fn key for F3 to F8, so every function-key action
also needs a menu command or button. Tab must not trap keyboard users: Shift-Tab
leaves the file list.

## Transfers and data safety

### Transfer states

| State | Meaning | What happens next |
|---|---|---|
| Queued | Waiting for its turn | Starts when the device is free |
| Running | Bytes are moving | Verifying, paused, interrupted, locked, failed or canceled |
| Verifying | Checking the copy. The original of a move is deleted only after this | Done or failed |
| Paused | Stopped by the user | Continues only when the user resumes |
| Interrupted | Device unplugged | Queued again after reconnecting |
| Locked | Device locked | Queued again after unlocking |
| Not shared | The phone shares less than this needs, for example only photos | Queued again once all files are shared, or over the cable |
| Failed | An error occurred | Retry. Other files continue |
| Done, canceled | Finished | Can be cleared from the list |

### Rules that protect files (TRF)

| ID | Requirement |
|---|---|
| TRF-1 | Copy to a temporary name first. The final name appears only when the file is complete. |
| TRF-2 | Verify every copy: no transfer error, and the size matches the original. MTP has no standard checksum to rely on, so a stronger check means reading the file back. |
| TRF-3 | Move means copy, verify, then delete the original. If anything fails, the original stays. |
| TRF-4 | Replace keeps the old file until the new one is verified. If the phone can't rename or swap files safely, keep both and tell the user. |
| TRF-5 | Deleting the original after a move or an import from the phone follows the same rule as TRF-3, for each file separately. |
| TRF-6 | Before resuming, check that the original still has the same size and date. If it changed, start that file again. |
| TRF-7 | From Mac to phone, assume that an interrupted file restarts, and say so in the interface. Remove the incomplete file from the phone. (Assumption, to be measured on hardware.) |
| TRF-8 | Check free space before starting, on both the Mac and the phone, including what is already queued. Also handle a disk that fills up during the copy. |
| TRF-9 | Keep the Mac awake while transfers run. Quitting during a transfer asks first. Unfinished transfers are saved. The Mac app continues them the next time it opens and the phone is connected, except paused ones. The terminal app asks first (TUI-7). |
| TRF-10 | Folders keep their structure. One failed file doesn't stop the folder, and the summary says how many failed. |
| TRF-11 | Keep the original modification date when copying to the Mac. In the other direction, some phones keep it only if the file is sent in one piece, which blocks other requests until it ends. Use the library's default, which keeps the date where it can. |
| TRF-12 | Copying a folder into itself is refused. |
| TRF-13 | Mark files that arrive on the Mac as coming from outside, so that macOS checks programs before they are opened. |

## Smart Import (IMP)

| ID | Requirement |
|---|---|
| IMP-1 | Find photos and videos in the camera folder, and show the count and size before starting. |
| IMP-2 | Remember each imported file, not only the date of the last import. Suggested record: device ID, path, size and modification date. |
| IMP-3 | A file is remembered only after it has been verified. Failed or canceled files are offered again next time, even if newer ones succeeded. |
| IMP-4 | Optional: one folder per day, and deleting from the phone after import. Deleting is off every time the dialog opens and shows a warning. |
| IMP-5 | Two different photos with the same name are both kept. |
| IMP-6 | A photo and its related files, such as RAW versions, are imported together where they can be matched by name. |

Key test: import ten photos and make number five fail. The next import must offer
exactly that photo.

## Previews (PRE)

Show the cheapest useful preview first, then replace it with a better one:

1. Use a cached preview.
2. Ask the phone for its thumbnail (`thumbnail()` in `mtp-rs`).
3. Read only the start of the file, for example for the thumbnail inside a photo.
4. Download the file to the cache and use macOS previews. This happens by itself
   only for small files. Larger videos stream, and other large files show
   "Load preview".

| ID | Requirement |
|---|---|
| PRE-1 | Changing the selection cancels the old request. Holding an arrow key through 300 photos doesn't start 300 downloads. |
| PRE-2 | Previews don't noticeably slow transfers. They run in the pauses between download windows (hardware test 6). While a file is being sent to the phone in one piece, previews wait and say so. |
| PRE-3 | Every preview has a loading, ready, unavailable and failed state. A failed preview never blocks copying. |
| PRE-4 | The cache lives in the app's cache folder, has a size limit and can be cleared. |
| PRE-5 | Preview files are never uploaded or logged. |

### Preview starting values

Every value here is an assumption, to be measured on hardware and then tuned.

| Setting | Start with |
|---|---|
| Wait after a selection change | 150 ms |
| Automatic download limit | 25 MB on USB 2, 100 MB on USB 3 |
| Bytes read from the start of a photo | 64 to 256 KB |
| Pause interval during downloads | About 2 seconds, the `mtp-rs` default. Try 0.5 seconds while a video plays |
| Thumbnail cache, preview cache | 200 MB and 2 GB |

## Playing videos from the phone (STR)

`mtp-rs` can read any part of a file, including past 4 GB, and can let other
requests in during a copy. The Mac app adds a loader that answers the video
player's requests with reads from the phone (`AVAssetResourceLoaderDelegate`),
and a cache for the parts already read.

| ID | Requirement |
|---|---|
| STR-1 | A supported video plays in the inspector, and with Space in Freight Commander's own player window, without copying the whole file first. The macOS Quick Look panel needs a local file, so it can't be used here. |
| STR-2 | Jumping ahead works, and jumping back uses the cached parts. |
| STR-3 | During a copy, playback goes first at the next pause. The copy slows down but never fails because of it. If playback has to wait, show "Buffering". |
| STR-4 | Unplugging or locking the phone stops playback with a message and keeps the position. |
| STR-5 | Formats macOS can't play, and phones without partial reads, show "Copy to Mac". |
| STR-6 | Videos never start by themselves. Closing the preview stops reading from the phone. |
| STR-7 | The time bar shows which part is already loaded. Opening the larger player keeps the position, and closing it returns to the same position, paused. The time bar runs left to right in every language. |

If streaming does not pass hardware test 10, version 1.0 offers "Load preview"
and streaming moves to 1.1.

## Design values

Use standard macOS controls, materials and system colours first. The values below
are for custom parts.

| Use | Light | Dark | In the Mac app |
|---|---|---|---|
| Accent, selection | `#0060d9` | `#0a62d6` | The user's system accent colour |
| Main text | `#1d1d1f` | `#f2f2f4` | Label colour |
| Secondary text | `#55555a` | `#b9b9bf` | Secondary label colour |
| File list | `#ffffff` | `#1e1e20` | Standard list background |
| Sidebar | `#ebebef` | `#262629` | Standard sidebar material |
| Error | `#c0261c` | `#d8382e` | System red, plus an icon or text |
| Warning | `#8a5300` | `#f0b356` | System orange, plus an icon or text |
| Success | `#1d7a39` | `#5ccf86` | System green, plus an icon or text |

- Type: the system font. File rows 13 pt, headings 17 and 22 pt.
- Spacing: 4, 8, 12, 16, 20, 24, 32 and 40 pt. List rows are 28 pt high, and the
  sidebar starts at 232 pt wide.
- Motion: 150 to 220 ms, and none when Reduce Motion is on.
- App icon: the files in `design/icon/`.

## Languages (LOC)

Launch languages for the Mac app: English, German, Spanish, French, Japanese,
Simplified Chinese, Brazilian Portuguese and Arabic. A native speaker reviews
every translation before release.

The Android app begins with English, German, Spanish, Japanese and Arabic. Its texts are in
`android/app/src/main/res/values*/strings.xml`. A line at the top of each file says if no native
speaker has read it yet. `android/check-translations.py` fails in CI if a text is missing, has
other variables or plural forms, or would run in the wrong direction in Arabic.

| ID | Requirement |
|---|---|
| LOC-1 | Interface text lives in an Xcode String Catalog, starting from `design/i18n.js`. Keep the plural forms. Don't build sentences from fragments. |
| LOC-2 | Every launch language is complete and reviewed by a native speaker. |
| LOC-3 | Sizes, dates and numbers use the system formatters. |
| LOC-4 | Arabic mirrors the layout, also if only the app is set to it. File names, paths and shortcuts still read correctly. |
| LOC-5 | Layouts allow for text about 40% longer than English. |

## Accessibility (A11Y)

| ID | Requirement |
|---|---|
| A11Y-1 | Everything works with the keyboard and VoiceOver, including the panes, queue and menu bar item. Drag and drop always has an alternative. |
| A11Y-2 | VoiceOver announces connection changes, finished transfers and failures, but not every progress step. |
| A11Y-3 | Status is never shown by colour alone. Support Increase Contrast, Reduce Motion and Reduce Transparency. |

## Terminal app

One program with two uses. Typing `freight` opens a full-screen, two-pane
interface. Typing `freight` with a command does one job and exits, which suits
scripts. Both use the shared core, so the ARC, CON, TRF and IMP rules apply here
too. The prototype is `design/tui.html`. The terminal app has no previews or
video.

### Full-screen interface (TUI)

| ID | Requirement |
|---|---|
| TUI-1 | Two panes, a transfer strip, a message line and a key bar. It works at 80×24 by dropping the date column and shortening the key bar. Below that, it asks for a larger window. Resizing never stops a transfer. |
| TUI-2 | Every function key also has a letter, because Mac keyboards usually need Fn and some terminals use F-keys themselves. |
| TUI-3 | A phone that is missing, locked or held by another app shows the reason and the next step inside its pane. The other pane keeps working, and the pane returns to the same folder afterwards. |
| TUI-4 | When macOS holds the phone, `x` tries to release it. The terminal app isn't sandboxed, so this should match "Fix Connection" in the Homebrew Mac app. (Assumption, to be measured on hardware.) |
| TUI-5 | Only one app can use a phone at a time. If Freight Commander for Mac has it, say so and offer to try again. Never take the phone from a running transfer. The Mac app shows the matching message when the terminal app has the phone, and interrupted transfers wait until it is free. (Assumption, to be measured on hardware.) |
| TUI-6 | The transfers view lists every item with its state and the reason for any failure. It can retry or cancel one item, pause everything and clear finished items. |
| TUI-7 | Quitting during a transfer asks first. Unfinished transfers are saved and offered next time, but don't start by themselves. |
| TUI-8 | Follow the terminal's own colours and background where possible, and respect `NO_COLOR`. Every state also has a symbol or word. |
| TUI-9 | Always restore the terminal on exit, including after a crash or Control-C. |
| TUI-10 | Show control characters in file names as visible symbols. Otherwise a file name from the phone could send commands to the terminal. The same applies to command output. |
| TUI-11 | Measure text by display width, so that Japanese names and emoji keep the columns straight. |
| TUI-12 | Deleting on the Mac moves items to the Trash. Deleting on the phone says it can't be undone. Esc stops it, as in SCR-7. |
| TUI-13 | The terminal app and the Homebrew Mac app share one import history, so a photo isn't offered twice. The files are locked against concurrent use, and both apps accept a history written by a slightly newer version. The sandboxed App Store version keeps its own history. The help says so. |
| TUI-14 | Transfer queues are separate. Each app resumes only what it started. |
| TUI-15 | Ship one signed and notarised program for Apple silicon and Intel, with shell completions and a manual page. A notarisation ticket can't be attached to a plain command-line program, so test a first run on a clean Mac. |
| TUI-16 | The first time it reads Desktop, Documents or Downloads, macOS may ask for access on behalf of the terminal app being used. If access is refused, explain where to change it in System Settings. |
| TUI-17 | English at launch. Keep all text in one place so it can be translated later. Right-to-left text is unreliable in many terminals, so Arabic needs its own check first. |
| TUI-18 | Full-screen terminal apps work poorly with VoiceOver. The script commands, with plain line-by-line output, are the accessible alternative. The help says so. |

### Terminal keys

| Action | Key |
|---|---|
| Copy to other pane | `c` or F5 |
| Move to other pane | `m` or F6 |
| New folder | `n` or F7 |
| Delete | Shift-D or F8 |
| Rename | `r` or F2 |
| Info | `v` or F3 |
| Switch pane | Tab |
| Help | `?` or F1 |
| Mark, mark all | Space, `*` |
| Filter this folder | `/` |
| Import photos | `i` |
| Transfers | `t` |
| Pause or resume all | `p` |
| Devices | `d` |
| Hidden files | `h` |
| Quit | `q` or F10 |

### Commands for scripts (CLI)

| Command | Does |
|---|---|
| `freight devices` | Lists phones with a short ID, status, storages and free space |
| `freight ls "Pixel 9 Pro:/Download"` | Lists a folder |
| `freight pull <phone path> <Mac folder>` | Copies to the Mac |
| `freight push <Mac files> <phone path>` | Copies to the phone |
| `freight import --to <Mac folder>` | Copies photos and videos that haven't been imported yet. `--by-day` makes one folder per day |

| ID | Requirement |
|---|---|
| CLI-1 | A phone path is the device name or ID, a colon and the path. Add the storage when it isn't the internal one, as in `"b81c/SD card:/Movies"`. If two phones share a name, stop and ask for the ID. |
| CLI-2 | An existing file is skipped by default. `--on-conflict` accepts `skip`, `replace` or `keep-both`. Replacing follows TRF-4. |
| CLI-3 | Version 1.0 has no command that deletes, moves or renames, and `import` never deletes from the phone. A mistake in a script shouldn't cost anyone their photos. |
| CLI-4 | `--json` prints one JSON object per line. Its field names are a public promise: document them, and only add to them within 1.x. Error and status names stay in English. |
| CLI-5 | Results go to standard output. Progress and errors go to the error output. Progress bars appear only in a real terminal. |
| CLI-6 | Commands never wait for an answer. `--wait` waits for a phone to be connected or unlocked, and `--dry-run` shows what would be copied. |
| CLI-7 | Control-C finishes safely: the incomplete file is removed or kept for resuming, and the original is never touched. The exit code is then 130. |

### Exit codes

| Code | Meaning |
|---|---|
| 0 | Everything worked, including skipped files |
| 1 | Some files failed |
| 2 | Wrong command or option |
| 3 | No phone found |
| 4 | Phone locked or not ready |
| 5 | Phone in use by another app |
| 130 | Stopped with Control-C (CLI-7) |

## Open source (OSS)

| ID | Requirement |
|---|---|
| OSS-1 | The repository holds all source code, lock files and workflows, the prototypes, icon and interface text, and public documentation including these requirements and the architecture. Signing certificates and keys are never committed. |
| OSS-2 | Ignoring a file doesn't remove it from earlier commits. If a secret is ever committed, revoke it and remove it from the history. |
| OSS-3 | Secret scanning is on. Anyone can build and run the app without Apple keys or a paid account. |
| OSS-4 | The licence covers the code, not the name or icon. The `README` says that forks need their own. |
| OSS-5 | Accept only dependencies whose licences allow App Store distribution, and check this automatically. |
| OSS-6 | Ask for device reports through an issue form: model, Android version, cable and what happened. |
| OSS-7 | Commit with an email address that is fine to publish, such as GitHub's `noreply` address. Every commit shows it. |
| OSS-8 | The licence is MPL-2.0. Every `Cargo.toml` declares it, and each source file starts with the short MPL notice. `CONTRIBUTING` states that contributions come in under the same licence. |

## Builds (CI)

Three workflows are planned. One version tag builds all three downloads from the
same commit.

| File | Runs on | Does |
|---|---|---|
| `ci.yml` | Every pull request and push to `main` | Rust formatting, lints and tests with the virtual phone; unsigned Mac build and tests; terminal app build and tests; licence and security checks; missing translations |
| `release.yml` | A version tag | Builds for Apple silicon and Intel, then publishes all three downloads |
| `pages.yml` | Changes in `site/`, and each release | Builds and publishes the website |

A release runs the checks, waits for approval, and then:

- **Homebrew version:** sign, notarise, package a DMG, publish a GitHub Release,
  update the tap.
- **Terminal app:** sign, notarise, archive, publish a GitHub Release, update the
  tap.
- **App Store version:** sign and upload. Submitting for review is done by hand.

`release.yml` needs these secrets:

| Secret | Used for |
|---|---|
| Developer ID Application certificate and password | Signing the Homebrew version and the terminal app |
| Mac App Store certificates (app and installer), password and provisioning profile | Signing the App Store version |
| App Store Connect API key, key ID and issuer ID | Notarising and uploading |
| Token that can only write to the tap repository | Updating the Homebrew tap |

| ID | Requirement |
|---|---|
| CI-1 | Signing and notarising need a paid Apple Developer Program membership. The project owner creates the certificates and keys and adds them to GitHub. They are never sent by chat or email. |
| CI-2 | Store the secrets in a protected `release` environment that needs a person's approval. Limit it to version tags. |
| CI-3 | Never run code from a pull request with access to secrets. Don't use `pull_request_target` to build contributions. |
| CI-4 | Pin third-party actions to a full commit, and give each job only the permissions it needs. |
| CI-5 | Pin the macOS and Xcode versions. Don't rely on `macos-latest`. |
| CI-6 | Update the tap only after notarisation succeeds and the download is live. A failed release can be run again safely. |
| CI-7 | GitHub can't test with a real phone. Approving a release confirms that the hardware checklist was done for that version. |

## Website (WEB)

| ID | Requirement |
|---|---|
| WEB-1 | A static site in `site/` with the pitch, screenshots, the App Store link, both Homebrew commands, a direct download, help for connection problems and a link to the source. |
| WEB-2 | It hosts the privacy policy and support page that the App Store listing needs, so it must be live before the first submission. |
| WEB-3 | No trackers, matching the promise in the app. The version number comes from the latest release. What the site says about a new version is published together with that version. |
| WEB-4 | On GitHub's free plan, Pages works only for public repositories, so the repository is public before the website goes live, unless the site has its own public repository. |
| WEB-5 | The default address is `https://vlatkod.github.io/freight-commander/`, so links and images must work from a subfolder. A custom domain, if any, is set up before the App Store submission, because the listing links to it. |

## Releases (REL)

| Channel | Needs | Install |
|---|---|---|
| Mac App Store | App Sandbox, USB access (`com.apple.security.device.usb`), access to folders the user chooses, a privacy policy, a localised listing and screenshots. No other permission without a reason, since Apple rejects unneeded ones | App Store |
| Homebrew cask | A signed and notarised download, from the project's own tap | `brew install --cask vlatkod/tap/freight-commander` |
| Homebrew formula | The terminal app, `freight-cli`, a signed and notarised build from the GitHub Release | `brew install vlatkod/tap/freight-cli` |

`brew install vlatkod/tap/freight-commander vlatkod/tap/freight-cli` installs both. The cask doesn't depend
on the formula: Homebrew only trusts what is named in the command, so with a dependency,
installing the cask alone would fail.

The release workflow keeps the tap, `vlatkod/homebrew-tap`, up to date. The App
Store version isn't available yet.

| ID | Requirement |
|---|---|
| REL-1 | Both Mac app versions use the same code. Any difference, such as "Fix Connection", is a build setting and is documented for users. |
| REL-2 | No analytics in version 1.0. "Export Diagnostics" lets users send device model, Android version, app version and error codes. It leaves out file names and serial numbers. |
| REL-3 | The About window lists the licences of all dependencies and links to the source code. |
| REL-4 | App Review won't necessarily have an Android phone, so prepare a demo video and review notes. |

## Version 1.1 (planned)

Everything from here to the [hardware tests](#hardware-tests) is planned for version 1.1.
None of it is in a release yet. The rules above keep applying, also over Wi-Fi.

Version 1.1 adds:

- a connection over Wi-Fi, next to the cable
- a free, open source app for Android 11 and later, which is also a file manager of its own
- a view that shows what fills a phone, over the cable and over Wi-Fi

Not in 1.1: transfers over the internet, connections without a common network,
automatic imports, iPhone and Windows. There is no account and no server, and nothing is
tracked.

"First value" marks a number that will probably change once it was tried on real phones.
The prototypes are `design/android.html`, `design/mac-wifi.html` and `design/tui-wifi.html`.

### Wi-Fi in the core (WIFI)

| ID | Requirement |
|---|---|
| WIFI-1 | Wi-Fi is another implementation of the transport interface. The queue, the rules for equal names and the checks above it stay the same (ARC-4). |
| WIFI-2 | A phone that is connected by cable and over Wi-Fi is listed once, and the cable is used while it is plugged in. This needs a safe match, see SAME-8. |
| WIFI-3 | A running copy keeps its connection. If the cable is unplugged, waiting files may continue over Wi-Fi. A file that was copied in part resumes only after the check in TRF-6, in both directions. That a copy to the phone starts again (TRF-7) applies to the cable only. |
| WIFI-4 | The message format has a version number. If the other side is newer, the app says which side needs an update. |
| WIFI-5 | The phone answers requests and decides nothing about copies. Every message has a largest size, on both sides. |
| WIFI-6 | Names and paths from the other side are untrusted, on both sides. The phone never leaves the folders it shares, also not through links. |
| WIFI-7 | Start with one request at a time, as over USB (ARC-7). Then measure whether several at once are faster. |

### Android app (AND)

| ID | Requirement |
|---|---|
| AND-1 | The app starts with a welcome and then asks for access to files. The main choice opens Android's setting for all files. "Only photos" asks Android's usual question. |
| AND-2 | Ask for the camera, the local network and notifications only when each is needed, never at the start. |
| AND-3 | Every refusal has a way on: typing the address instead of using the camera, and a page that explains what is missing for the network or the files. |
| AND-4 | Without any access the app still opens and shows how to change that. |
| AND-5 | The private folders of other apps (`Android/data`) stay closed. The app says so instead of showing them as empty. |
| AND-6 | The Macs tab lists the known Macs as nearby or not found. One tap connects. Only the person on the phone starts a connection. |
| AND-7 | The connection screen shows the state, progress, speed, current file, what the Mac can see, and Disconnect. Disconnecting during a copy asks first. |
| AND-8 | While connected, a permanent notification shows the progress and has a Stop button. The service has the type for connected devices, because Android stops the one for data transfers after 6 hours a day. |
| AND-9 | During a copy on battery, suggest a charger. (Assumption, to be measured on hardware.) |
| AND-10 | A button in the quick settings connects to the last Mac, or disconnects. If access to files or a known Mac is missing, it opens that step. |
| AND-11 | Removing a Mac deletes its key at once. |

### Look of the Android app (LOOK)

`design/android.html` is the prototype. Where a size differs from the library, the library wins.

| ID | Requirement |
|---|---|
| LOOK-1 | The app uses Google's current style, Material 3 Expressive, with the components and sizes of Compose Material 3. |
| LOOK-2 | Colours have roles and never fixed values. Blue is the main colour. Orange marks progress and the cord between phone and Mac. Pages have the colour of a surface container, and grouped cards the bright surface. |
| LOOK-3 | "Use wallpaper colours" is off at first. Turned on, the app takes Android's dynamic colours. Android 11 has none, so the switch isn't there. |
| LOOK-4 | The typeface is the one of the phone. The names of the tabs for Macs and settings are large and move into the bar on scrolling. The first page of the files begins with the search instead. |
| LOOK-5 | Lists are grouped: a small gap between the rows, and round at both ends. A selected row is rounder and has another colour. |
| LOOK-6 | Folders that hold only photos and videos open as a grid of three columns, or five in wide windows. The person can switch to the list, and that choice then counts for all such folders. "Select" starts a selection without a long press. FIL-2 to FIL-4 apply to the grid too. |
| LOOK-7 | Selecting shows a floating toolbar. The menu of a file comes up from the bottom. Both end above the area for Android's gestures. |
| LOOK-8 | Content runs behind the bars of the system. The last item can always be scrolled clear of them. |
| LOOK-9 | Motion uses the springs of the library. Pages slide in the direction of travel, and from Android 14 on, the gesture for going back shows where it leads. With animations turned off in Android, nothing moves. |
| LOOK-10 | What can be tapped is at least 48 dp high and wide. Text can be read at 200 % size, and rows grow with it. The contrast is right with the colours of the wallpaper too. |

### Wide windows and folds (WIDE)

The layout follows the size of the window and the fold, never the kind of device. A tablet with two
apps side by side can show the layout for phones.

| Window | Navigation | Files | Macs and settings |
|---|---|---|---|
| Under 600 dp | Bar at the bottom | One page | One page |
| 600 to 839 dp | Rail at the side | One page, photos in five columns | One page, at most 600 dp wide |
| 600 to 839 dp with a vertical fold | Rail | Places left of the fold, the folder right of it | List left of the fold, content right of it |
| 840 to 1199 dp | Rail | Places and folder | List and content |
| From 1200 dp | Rail | Places, folder, and details of the selected file | List and content, which is at most 600 dp wide |
| Under 480 dp high | Bar at the bottom | As for the width | As for the width |

| ID | Requirement |
|---|---|
| WIDE-1 | Folding, turning and resizing keep the open folder, the selection, the text being typed, the place in the list and a running copy. |
| WIDE-2 | Side by side, the files start with the internal storage open. Back goes up one folder and never closes an area. |
| WIDE-3 | In the widest layout, one tap on a file selects it and shows its details, and "Open" opens it. Elsewhere one tap opens it. During a selection, the details show the total size, unless a folder is selected: how much is in it would take long to find out. |
| WIDE-4 | No button or text lies across a fold. Areas meet there, and dialogs stay in one half. |
| WIDE-5 | Half-folded and standing, what the person watches is above the fold, and what they tap is below it, with the navigation at the bottom. The actions for selected files stay with the open folder. |
| WIDE-6 | In wide windows, the menu of a file opens beside the file. Dialogs are at most 400 dp wide. |
| WIDE-7 | The app locks neither the orientation nor the size of its window. |
| WIDE-8 | On tablets, texts say "tablet" instead of "phone". Foldables are phones. |
| WIDE-9 | Keyboard: arrows move through the files, Enter opens, Space selects, Ctrl+A selects everything, Ctrl+C, Ctrl+X and Ctrl+V copy, cut and paste, Delete asks before it deletes, F2 renames, Ctrl+F searches, and Esc goes back. Tab reaches every control. |
| WIDE-10 | Mouse: controls react when it is above them, the wheel scrolls, a right click opens the menu of a file, and Ctrl and Shift extend a selection. |
| WIDE-11 | Files that are dragged onto a folder or a storage are moved on the same storage, and copied to another one. They can also be dragged to and from other apps. |

### Files on the phone (FIL)

The Android app has to be a good file manager without a Mac too.

| ID | Requirement |
|---|---|
| FIL-1 | The files are the first tab. It lists the storages with their free space, then shortcuts to Camera, Downloads, Screenshots, Documents and Music. |
| FIL-2 | A folder shows its names at once. Thumbnails and the number of items follow, only for the rows on the screen. Fast scrolling asks for no thumbnails. |
| FIL-3 | Every row has the same height, so nothing jumps when details arrive. Only visible rows exist, also with 10,000 files. |
| FIL-4 | On slow storage the first rows appear as soon as they are known, with a thin progress line. A folder that was open before appears at once. |
| FIL-5 | Sort by name, except in the folders of the camera and of pictures, which start with the newest. The user's choice wins everywhere. Folders come first. |
| FIL-6 | A long press selects, and so does "Select" above the files and in the menu of the row. Then: rename one item, move, copy or delete. |
| FIL-7 | To move or copy, pick up the items, open the target folder, and tap "Move here" or "Copy here". The bar stays until it is used or cancelled. |
| FIL-8 | Copies check the free space first. A name that is taken gets a number, and nothing is replaced. TRF-1, TRF-2, TRF-3 and TRF-12 apply on the phone too. |
| FIL-9 | Deleting asks first and says that it is final. |
| FIL-10 | Search covers the open folder and everything below it, and shows where each result is. |
| FIL-11 | If the SD card is taken out, the app returns to the first page, stops the copies on that card and says what happened. |
| FIL-12 | While a Mac is connected, a slim bar above the tabs shows the state and the progress. Tapping it opens the connection screen. |

### Settings of the Android app (SET)

| ID | Requirement |
|---|---|
| SET-1 | The settings are the third tab, next to the files and the Macs. On phones they are one page without further levels, and it keeps its place when the person visits another tab. Every row shows how it is now, and a change counts at once. |
| SET-2 | In this order: this phone, files, remembered Macs, permissions, appearance, help and about. |
| SET-3 | "Name on your Macs" starts as the phone's own name and has 1 to 30 characters. Macs show it while pairing and in their lists. A connected Mac shows a new name at once, the others when they connect again. A phone is never recognised by its name. |
| SET-4 | "Show hidden files" is off at first. It is only for the files and the numbers of items in this app, and changes nothing for Macs. Without access to all files it can't be used, and says why. |
| SET-5 | Each permission says that it is allowed, when Android will ask for it, or what doesn't work without it. A tap asks if Android still allows that, and otherwise opens Android's settings. The page looks again whenever the app comes to the front. |
| SET-6 | The local network has a row only where Android asks for it. (Android does so only for apps that are made for Android 17 or later. This one is made for Android 16, so the row comes [with that change](https://github.com/vlatkod/freight-commander/issues/194).) |
| SET-7 | If the person takes the local network away, the connection ends. Copies wait, and nothing that is only half there counts as copied. (Together with SET-6.) |
| SET-8 | Help, reporting a problem, the privacy policy and the source code open in the browser. The app attaches and sends nothing. The licences are in the app and need no network. |
| SET-9 | Language and theme are those of the phone until they are changed, and the colours are those of the app (LOOK-3). From Android 13 on, the language is the same setting as in Android's own settings. |
| SET-10 | Not offered: connecting by itself, turning off the encryption, and turning off the check after a copy. |

### Pairing (PAIR)

A phone is paired once with each app, so the Mac app and the terminal app are paired
separately:

1. The Mac shows a code, and the phone scans it.
2. The phone connects, encrypted, and compares the Mac's fingerprint with the code. It asks
   whether this Mac may have access, and only then sends the key from the code.
3. The Mac checks the key. Both screens show the same six digits, and the Mac asks whether this
   phone may connect.
4. After both have agreed, both store the full fingerprint of the other.

The code holds a prefix, so that the app knows its own codes, a version number, the port,
one or two IPv4 addresses, the key for one use, and half of the Mac's fingerprint. It holds
no names. It has to stay small enough for a terminal with 80 × 24 characters.

| ID | Requirement |
|---|---|
| PAIR-1 | The key works once, for two minutes, and only while the code is on the screen. The Mac enforces this, because the phone's clock can be wrong. |
| PAIR-2 | The code is black on white in every theme, with a border of four squares. In a terminal that is too small for it, show the address instead. |
| PAIR-3 | Without a camera, the user types the Mac's address. The six digits are then the only proof, so both sides ask whether they are equal. Use a published method that makes the digits safe against somebody in the middle, never one of our own. |
| PAIR-4 | A phone finds a known Mac with Bonjour, then tries its last address, then offers to scan a new code. |
| PAIR-5 | A connection that was lost comes back by itself while the app on the phone is open. The copies wait. |
| PAIR-6 | A network that keeps devices apart gets a message of its own within 10 seconds, and the cable is the first suggestion. |
| PAIR-7 | A paired phone that is away stays in the list, which says how to connect it. |

### Security of the connection (SEC)

| ID | Requirement |
|---|---|
| SEC-1 | Every connection uses TLS 1.3, and both sides check the fingerprint they stored. |
| SEC-2 | Private keys stay on their device: in the Keychain on the Mac, in the Keystore on Android, and for the terminal app in a file that only this user can read. |
| SEC-3 | A device that isn't paired learns only a random ID from what is announced in the network, and no name or model of the phone or the person. |
| SEC-4 | Either side can remove the other, which ends the connection at once. |
| SEC-5 | Failed attempts, message sizes and open connections have limits. The code that reads messages is tested with random input. |
| SEC-6 | Somebody independent reviews pairing and the connection before the release. |

[connection-security.md](connection-security.md) has the threats, and how each is met.

### When the phone shares only photos (SHR)

The choice is made on the phone and applies to Wi-Fi only. Over the cable, Android itself
shares the files, so the Mac sees everything.

| ID | Requirement |
|---|---|
| SHR-1 | The Mac can view, copy and import photos and videos. It can't move, rename or delete anything, create folders or copy to the phone. The phone enforces this, not only the Mac. |
| SHR-2 | The Mac app says so in a strip above the files and in the sidebar, and dims what can't work. "Show All Files…" explains the steps on the phone. |
| SHR-3 | Folders show only photos and videos. Copying a folder leaves out the other files, and says that there may be some: Android doesn't tell the app whether there are. |
| SHR-4 | The import doesn't offer "Delete from device after import". |
| SHR-5 | If the phone changes to photos only during a copy, the files that aren't allowed any more wait. They continue once all files are shared again or the cable is plugged in. |
| SHR-6 | Android 14 and later can share a selection of photos. Say then that it is a selection. |

### The same phone over cable and Wi-Fi (SAME)

Over the cable, a phone is recognised by its serial number. An Android app can't read that
number. So over Wi-Fi the same phone looks like a new one, and all its photos would be
offered again. Only its owner can say that it is the same phone.

| ID | Requirement |
|---|---|
| SAME-1 | Ask at the first import over Wi-Fi, and only if the history has a phone of the same model that was imported over the cable. A phone that only says "Android" there, such as `SAMSUNG_Android`, can be any model. Never ask while pairing. |
| SAME-2 | "Same Phone" links the two histories, and "Different Phone" keeps them apart. The question doesn't come back after either. |
| SAME-3 | "Not Sure" links nothing and goes on with the import. The question comes back next time. |
| SAME-4 | Until the histories are linked, the import says that it only knows what was imported over Wi-Fi, so photos from the cable can be in the list. |
| SAME-5 | The answer can be changed later, in the settings of the Mac app and in the terminal app. |
| SAME-6 | Link the histories, never merge them. The link is a line of its own in the history, so it can be taken back without losing anything. Version 1.0 skips lines it doesn't know, and a test confirms that. |
| SAME-7 | If several phones of that model are known, list them with the date of their last import. |
| SAME-8 | The link also decides whether cable and Wi-Fi are shown as one phone (WIFI-2). Without an answer, there are two entries. |
| SAME-9 | Installing the Android app again gives it a new ID, so the question comes back. |

Cable and Wi-Fi can report the same photo differently. Once two histories are linked:

- The path and the size have to be equal.
- Many phones report local time over the cable, without a time zone. Over Wi-Fi the exact time
  is known, so first convert it with the time zone of the phone. If the dates still differ,
  accept whole quarter hours up to 14 hours, and 2 seconds on SD cards (first value).
- Of the storage, compare only whether it is internal or a card.
- If in doubt, offer the photo. A second copy is a nuisance, but a photo that is wrongly
  taken for imported can be lost.

### Storage view (STO)

| ID | Requirement |
|---|---|
| STO-1 | A bar shows photos, videos, music, documents, archives and installers, other files, and free space. |
| STO-2 | "Apps and system" is the used space without the files that Freight Commander can see. The text says that it can't look into that part. |
| STO-3 | Sizes appear while the phone is read, and what isn't read yet is hatched. Reading can be stopped and continued, and it gives way to copies. |
| STO-4 | Filters: large files (100 MB, 500 MB, 1 GB), files that didn't change for over a year, Downloads, and Screenshots. Clicking a type shows only that type. |
| STO-5 | The files are sorted by size. They can be shown in their folder, copied to the Mac, or deleted with the usual question. |
| STO-6 | Below 5% free space (first value), the Mac app shows a hint that opens the large files. It can be hidden. |
| STO-7 | If the phone shares only photos, everything else is counted together, and nothing can be deleted. |
| STO-8 | Never rely on colour alone. Every type has a label, and a character of its own in the terminal. |

In the Mac app the view is in the View menu, with ⌘3, and a click on the storage bar opens it.

### Additions to the terminal app

Every screen still has to fit into 80 × 24 characters and work without colours. Names of
commands, fields and exit codes can't change any more once they are released.

| Where | What | Does |
|---|---|---|
| Full screen | `w` | Phones over Wi-Fi: add, remove, and change the answer about the same phone |
| Full screen | `s` | Storage view |
| Full screen | `a` | How to show all files, if the phone shares only photos |
| Command | `freight pair` | Shows the code and waits for a phone |
| Command | `freight import --same-phone yes` or `no` | Answers the question about the same phone and remembers it |
| JSON | `connection` | `usb` or `wifi`. More values may follow |
| JSON | `access` | `all` or `photos` |
| Exit code | 6 | Pairing wasn't completed |
| Exit code | 7 | The phone doesn't allow this |

`freight pair` is the exception to CLI-6: it waits for a phone and asks whether it may connect,
because only a person can decide that. Without a terminal it stops at once, with exit code 2.

`freight import` asks about the same phone only in a terminal. Without one it never waits: if
the question is open, it stops before anything is copied, with exit code 2, and names the
option.

[cli.md](cli.md) wins over the examples in the prototypes, whose JSON is partly older. The command
`freight storage` in the prototype is only an idea, and not planned for 1.1.

### Texts in 1.1

The Android app comes in English, German, Spanish, Japanese and Arabic, with the texts in
Android's own string resources. The Mac app keeps all its languages, so its new texts need
French, Portuguese (Brazil) and Simplified Chinese too. The prototypes have the texts in
`design/android-i18n.js` and `design/mac-wifi-i18n.js`. The rest of LOC, and A11Y, apply to
the Android app too. Whatever a long press does can also be reached another way. Changes of the state are
announced, not every percentage.

## Hardware tests

Run these with a small sandboxed Mac app and real phones, at least one Pixel and
one Samsung. Write down the device, Android version, cable and result for each
test. Run tests 1 to 3 first, because their results can change the architecture.

None of them has been run yet. [hardware-kit.md](hardware-kit.md) says how to run them, and
[hardware-tests.md](hardware-tests.md) has the results.

| # | Test | Passes when | If it fails |
|---|---|---|---|
| 1 | USB access from inside the App Sandbox with `mtp-rs` | The app lists folders and copies a file each way | Record the failing call and error. USB access in the sandboxed version needs another approach |
| 2 | Taking the phone back when macOS holds it (`ptpcamerad`, Photos, Image Capture). The `mtp-rs` documentation says sandboxed apps can't stop other processes | The App Store version recognises the problem and its steps work. The Homebrew version can fix it with one click, without a password | Use the same manual steps in both versions |
| 3 | Large files, both directions | A file over 4 GB arrives with the correct size and opens | Fix in `mtp-rs`, or evaluate another library |
| 4 | Resume from phone to Mac using partial reads | Unplug at about 50%, reconnect, continue, and the result matches the original | Restart that file and keep the rest of the queue |
| 5 | Resume from Mac to phone | Same as test 4 | Restart that file. This is the behaviour assumed for version 1.0 |
| 6 | Browsing and previews during a copy. `mtp-rs` pauses downloads about every two seconds to let other requests in | A thumbnail loads within about 2 seconds during a large copy, and speed drops by less than 10% (assumption, to be measured on hardware) | Shorten the pause interval, or hold previews until the file ends |
| 7 | Thumbnails from the phone for JPEG, HEIC, PNG and MP4 | Which formats and devices return one is recorded | Read the start of the file, or show an icon |
| 8 | Rename, move and delete on internal storage and SD card | The change is visible on the phone too | Turn the action off for that storage and explain why |
| 9 | Lock and unlock the phone during a transfer | Lock can be told apart from unplug | Use one combined "Unlock or reconnect" message |
| 10 | Playing a 4 GB video from the phone, including jumping ahead, alone and during a copy | Starts within about 3 seconds and plays without stalling when no copy runs (assumption, to be measured on hardware) | Ship "Load preview" in 1.0 and move streaming to 1.1 |
| 11 | Opening the phone from the terminal app while the Mac app is using it, and the reverse. Try the sandboxed and unsandboxed Mac app | The second app stops with a clear message and the first app's transfer isn't disturbed. Whether the second app can name the first is recorded | Say "in use by another app" without naming it |
