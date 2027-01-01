# Architecture

Freight Commander moves files between a Mac and Android devices over USB, using MTP (Media
Transfer Protocol). One Rust core does the device and transfer work. A native Mac
app and a terminal app sit on top of it.

This document describes the intended layout. Much of it is not built yet: the
tables below say which parts exist. The behaviour each part must have is in
[requirements.md](requirements.md).

## Repository layout

| Path | Contents | State |
|---|---|---|
| `Cargo.toml` | Rust workspace root | Exists |
| `core/` | Rust: devices, MTP, transfer queue, import history | Started. Finds devices, lists folders, creates, renames, moves and deletes items, and copies them in both directions, or says beforehand what a copy would do. Has the transfer queue. Loads previews and keeps them in a cache. Finds new photos, imports them and remembers them |
| `tui/` | Rust: command line and full-screen terminal app, builds the `freight` command | Started. The commands `devices`, `ls`, `pull`, `push`, `import` and `pair`, and a full-screen interface to browse and copy |
| `design/` | Prototypes of both apps, interface text and icon. `android.html`, `mac-wifi.html` and `tui-wifi.html` show [version 1.1](requirements.md#version-11-planned) | Exists |
| `site/` | Website, published by `.github/workflows/pages.yml` | Exists |
| `docs/` | Architecture, requirements, building, releasing | Started. No building guide yet |
| `ffi/` | UniFFI interface between the core and Swift, kept apart so the core stays free of UniFFI | Started. Devices, storages, folders, changes, the transfer queue, previews and imports. |
| `hardware-kit/` | Rust: runs the [hardware tests](hardware-kit.md) on real phones. For development only, never released | Exists. No results from real phones yet |
| `macos/` | Xcode project: SwiftUI and AppKit, linking the core | Started. Browses connected phones and chosen folders on the Mac in one or two panes, copies and moves between them, renames, deletes, imports new photos, shows previews and plays videos. Has a welcome and settings |
| `.github/` | Workflows, website link check, issue and pull request templates | In use. The release workflow has only built, and never released |
| `scripts/` | `check.sh` runs the checks of the workflows on a Mac. `release/` builds, signs and publishes [releases](releasing.md) | Exists. Signing and publishing were never tried for real |
| `messages/` | What Mac and phone say to each other over Wi-Fi, see [wifi-messages.md](wifi-messages.md) | In progress for 1.1, not used by the apps yet |
| `link/` | The encrypted connection over Wi-Fi, see [connection-security.md](connection-security.md) | In progress for 1.1, not used by the apps yet |
| `android/` | The Android app: Kotlin and Jetpack Compose, on top of the core | Started. Welcome, [access to files](#planned-for-version-11), [files](#the-files-in-the-android-app) and [Macs](#the-macs-in-the-android-app). `android/ffi/` is the Rust crate behind it |

Releases to Homebrew go through a separate tap repository,
`vlatkod/homebrew-tap` (planned).

## How the parts fit

```
  Mac app (SwiftUI, AppKit)          Terminal app (ratatui and commands)
             │                                      │
   UniFFI interface (ffi)                           │
             └──────────────────┬───────────────────┘
                            Rust core
                                │
                       transport interface
                                │
                     MTP over USB (mtp-rs)
```

### Planned for version 1.1

Wi-Fi becomes a second transport below the same queue. The Android app shares the Rust
code for files, copying, checks, messages and encryption. Kotlin does its interface and what
only Android can do. The USB part isn't in it.

```
  Mac app and terminal app                 Android app (Kotlin, Compose)
             │                                          │
         Rust core                               UniFFI interface
             │                                          │
    transport interface                      Rust: answers the requests,
       │            │                        and works with the phone's files
      MTP         Wi-Fi  ◄── TLS 1.3, both ──►          │
   over USB                sides known         shared parts of the core
```

**The phone's files:** on the phone, `PhoneFiles` copies and moves files between storages with
the same code that copies to a Mac folder, so files get their final name only when they are
complete. Below it, `Local` (in `local.rs`) is a transport like MTP, but for the phone's own
storages. The connection to the Mac uses it too.

- It opens the folders of a path one after another and never follows a link. So nothing outside
  the shared storage can be reached, even if a folder is replaced by a link at that moment.
- A card that was taken out is noticed by the number of its file system. Another card usually has
  another path too.
- A moved original is deleted only if its size and its dates are the same as when it was opened,
  as exactly as the storage keeps them, and never if it had been changed in the two seconds before. A folder is deleted
  only while it is empty, which the system checks in the same step.

**The phone's side of the connection:** `PhoneServer` (in `wifi/phone.rs`) answers the requests of
a paired Mac. It only takes a `Link`, which exists only after the Mac was recognised, and only
between `start` and `stop`, which the person on the phone decides.

- It asks the app before every request what is shared now. With less than all files, it changes
  nothing, and shows only folders, photos and videos. That doesn't depend on what Android hides.
- One thread per connection answers one request after the other. A second one says that the phone
  is still there while an answer takes longer.
- Small pictures are made on a thread of their own, one at a time and with at most 1024 pixels on
  the longer edge. The server waits a second for one, or 75 ms while a file is copied, and then
  lets the Mac ask again. So a large video keeps other requests waiting for a second at
  most, and during a copy for 75 ms.
- The files that a Mac has begun to send are written down in a private file of the app, with their
  number on the storage while they arrive, and with their size and dates afterwards. Only those
  can be continued, only by the same Mac, only until they are complete, and not after somebody
  has changed or replaced them. If Android ended the app in the middle, or a card was taken out,
  the last size and date are missing. Then a change within the file goes unnoticed, so the Mac
  compares what is there before it continues.
- Nothing is replaced on purpose, but Android's shared storage can't promise that in one step.
  So a copy reserves its final name with an empty file first, and if Android ends the app right
  then, that file stays. Renaming looks first, and a file that appears in the same moment can be
  lost.
- Changing only upper and lower case takes two steps, because Android otherwise reports success
  and does nothing.
- The shared storage can't note what an unfinished copy is. So copies start again there, and
  the next copy of the same file into the same folder removes what was left. If a whole folder was
  being copied, the next copy gets another name, and what was left stays in the first one.

- `Android/data` and `Android/obb` belong to other apps. Android closes them, but on some
  versions they look empty. So the core never opens them and says that they are closed. It also
  doesn't rename, move or delete them or `Android` itself, and gives their names to nothing else:
  under another name, what is in them would be open.

- `FileJob` (in `android/ffi/src/changes.rs`) does one thing to several items. It checks the space
  for all of them together before it writes anything, and a problem with one doesn't stop the
  others. In the app, `Worker` runs one job at a time. It belongs to the whole app, so turning the
  phone or closing the screen doesn't end it. If Android ends the app, the next start says so.
- Android's gallery notices by itself what is renamed, moved or deleted, but not copies that got
  their final name. So the app reports those to it.

`scripts/test-android-core.sh` runs the tests for this in an emulator, also in the shared
storage.

**The Mac's side of the connection:** `WifiPhones` (in `wifi/mac.rs`) is the second transport. The
app accepts connections and hands them over, and `DeviceManager::with_wifi` lists the paired phones
next to those with a cable. Everything above it, such as the queue, has no code of its own for
Wi-Fi.

- A connection lasts until one side ends it, not only as long as a session. The app says goodbye
  itself, for example when the user disconnects a phone, when it quits or before the Mac sleeps.
- A paired phone is listed also while it isn't there, with the reason. One that was lost is
  expected back for a minute.
- The phone answers one request after the other. Two threads for each connection send them in the
  order in which they were asked, so nobody who asks ever blocks, and somebody who doesn't want an
  answer any more can't leave a request half done.
- Files go in parts that take about 0.7 seconds, or 0.25 while a video plays. So folders and
  previews don't wait long while a large file is copied.
- Parts are put together only if the phone says each time that it is the same file. An original is
  deleted after a move only with the revision that was copied, and never if it had been changed
  right before. The phone checks that in the same request.

**Access on the phone:** `Access.kt` knows four states: all files, all photos, some photos that
the person has picked, and nothing. The app always opens, also with nothing.

- The app asks only after a tap, and never at the start. Android doesn't say whether it showed its
  question about photos. After the second refusal it never shows it again, so the app then offers
  Android's settings instead.
- Access can change while the app is on the screen, so the app watches the switch for all files
  and looks again whenever it comes back.
- If only photos are shared, Android removes the place from every photo that is read, without
  saying so, unless the app also has `ACCESS_MEDIA_LOCATION`. The size stays the same. With all
  files, the place stays anyway. `SystemAccessTest` copies a photo on the system itself.

**Finding each other:** the Mac listens with `Listener` (`wifi/listen.rs`), which says what to
announce. The terminal app announces it with `DnsSd`, which runs the tool `dns-sd` of macOS. On the
phone, Android looks for announcements, and `MacSearch` (`wifi/search.rs`) does the rest.

- `MacSearch` tells which known Macs are nearby, and connects only to those that the person has
  tapped. Then it keeps the connection: if it is lost, or the Mac was asleep, it searches again
  until the person stops it. The pauses grow to 15 seconds.
- After eight seconds without success it says what is probably wrong. "The network keeps devices
  apart" is certain only if the Mac is announced and doesn't answer. Many such networks also hide
  the announcement. Then it looks as if the Mac was away, so that hint has to mention both.
  A thread of its own keeps the time, so this hint never waits for an attempt.
- Ending a connection and starting to answer happen under one lock. So a tap on Stop also ends a
  connection that is just being made.
- For each Mac it keeps only the last address, because the port is another one whenever the app
  on the Mac is opened. Every 30 seconds it asks again whether the Macs that it has found are still
  there, but not those that are connected. Macs that were removed are forgotten.
- **While a Mac is connected** (`ConnectionService.kt`): a foreground service of the type for connected
  devices and its notification. Nobody is ever connected without seeing it: if the notification can't
  be shown, because the person has refused it or Android ends the service, the connection ends as
  soon as the app isn't on the screen. Nothing starts the service again by itself.
- The notification names the Mac and counts files, but never names one. On a locked phone it is replaced
  by one that says only that a Mac is connected, whatever the person has chosen in Android's settings. Stop during a copy opens the app, which asks first. The activity has to be
  open to other apps, so the notification also carries a random value that only this process knows.
- Only while something is copied does the phone stay awake, and never longer than ten minutes after
  the last word of the Mac. During Doze, Android neither blocks the network of the service nor ignores
  its wake lock. That was checked in an emulator, not with a real phone.
- **The button in the quick settings** (`ConnectionTile.kt`) looks at the same list as the app, so both
  show the same. It connects to the Mac that was used last, without opening the app. If something is
  missing, a copy is running, or nothing would show the connection, it opens the app at that step. On
  a locked phone, it names no Mac and asks to unlock first. Only Android itself may use it.
- **How far a copy is** comes from the Mac (`Progress`), because only it knows the whole list. "All
  copied" shows only if the Mac says that everything is complete. A Mac can say it as often as it
  likes: the app looks at the last one, five times a second, and the notification changes once a second.
- `Listener` looks at the addresses of the Mac every two seconds and leaves out VPNs.

The rules are in [requirements.md](requirements.md#version-11-planned).

## Who owns what

| Rust core | Apps (the Mac app in Swift, and the terminal app) |
|---|---|
| Finding devices, MTP sessions, device quirks | Windows or panes, menus, keys, drag and drop, accessibility |
| Transfer queue, retry, resume, verification | Folder permissions, Trash, notifications |
| Conflict rules and import history | Asking the user what to do in a conflict |
| Reading thumbnails and files for [previews](#previews), and their cache | Decoding and showing them |
| Typed errors and states, no display text | All wording, translation and formatting |

## Rules for the core

The full wording is in [requirements.md](requirements.md#core-architecture-arc).

- The core knows nothing about SwiftUI, ratatui, colours or translated text
  (ARC-1).
- The boundary to Swift is coarse: folder pages and state snapshots, not one call
  per file (ARC-2).
- Data is read and written through streams or file descriptors, not only paths
  (ARC-3).
- USB sits behind a transport interface, so that Wi-Fi can be added later
  without touching the queue (ARC-4).
- Dependencies are pure Rust where possible, which keeps a later Android build
  simple (ARC-5). `scripts/check-android-core.sh` checks that the core compiles for Android.
  The USB part isn't in it there, so `DeviceManager::new` doesn't exist.
- `mtp-rs` is pinned to an exact version and stays behind the core's own
  interface (ARC-6).
- One session and one operation per device. Two devices may work in parallel
  (ARC-7).
- The queue and the import history survive quitting and crashes (ARC-8).

## Following devices

`DeviceManager::watch` starts one background thread that opens each device and keeps
its session open. The apps read complete snapshots from it and never ask devices
themselves.

It looks for devices when the system reports a change, when a session is lost, when
the user chooses "Try Again", and otherwise only every 30 seconds. After a device
disappears, it looks every second for about three seconds, because a quick return may
not be reported. Looking all the time would disturb other hardware: `mtp-rs` opens every USB device that doesn't say what it
is, to find out whether it is a phone. It does the same when it opens a phone.

| Snapshot | Meaning (states from [requirements.md](requirements.md#connection-con)) |
|---|---|
| No devices | Waiting, or Unplugged if there was one before |
| `Connecting` | Connecting. Also covers the moment when macOS itself holds a phone that was just plugged in, and the pause after a connection broke |
| `Ready` | Ready, with storages and free space |
| `NotReady` | Locked, or "File transfer" isn't selected |
| `InUse` | In use by another app. The watch keeps trying |
| `Unavailable` | Any other problem. Unplugging the phone and plugging it back in helps |
| `Closed` | Ejected in the app. Left alone until it is plugged in again, after at least three seconds, or the app opens it |

Three numbers complete the picture. `revision` goes up with every change, so each
reader can ask for whatever is newer than what it has. `connections` goes up when the
device is opened again after it was unplugged or its connection broke. `checks` shows
that "Try Again" was carried out, even if the phone is still in use.

A phone that stops answering keeps its last status for up to 30 seconds, until the
request to it fails. `checks` doesn't change during that time either.

A running request is never abandoned, because some phones then stop answering. So
stopping the watch lets the last request finish first.

## From Rust to Swift

`ffi/` translates the core's interface, and UniFFI generates Swift code from it. The app
uses that through a few small types in `macos/Ferry/Core/`:

| Swift | What it does |
|---|---|
| `DeviceManager` | Follows the devices, opens and closes them. `snapshots` can be read by several windows |
| `DeviceSession` | Reads and changes one phone. `pages(of:on:)` reads a folder |
| `TransferQueue` | What the app needs from `CoreQueue`: adding transfers, buttons, answers and changes |
| `waitUnlessCancelled` | Lets a cancelled task stop waiting |

**Requests always finish.** Rust futures run only while someone asks for them, and
dropping one abandons its request, after which some phones stop answering. So `ffi/`
runs each request on a thread of its own, and Swift only waits for the result.

**One at a time.** The requests of all windows to one phone form a queue, in the order they
were made. A read waits there without a thread, and is withdrawn if its task is cancelled.
So reads that nobody wants any more, such as those of folders that were left quickly, don't
pile up. Changes can't be withdrawn. A folder is read page by page, and others get their
turn between two pages. Copies must not take a turn, because they last for minutes: `pull`
and `push` let others in by themselves. The transfer queue does that on its own threads.

**The queue** saves every change before its functions return, so nothing of it runs on the
main thread. `add` waits for the result. Pausing, answering and the other buttons only leave
a note: another thread carries out all notes in their order, and the result is in the next
change. Swift gets only transfers whose `revision` is newer, at most five times a second,
with numbers for them that are good until the app quits. A question is an object, and an
answer is for exactly the questions that are passed back.

| What happens in Swift | What happens to a running request |
|---|---|
| The task is cancelled | It goes on. If a read hasn't begun, it never will. Reading stops waiting and throws `CancellationError`. A change keeps waiting, so that its result is known. UniFFI itself ignores cancellation |
| The session, a loop or the device manager is released | It goes on, and holds what it needs until it is done |
| The app quits | It would be cut off. The app has to wait for `DeviceManager.shutDown()` first. It stops the queue, whose copies continue after the next start, and then the phones. That has no limit: a phone may take minutes to delete or move something, and changes that wait for others are made too. The Mac app stops deleting first: over the cable after the item that is being deleted, over Wi-Fi also in the middle of a folder. The app has to offer to quit anyway, by cancelling the task that waits |
| The app crashes or is killed | It is cut off |

A change that throws `CancellationError` was never begun. Otherwise it throws a
`ChangeError`, of which only `PartlyDeleted`, `StoppedInside` and `Unknown` mean that
something may have changed.

**Threads.** No request runs on the main thread or on Swift's own threads. Only calls
that don't talk to a device do, such as building a path. Releasing a session or listing
can let go of the USB device, so that happens on another thread too.

**Panics** are mistakes in the Rust code. One ends only the request it happens in. Swift
gets `Internal`, or for a change `Unknown`, because the phone may have been asked
already. The release build must keep `panic = "unwind"`, and `ffi/` refuses to compile
without it.

**Text from phones** reaches Swift unchanged. Swift's `==` takes two ways of writing an
accented letter as equal, although a phone can have a file for each. So the core compares
paths, entries, storages and devices, and a set keeps both files. Don't compare the names
themselves. Serial numbers and technical details are kept inside objects, which show
nothing when they are printed. Names are not: printing an entry, a page, a storage or a
device shows them, so don't log any of these.

**How it is built.** `macos/build-core.sh` runs before every Xcode build. Nothing it
makes is committed:

| | For the app | For the tests |
|---|---|---|
| In `build/core/` | `app/` | `tests/` |
| Library | Optimised, for both processors, in an XCFramework | Not optimised, for this Mac only |
| Virtual phone | No. The compiler refuses it, the script searches the library, and CI searches the released app | Yes, and no code that looks at USB |

The library is linked statically, because the hardened runtime could refuse a separate
one. Xcode takes it from the folder inside the XCFramework: it can't plan a build with
an XCFramework that doesn't exist yet. The script needs the network and Cargo's folder in the home directory, so its
two targets, `Core` and `CoreForTests`, run outside Xcode's sandbox for scripts. No
other target does. If two builds run at once, one waits for the other.

## Copying files

A file only gets its final name when it is complete. Until then it has a temporary
one, `.ferry-….partial`, on the Mac as well as on the device.

| | To the Mac | To the device |
|---|---|---|
| Check | Size, and that the original is unchanged | The same. The device is asked for the size |
| Interrupted copy | Kept and continued later | Over the cable: removed, and started again. Over Wi-Fi, the queue continues it |
| Replacing a file | The two files trade names in one step where the disk can do that, then the old one is deleted | The old file is renamed to `photo.ferry-old.jpg`, the new one gets the name, then the old one is deleted |

**Continuing on the phone** needs more than size and date: a power failure can take what had
arrived, and another app can write to the file. So the core asks the phone for the checksum of
each part of what is there (`Digest`), compares it with the same part of the original, and goes
on at the first part that is different. The phone allows that only for a file that this Mac has
begun and nobody has changed since. In all other cases the file is removed and sent from the start.
MTP can neither tell a checksum nor write in the middle of a file.

"Complete" means the right size, not that every byte was compared. Reading a file
back from the device would take about as long as sending it.

MTP can't exchange two files, so an interrupted replacement can leave the old file
as `photo.ferry-old.jpg` and the new one under its temporary name. Both are
complete then. The core reports what is left, also at the next copy to that folder,
and never deletes anything because of its name alone. A device that can't rename
files gets no copies, because an incomplete one would look complete there.

Which file is replaced is decided more strictly than whether a name is free. On a
device, two names must be the same apart from upper and lower case and the way an
accent is written. If the device could confuse them in other ways, such as "ß" and
"ss", nothing is replaced. On the Mac, the disk decides. The new file there keeps the
old one's permissions and Finder tags, but not its access control list or other
attributes. Its folder may hand down a list that lets in more people.

Looking up a free name and using it is one step for the session: creating, renaming,
moving and copying wait for each other. A copy lets the others go on as soon as the
device has created its temporary file. Some phones lose a file's date unless it is
sent in one piece, and then everything else waits for that file.

Every file that arrives on the Mac, also one that is only kept for Quick Look, gets the mark that browsers give to downloads
(`com.apple.quarantine`), before it gets its final name. So macOS checks a program from a
device before it opens it for the first time. In the App Store version, macOS sets a mark
itself. A disk without extended attributes, such as exFAT, keeps it in a file called
`._photo.jpg`, and some network drives can't store it. The copy counts as complete either
way.

## Copying with the commands

`freight pull` and `freight push` call the session directly, not the [queue](#the-transfer-queue).
A script expects that nothing goes on after a command has ended, and that nothing from an
earlier run is continued. The queue is made for the opposite. Its file also belongs to one
process at a time, so a second command for another phone could not run.

| What the queue would add | What the commands do instead |
|---|---|
| It never replaces its own copies | Sources with equal names are refused. `PushBatch` and each `pull` know their own copies. The commands never delete an original, so a copy is never the only one |
| It adds up the space of all transfers | `preview_pull` and `preview_push` do, before the first file |
| It continues after a crash | The same command again. What is finished has its final name, and nothing else has |

A dry run uses the same previews. They decide with the functions that the copy itself
uses, and tests compare the two.

`freight import` calls `ImportHistory::find_new` and `Session::import`, see
[Importing photos](#importing-photos). Without `--phone` it takes the only phone that is
connected and refuses to guess between two. `main` alone knows where the history is, and
passes the folder in: the example below takes it from a variable and has no default, so no
test can touch the history of whoever runs it.

`--wait` follows the phones with `DeviceManager::watch_only`, which reacts to changes on
USB and never opens a phone that the command isn't about: another command may want it. The
watch has ended before the copy begins.

The first Control-C sets a `Stop` and wakes whatever waits. The second one ends the process.
That is as safe as a crash: no incomplete file has its final name.

`main.rs` only calls the library. So the example `ferry-with-virtual-phone` is the same
program with virtual phones, and `tests/program.rs` runs it with real signals and pipes.

## What fills a phone

`StorageUsage` in the core adds up the files of one storage by type, and knows the largest ones. It
works over cable and Wi-Fi, because it only reads folders through a session. No file is opened: the
end of the name says what a file is.

- A thread reads one folder after another. It waits as long as something is copied or a video is
  played, and lets listings and previews go first. It looks again after every 200 files. Phones that
  describe a whole folder at once can't be interrupted within one.
- It doesn't keep a connection that is to be replaced by a better one, because copies wait for that.
- Stopping takes effect at once. Only the folder that was just being read is read again later, so
  nothing is missing and nothing counts twice. That also holds after a lost connection: the numbers
  of the folders can belong to others then, so they are looked up by name again. Within a
  connection, the name of each folder is compared before it is read.
- Hidden files count, such as photos in Android's trash. Folders that belong to other apps are
  closed. They are part of "Apps and system", which is the used space that is in none of the files.
- A folder that was changed while it was read is read once more. If something still can't be read,
  the app is told how much, because the rest is too large then. A card that was taken out is an
  error and not an empty card.
- The list of files stays in memory. 300,000 files take 5 to 30 ms to filter and sort on a Mac.

### In the Mac app

`macos/Ferry/Storage/` shows this in place of the panes (⌘3, or a click on the meter in the
sidebar). There is one `StorageModel` for each storage that was looked at.

- It reads only while the view is open in a window, and keeps what it has found until the phone is
  gone or something is changed on it in another way. If that happens while the view is open, it
  reads again as soon as no transfer is left. The view asks for a new state at most 5 times in a
  second. The files are looked up away from the main thread, and only the latest answer counts.
- After a lost connection it goes on by itself once the phone is connected again, but only three
  times without finding more, because a folder could break the connection each time. After that and
  after any other error the user has to continue. Another card, or another choice of what
  the phone shares, begins from nothing.
- The panes stay as they are, but they are covered: no command may be about files that nobody sees
  (`PaneModel.isCovered`). `BrowserModel` passes on to the view what works there too: deleting,
  copying to the Mac, searching and reading again.
- A question stays on the screen until it is answered, so the commands that lead away wait for that
  (`BrowserModel.unlessAsked`).
- Each file knows its own folder, so one question can be about files of several folders (`Seen`). The
  list can change while the question is open. So the question closes only if the phone, the card or
  what is shared has changed, and the core compares size and date of each file before it deletes it.
- Below 5% of free space, a strip above the files and the sidebar say so (`DeviceStorage.isLow`).

## The Mac app in the local network

- **Permissions.** The App Store version may open and accept connections, and nothing else was
  added. `macos/check-app-store.sh` compares the whole list, so another permission can't slip in.
  The Homebrew version runs outside the App Sandbox and needs none.
- **The question of macOS.** Since macOS 15, macOS asks once whether an app may use the local
  network. `macos/Config/App-Info.plist` has the reason in English and the name of the Bonjour
  service, and `InfoPlist.xcstrings` the reason in the other languages. Nothing may be opened in the
  network before a person wants to add a phone or has one, so that the question never comes as a
  surprise.
- **If something is blocked.** If the person refuses, announcing the service fails with
  `kDNSServiceErr_PolicyDenied` (-65570). Then the app shows the way to System Settings, Privacy &
  Security, Local Network. macOS doesn't tell when the person has allowed it, so `Bonjour` tries
  again whenever the app comes to the front. The firewall can't be asked: an app only sees that nothing arrives. So
  if no phone comes within 20 seconds, the window for adding a phone says what usually helps: a
  cable, another network, the firewall or a VPN.
- **Who does what.** `PhoneDesk` (`wifi/desk.rs`) listens, pairs and hands the connections over, for
  the terminal app too. The Mac app calls it through `CoreWifi` (`ffi/src/wifi.rs`).
  It listens only while a phone is being added, or if at least one is known. The app does what only
  macOS can do, behind the protocol `WifiCore`: `Bonjour` announces, `SavedPhones` keeps the list,
  and `WifiConnection` calls the core on a queue of its own, because the Keychain can ask a
  question and then takes as long as the person does. The key is made when the first phone is added.
- **The window for adding a phone** follows `PhoneAdding`, which has one stage for each page. News
  carry the number of their attempt, so an old one can't change a new page. While it asks whether a
  phone may connect, no button reacts to the Return key. `open` and `close` go to the queue in the
  order in which they were called, so nothing goes on listening after the window was closed.
- **Another network, or sleep.** If the addresses change while a code is shown, the core says
  `Moved` and the window shows a new one. Before the Mac sleeps, `rest` ends adding a phone and says
  goodbye to the others. They connect again by themselves.
- **Disconnecting** a phone over Wi-Fi closes it like ejecting does, but nobody can unplug it. So
  `DeviceManager::has_disconnected` lets it back in as soon as the phone connects again.
- **Phones that aren't here** are in `DeviceList.away` and not in `devices`. So nothing that looks
  for a connected phone, such as an import or the start of the app, can choose one by mistake.
- **The key** of this Mac is an `InstallationKey` in `macos/Ferry/Wifi/`. `CoreKey` checks it before
  the core uses it. [connection-security.md](connection-security.md) says where it is kept.

## The files in the Android app

- **Rust reads, Kotlin shows.** `android/ffi/src/files.rs` offers folders page by page, a search, and
  the number of items in a folder. They use the same code as the copies, so nothing outside a storage
  can be reached, and links aren't followed. Each call blocks, so Kotlin makes them in the background.
- **`Browser`** holds the open folder, the search and the order. It knows nothing about screens or
  Android, so its tests need no phone. A folder that was open before appears at once and is read again
  behind that. Slow storage shows what it has about three times a second.
- **Rows** exist only while they are on the screen. Their pictures and numbers are asked for after a
  row has stayed for a moment, three at a time, so fast scrolling asks for nothing.
- **The grid** is for folders with nothing but photos and videos. `Browser` finds that out together
  with the order, in the background. On slow storage, a folder whose first files are all photos can
  turn into a list when another one comes. Tiles ask for larger pictures than rows do. They come from
  Android's gallery too, if it has them, and otherwise from the photo itself, because the picture that
  cameras put into it is too small. Grid and list share their place, so changing between them stays at
  the same file.
- **Other apps** get a file through `OpenedFiles`: a random address, for reading only, with Android's
  permission for that one file. The address says nothing about the path. Which files were opened is
  only in the memory. So after the app was ended, another app can't open the address again. Apps
  (APK files) aren't opened, because that would need a permission to install them.
- Names that start with a dot are shown only if the settings say so. The bridge gets that with every
  call, and keeps nothing.

## The Macs in the Android app

- **Rust connects, Kotlin asks.** `Macs` in `android/ffi/src/macs.rs` keeps the list of Macs, pairs
  and holds the connections. `MacList` has the state of the screens and knows nothing about
  Android, so its tests need no phone. `PhoneMacs` puts both together with `MacKey` (the key in the
  Keystore) and `MacNetwork`.
- **`MacNetwork`** listens for announcements only while the app is on the screen, and tells when the
  phone is in another network. If the phone prefers mobile data, because the Wi-Fi has no internet, the
  app's own connections use the Wi-Fi, also while a Mac is being added. If a VPN is the usual way,
  everything goes through it. Before Android 14, an address that Android looks up can stay
  unanswered for ever, so there is a time limit, and then another `NsdManager`.
- **The key is never replaced.** The Keystore also says that there is no key if it can't look. So
  `MacKey` keeps a file that says that one was made. If that exists and the key doesn't, the app says
  that the key can't be used.
- **A Mac that both have agreed to is saved,** even if the person leaves at that moment. `MacList`
  always waits for the end: after Cancel it removes the Mac again, and after locking the phone it
  shows it, but doesn't connect.
- **`Gallery`** tells Android about files that Macs have copied, several at once. Android notices
  by itself what is moved, renamed or deleted, but not what is copied.
- **`SmallPictures`** makes the pictures that a Mac asks for. If Android's gallery knows the file
  with the same size and date, it gets the picture from there: Android keeps those for all apps, and
  decodes them in another process. Otherwise the system's decoders make one, but not if a photo claims
  more than 400 million pixels. The Mac gets a new JPEG, without the place, date or camera.
- **Nothing is sent before the person agrees.** Reading a code or typing an address only fills a
  page that asks. The bridge refuses to pair unless such a page is open.
- **The camera** is asked for when the person wants to scan, and runs only on that page. CameraX
  gives the pictures to ZXing in the memory. Both work without Google services. Dark codes on light
  and light codes on dark are read, because terminals show both. Without a camera, the page offers
  the address.

### Pages and look

- **`Pages`** shows one page at a time and moves between them. It knows the level of each page, so a
  deeper one comes in from the end of the line. Android's gesture for going back moves the same
  transition, so the page below shows before the finger is lifted. A page that
  leaves, or that the gesture only shows, can't be used. It is still drawn for a moment, so its
  content has to cope with data that is gone, and anything that acts by itself asks `LocalIsOpen` first.
- **`App`** works out which page belongs on the screen from what is open, and keeps the state of each
  tab. A page never opens another one itself.
- **Folders are pages too**, so opening one moves like everything else. The one that leaves keeps
  the rows that it had, because `Browser` already holds those of the next. The bars at the bottom
  belong to all folders together and stay where they are. Each list gets their height, so that its
  last row can be scrolled clear of them.
- **Colours** are in `Theme.kt` and always used by their role. In the colours of the wallpaper, the
  page takes the surface container, so that the cards on it are brighter there too.
- **Little room** counts the size of the text too. In a narrow or low window, pictures get smaller or
  go away, and a button that floats elsewhere stands in the page, so that it covers nothing.
- **Wide windows and folds** are in `Room.kt`. `Room` decides from the width, the height, the fold and
  the size of the text how many areas there are, and where the tabs are. `Areas` puts them next to each
  other or above each other. It is always the same layout, also with one area, so that a page keeps its
  place and what is typed when the window changes. Pages that have the window for themselves are in
  `Alone`, and all dialogs are a `Question`, which stays in one half. A page judges by its own area
  (`LocalArea`), and only what floats above everything by the window (`LocalRoom`).
- **Keyboard and mouse** are in `FileKeys.kt`. Fields, menus and dialogs get each key first, and only
  what nobody has used reaches `FileKeys`. It acts on the selection, or else on the row with the focus,
  through the same functions as the buttons. So deleting asks, and nothing is replaced. A row is always
  the same element, or the focus would be lost when a selection begins. Esc goes back in the
  whole app, and never closes it.
- **Tablets** have their own version of each text that names the device, in `DeviceTexts.kt`. The
  screen decides that, and not the window, and a device with a hinge is a phone. Emulators say that they
  have a hinge, so they are always phones.
- **Without animations**, the wave of the progress and the shape behind the icon stand still.
- **Icons** are Material Symbols, and their licence is in the list of licences.

### The settings

- **`Choices`** keeps what the person has chosen in a file of its own: the name for the Macs, hidden
  files, the theme and the colours of the wallpaper. The screens follow at once. There is no copy of a permission in there: the page
  asks Android each time.
- **The name** goes to connected Macs with the notice `Called`, and to all others when they connect.
  A Mac cleans and shortens it again, takes at most one a second, and saves it next to the key. The
  key alone says which phone it is.
- **The language** belongs to Android from Android 13 on, and `AppLanguage` keeps nothing. Before that,
  it remembers the choice, and puts it into the resources of the screens and of the app itself, from
  which the notification gets its texts.
- **The theme** is also told to Android, from Android 12 on, so that the app opens in the right
  colours.
- The app is made for Android 16, for which Android asks nothing about the local network. When it
  is made for Android 17, it needs that permission, its row in the settings, and an end of the
  connection when the permission is taken away.

## Previews

`Previews` in `core/src/previews.rs` loads them, and `CorePreviews` passes them to Swift. The
app asks for a file as the listing described it, and says how good the preview has to be:

| Wanted | For | What it loads |
|---|---|---|
| `Thumbnail` | Lists, and files that macOS can't show, such as most videos in MKV | The phone's thumbnail. If there is none, the first 256 KB of a photo, or all of a small picture |
| `Best` | The selected file, if macOS can show its kind | The same, then the whole file up to 25 MB, or 100 MB with USB 3 |
| `File` | "Load preview" | The same, then the whole file, if it fits into the cache |

A request returns snapshots: the best preview so far, and `Loading`, `Ready`, `Unavailable`
or `Failed`. If a better one fails, the first one stays. Nothing here touches the queue, so a
failed preview can't stop a copy.

**The core decodes nothing.** It checks how large a thumbnail is and how it begins, and that a
file has the size and date from the listing. Everything else comes from the phone unchecked.
The app has to decode it with a limit for the size of the result, and never on the main
thread.

**Nobody waits for it any more.** Releasing or canceling a request is enough. Requests wait for
150 ms before the phone is asked, and only one at a time is with the phone. All others are on
a board in the core (`previews/board.rs`), where a canceled one simply disappears. A running
request is never cut off, because on Android that would mean reading the rest of it anyway.
Instead, it is short: a thumbnail, or a part of a file that takes about a quarter of a second.
Then the next one on the board gets its turn: the selected file first, then lists, then the
rest of whole files.

**During a copy,** previews use the pauses that `mtp-rs` makes about every two seconds. In one
pause, new requests begin for 75 ms, and then none for 1.5 seconds. So they can't take more
than a small part of the time. While a file goes to the phone in one piece, there are no
pauses. Previews then wait, and `Loading` says so with `waits_for_copy`.

**Other requests go first.** The lock in `mtp-rs` isn't fair. So before each request, previews
wait until nobody else has asked the phone for 5 ms, but at most half a second.

**Over Wi-Fi,** the phone can say that a thumbnail isn't ready yet. Then the request goes back to
the board and is asked again after 0.2 seconds, later every second. The phone makes one after the
other, so the one that has waited longest is asked first. After 90 seconds, or 10 for a photo whose
start can be read instead, it counts as missing. Meanwhile, others get their turn.
A short part of a file arrives too quickly to say how fast the network is. So parts double until one
can be timed. Otherwise a video would stay at the shortest ones during a copy, and stutter.

**Quitting and ejecting.** `stop` drops everything, and `stopped` waits for the one request that
is with the phone. `shut_down` in `ffi/` does both.

### In the Mac app

`FilePreview` follows one file, for the inspector or for Quick Look. Its stages are loading, ready,
unavailable and failed (PRE-3).

- It waits for 150 ms before it asks anything, because holding an arrow key goes through many files.
  The core waits too, but opening the phone would already be a request.
- Pictures from bytes are decoded by `ImageIO` in the background, at most 1024 pixels wide or high,
  and not at all if a file claims more than 400 million pixels. Whole files go to
  `QLThumbnailGenerator`, which works in a process of its own.
- Text in a photo, such as the name of the camera, is untrusted and goes through `SafeText`.

`QuickLook` fills the real panel of macOS. The panel asks the view with the keyboard who does that,
so both lists answer and pass it on. It can only show files. If a file on a phone can't be loaded, it
gets a picture with the reason, because it would say "loading" forever otherwise. With one file, the
arrow keys go to the list. With several, the panel goes through those.

SwiftUI keeps the view of a closed inspector up to date, so `updatePreview` checks whether it is
open. If the inspector and Quick Look want the same file, the core loads it once.

### Playing videos

`Previews::stream` reads any part of a file, without copying it (STR-1). It uses the same thread
and the same board as previews, and goes before them.

- **Parts already read** are kept in blocks of 256 KB, in one file without a name in the cache
  folder: at most 1 GB, and only while 2 GB stay free. It is gone when the player is closed, and also
  after a crash. Without room for it, 32 MB in memory are used. So jumping back doesn't ask the
  phone again (STR-2).
- **During a copy** (STR-3), the video gets half a second at a time, and then the copy gets the
  phone back. While a player is open, `mtp-rs` reads files in windows of half a second instead of
  two. That can only be chosen when a download starts, so `UsbContents` starts a new one between
  two windows. Copies to the phone keep their windows of two seconds. These numbers are guesses
  until they are measured with real phones. If starting again fails, the old download goes on.
- **Between two parts**, the board stays for as long as a player is open. It would forget the speed
  and the turn otherwise.
- Every part is checked like a preview: it has to be of the file from the listing.

In the Mac app, `VideoLoader` answers what `AVPlayer` asks for. The player asks for everything up to
the end of the video and takes it as fast as it can, whatever `preferredForwardBufferDuration` says.
In a test, a paused video was read twice as a whole. So `VideoPlayer` lets it have a few seconds of
the video twice a second, until it has 20 seconds.

`VideoPlayer` belongs to the window and not to a view. The inspector and the larger window show the
same player, so the position stays. After a problem, the position is remembered and the player and
the phone are let go. The Quick Look panel can only show files, so Space opens the larger window for
a video on the phone.

### The cache

It is in `Previews.noindex` in the app's folder for caches, with 200 MB for small previews and
2 GB for whole files. What wasn't used for the longest time goes first.

| Danger | What prevents it |
|---|---|
| The preview of another file | An entry has the device, the storage, path, size and date, and all have to be the same. IDs of objects aren't used, because phones give them to other files. After reading, the core asks again whether the ID still has this name, size and date |
| Another phone | The device is known by its serial number, of which only a hash is saved. Without one, an entry is only good until the phone is disconnected |
| A changed file with the same size | The date. Without one, nothing is kept. A whole file is there only while it is shown |
| A crash | Files get their names when they are complete. Leftovers aren't locked by anyone, and are removed |
| Damage | A checksum, checked each time |
| Two apps with one folder | A file is locked while it is written or shown, so nobody removes it |
| A link in the place of its folders | Nothing is written or removed there |
| Someone else reads it | Only the user can. It is left out of Time Machine and Spotlight |

A phone can change a file and keep its size and date. Then the old preview is shown.

`mtp-rs` 0.43.1 reads a whole thumbnail into memory before the core can check its size. A broken
phone could use a lot of memory like this. A limit has to come from `mtp-rs`.

### Measuring

A simulated phone with the pauses of `mtp-rs` shows what previews cost a copy. It doesn't
replace [hardware test 6](hardware-tests.md#6-previews-and-folders-during-a-copy):

```sh
scripts/without-usb.sh cargo test -p ferry-core --lib measure -- --ignored --nocapture
```

## Browsing in the Mac app

The views in `macos/Ferry/` only show what models hold, and pass on what the user does.
The models get the core as a `PhoneCore`, so tests can use a stand-in.

| Model | What it holds |
|---|---|
| `BrowserModel` | Everything behind the main window. There is one |
| `DeviceList` | The latest snapshot, "Try Again" and ejecting |
| `ShortcutFinder` | Which shortcuts in the sidebar exist on each phone |
| `PaneModel` | One pane: its phone or the Mac, its history, and what it shows instead of files |
| `FolderContents` | One visit to a folder: items, order, search, selection, scroll position, and whether it was read completely |
| `TransferList` | All transfers, their totals, and the buttons. Each row is a `TransferItem` of its own, so progress redraws only that row |
| `TransferQuestions` | Which question about existing files is on the screen |
| `StorageModel` | [What fills a storage](#what-fills-a-phone), its largest files, and which of them are shown and selected |
| `SamePhones` | What the user has said about phones [with two connections](#the-same-phone) |
| `CopyStarter` | Starting copies with commands and by dragging, and asking for the folder on the Mac |
| `Quitting` | Waiting for the phones before the app quits |
| `FixConnection` | Who holds a phone, and taking it back from macOS. [Homebrew version only](#fix-connection) |

**Two panes** are always there, but only the visible ones read anything. `BrowserModel.pane` is
the active one: commands, the search field and the sidebar are about it. A pane becomes active
when one of its views gets the keyboard (`ListFocus`), so the keyboard and the commands are
never about different panes. Without files, `PaneArea` takes the place of the list: it can
have the keyboard and gets dropped files too. Tab goes to the other pane, and Shift-Tab leaves
the files. A narrow list leaves out columns, first the kind, then the date and the size.

**A place** (`FolderPlace`) is a folder on a phone or on the Mac, and a pane can go from one
to the other. `MacListing` reads the second kind through `FolderAccess`. The access stays open
while the folder is shown. Links count as files, because they could lead out of the chosen
folder. macOS doesn't tell about changes by other apps, so the pane reads the folder again when
Freight Commander becomes the active app and after transfers. A drive that doesn't answer blocks a thread,
so a folder is never read twice at once, but once more afterwards.

**Connection states** come only from snapshots. The app reads a phone only while it is
`Ready`. As soon as it isn't, its items are dropped, so nothing old is on the screen.
When it is back, the pane returns to the same folder if there is one. After a new
connection nothing stays selected, because it may be another phone. The same goes for a
card that was taken out, or has another name or size after the phone was locked.

**Items** are told apart by folder and exact name, and by a number if a phone has several
with the same name. The number is only good for one reading: the next one can give it to
another file. So a selection waits until the folder is read completely, and is compared
with the list it was made in. One of several items with the same name stays selected only
if none of them changed. Actions must use `selectedItems`, which leaves out what a search hides.

**Reading** ends when the pane moves on. A list that is incomplete says so. A refresh
replaces a complete list only with another complete one. Sorting and filtering run in the
background.

**Names from phones** are shown through `SafeText`, which makes characters visible that
could hide something or change the direction of the text. Dates have no time zone and are
shown as the phone gives them.

**Lists** are `NSTableView` and `NSCollectionView`. With 10,000 files, SwiftUI's `Table`
took more than 20 times as long to show a new order, and about 3 times as long per step
of scrolling. `ListBenchmark` in the tests repeats the measurement.

**Shortcuts** of commands that start disabled need `MenuRefresh`: SwiftUI brings the menus
up to date only when AppKit asks for it. It also handles function keys: text that is edited
gets them first, and holding one down does nothing. Every function key is the shortcut of a
command in a menu. Keys that other controls need, such as Tab, Return and Space, are never
shortcuts of a menu. The lists handle them in `keyDown`, and a command without a shortcut does
the same.

**Quitting** waits for `DeviceManager.shutDown()`. After three seconds, a message offers
"Quit Anyway". There is no way back, because nothing can begin after `shutDown()`. If a
transfer runs, waits for its turn, asks something or goes to the Finder, the app asks before
all that. The app has one main window. When it is closed, the menu bar item and the transfers
go on. Commands about files then do nothing, and a problem opens the window again.

### The first start and the settings

The welcome window comes with the main window until the user has closed it once, and "Welcome to Freight Commander" in the app menu opens
it again. `BrowsePreferences` holds the settings. The language is macOS's own setting for the app
(`AppleLanguages`), so a change needs a restart, which the window says.

**Open when a phone is connected** starts Freight Commander at login with `SMAppService`, only as a menu bar
item. The main window opens when a phone appears that wasn't there before. The user can switch
this off in System Settings too, so the settings always show what macOS says. `LoginItem` stands
in for it in tests, which must never change the login items of whoever runs them.

### Languages

The translations are in the String Catalogs. `macos/check-translations.py` fails if one is missing
or has other variables or plural forms than it needs. So a change of a text needs all languages
at once. Whether a translation is good, only a native speaker can say, and none has looked yet.

Names inside a sentence go through `SafeText.quoted`, and paths through `SafeText.path`. Both keep
them in one piece in Arabic. An Arabic text that starts with a Latin word or a variable needs an
invisible right-to-left mark (U+200F) before it, or the whole line runs the wrong way. Everything else mirrors by itself, as long as views say "leading" and
"trailing" instead of left and right.

### Diagnostics and licences

**Help › Export Diagnostics** shows a report and saves it only if the user wants to. `Diagnostics`
only takes numbers and the names of cases in the code, never a text from the phone or from macOS.
The model is the one exception, and only with a cable: over Wi-Fi it would be the name that a
person gave the phone. That leaves out names of files, serial numbers and paths, also in
errors that are added later. Android doesn't tell its version over USB, so the user can type it.

**The About window** shows `Licenses.txt`, which `scripts/licenses.py` makes from the packages in
the released programs. After a change of dependencies, run it again: the checks fail otherwise.
After an update of Rust, run it with `--rust`, for the notices of the standard library.
The terminal app comes with the same file.

### Accessibility

- **Keyboard:** the commands for files and folders are in the menus, also what the mouse does with
  column titles and dragging. Buttons that belong to one message or one row, such as "Try Again",
  "Load Preview" and those in the list of transfers, need "Keyboard navigation" in the system
  settings, like those of other apps. Tab goes from one pane to the other.
- **VoiceOver** hears changes of connections (`DeviceWording.news`), the end of transfers
  (`TransferWording.announcement`), and what is wrong with a folder, the list of transfers or USB
  (`SpokenProblems`, each problem once). Dialogs, previews, videos and settings announce failures
  of what the user has asked for. Progress is never announced.
- **Colour** never says anything alone: there is always a symbol or a text too.
- **Increase Contrast and Reduce Transparency** work by themselves with the colours and materials
  of macOS. Only the paler hidden files need code. The app has no animations of its own, so
  Reduce Motion has nothing to stop.

### Changing files in the Mac app

`FileChanges` in `macos/Ferry/Changes/` makes folders, renames and deletes, one dialog at a time.

- **What a dialog is about** is kept as the user saw it (`SeenItems`). If the pane shows
  another folder, the phone was gone in between, or one of the items isn't listed the same any
  more, the dialog closes, says so, and nothing happens. This is checked while it is open and
  once more when the user confirms. The list itself can be out of date, so right before it
  deletes something, the core asks the phone whether the item still has the listed size and
  date (`delete_seen`).
- **A refused name** keeps the dialog open with the reason. For a phone, `check_name` answers at
  once, and the core checks again before it changes anything.
- **On a phone**, the question before deleting names the items, the storage and the phone, and
  Return doesn't confirm it. One item that can't be deleted doesn't stop the others, but a lost
  connection does. All of it uses one connection, so a phone that was ejected is never opened
  again for the rest. Ejecting stops it, and waits for the item that is being deleted, over Wi-Fi
  only for a part of it, also while the phone still looks whether all of it can be deleted. If the phone didn't answer, the message says that nobody knows.
- **On the Mac**, items only ever go to the Trash. Where a drive has none, Freight Commander refuses.
  Renaming uses `RENAME_EXCL`, which never replaces anything. Drives that don't have it get an
  empty placeholder first, and only that is replaced.
- **Keys:** F7 and F8 are in the menu. The files handle Return, ⌘⌫ and ⇧⌘N themselves
  (`ListFocus`), so ⌘⌫ still deletes text in the search field.

### Transfers in the Mac app

**The file** of the queue is in `Application Support/<bundle identifier>`, which is in the
sandbox container for the App Store version. If it can't be used, the list says why. If
another copy of the app has it, or the disk has a problem, "Try Again" opens it once more.
If a newer version has saved it, only an update helps. A damaged file is named.

**Folders on the Mac** are lent to the queue by `FolderGate`, by the same rules as in
`FolderAccess`: for each transfer, from its start to its end, also right after a restart. The
gate never asks the user. A transfer without access fails, and its row offers to choose the
folder again. After that, all transfers that failed for the same reason go on. Another folder
is never used instead.

**Questions** are shown one at a time. "Apply to all" covers the transfers of the same
operation that ask the same at that moment, and says how many files those are. It doesn't
answer later questions. A new question ignores clicks and keys until it has been on the screen
for 0.7 seconds: it may have to wait behind another dialog. "Keep Both" is the default, and
Escape is "Cancel All". The app can be quit without an answer.

**Ejecting** asks if the phone has unfinished transfers. They are canceled, nothing new is
accepted, and the phone is closed once none of them uses it any more.

**Notices** (`macos/Ferry/Notices/`) tell how an operation went: one for everything that was
started together, when it is over or its phone is gone (SCR-13). An operation that hadn't begun
yet, or that the user has canceled, leads to none. All notices of an operation have the same
identifier, so a newer one takes the place of the older one, and "Transfer interrupted" goes
when the phone is back. It appears only after five seconds, because the queue goes on by
itself after a short problem with the connection. What the user canceled or skipped isn't
counted, but a failure is always told. macOS asks for permission when the first transfer starts. Until it is
given, the notices appear in the main window.

**The menu bar item** (`macos/Ferry/MenuBar/`) works without the main window. So closing the
window doesn't quit the app any more, and the devices and the queue are followed from the start.
What needs the window opens it: the list of transfers, importing, and a phone that couldn't be
ejected. If a question waits there, only that is shown. `BrowserCommands` hands SwiftUI's
action for opening the window to the rest of the app.

**Between panes**, F5 copies and F6 moves the selection to the folder of the other pane. The
queue copies between a phone and the Mac and nothing else, so with two phones or two folders on
the Mac both commands are off. They also do nothing while a dialog, a popover or another window
is in front, or while the main window is closed.

**Dragging** always copies, in every direction. Moving takes a command: F6 or "Move to Mac…".

- Between panes: under the same conditions as F5. The list that the files come from says what
  they are (`FileDrop`), because the pasteboard only has a promise for a file on a phone.

- Into the app: files and folders go to the folder under the pointer, or to the one that is
  shown. The queue needs the folder that they are in, so the first drop from a folder asks
  for it. Promised files from other apps, such as Photos, aren't accepted yet.
- From a folder on the Mac to other apps: the file itself, which they may copy but not take away.
- From a phone to the Finder: each item is a promised file. The Finder names a place only after the drop
  and gives access to nothing else, so the queue copies to a temporary folder of the app, and
  the app moves the checked copy (`Delivery`). A folder arrives even if some of its files
  couldn't be copied, and the list says which. Canceling tells the Finder.

The last step of a dragged file is only a new name if the place is on the same disk. On another
disk, the app has to copy once more, which needs the space twice for a moment. The sandbox
doesn't allow a temporary file next to the place, but it does allow the folder that macOS has
for this on each disk (`.TemporaryItems`). The copy grows there, is written to the disk, and
gets its final name in one step. So no part of a file ever has that name, not even after a
crash. On exFAT, an empty file or folder reserves the name first, as in the core. If a disk has
no such folder, nothing is copied, and the user hears why. A crash can leave a part in the
hidden folder.

Until that step is over, the transfer counts as unfinished: it keeps the Mac awake and the app
open, and only then the row and VoiceOver say that it was copied. If it fails, the row and a
message say why. Quitting asks, because the Finder doesn't wait for the next start: "Quit
Anyway" stops the step and removes what was copied. Dragged files that overlap are announced
as one.

The queue knows the temporary folder of the app as its `passage`. It would look for copies
there for ever, so they only count inside of it (`Copies::matters`). Nothing can be
moved into it, only copied, so the original of such a copy is always still on the phone.

## The transfer queue

`Queue` in the core copies and moves for both apps. It has threads of its own, one to
follow the devices and one for each device that has something to do. So it needs no async
runtime, and two devices work in parallel (ARC-7). The apps read complete snapshots, at
most five a second, and any number of readers can wait for the next one.

Each file or folder that the user selects is one transfer. Those that were added together
are one operation: from or to one storage of one device. Copying between two folders of
the same phone is not a matter for the queue, because MTP moves them itself.

### States

A test compares this table with the one that the code follows. Every other event is
ignored.

| State | What can happen: what follows |
|---|---|
| Queued | Start: Running, Conflict: Asking, Miss: EarlierCopyMissing, Fail: Failed, Pause: Paused, Cancel: Canceled, Unplug: Interrupted, Lock: Locked, Withhold: NotShared |
| Asking | Decide: Queued, Cancel: Canceled |
| EarlierCopyMissing | Decide: Queued, Retry: Queued, Cancel: Canceled |
| Running | Arrive: Verifying, Finish: Done, Fail: Failed, Conflict: Asking, Miss: EarlierCopyMissing, Pause: Paused, Cancel: Canceled, Unplug: Interrupted, Lock: Locked, Withhold: NotShared, Quit: Queued |
| Verifying | Finish: Done, Fail: Failed, Conflict: Asking, Miss: EarlierCopyMissing, Pause: Paused, Cancel: Canceled, Unplug: Interrupted, Lock: Locked, Withhold: NotShared, Quit: Queued |
| Paused | Resume: Queued, Cancel: Canceled |
| Interrupted | Return: Queued, Pause: Paused, Cancel: Canceled, Lock: Locked, Withhold: NotShared |
| Locked | Return: Queued, Pause: Paused, Cancel: Canceled, Unplug: Interrupted, Withhold: NotShared |
| NotShared | Return: Queued, Pause: Paused, Cancel: Canceled, Unplug: Interrupted |
| Failed | Retry: Queued, Cancel: Canceled |
| Canceled | None |
| Done | None |

| Event | Meaning |
|---|---|
| `Start`, `Arrive`, `Finish`, `Fail` | It has its turn, all bytes are there, everything is copied or skipped, something wasn't copied |
| `Conflict`, `Decide` | A name is taken and nobody has decided about it. The user has |
| `Miss` | The user has said "Replace", but an earlier copy can't be looked up |
| `Pause`, `Resume`, `Cancel`, `Retry` | What the user wants |
| `Unplug`, `Lock`, `Withhold`, `Return` | The device can't be used, is locked, shares too little, or can be used again |
| `Quit` | The app is quitting, or the user resumed before a pause had taken effect |

A running transfer needs about two seconds to stop. Until then it keeps its state and
says that it is stopping. If it finishes in that time, it is done.

- **Stopping** keeps what has arrived on the Mac, and a later start continues it. The same goes for
  a phone over Wi-Fi. Over the cable, a file that was being sent to the phone starts again.
- **A phone that shares less** than when a transfer was added gets no requests from it. Moves and
  copies to the phone need all files. A copy to the Mac needs what was shared when it was added,
  because otherwise a folder would arrive with less in it than the user has seen. All of them go on
  by themselves once enough is shared, or over the cable. If a phone refuses a file although as
  much is shared as before, the original counts as missing: the phone doesn't say more.
- **Canceling** removes the unfinished copy. On the Mac, that is a file with the right name
  *and* a note about its original. On the phone, it has a random name that the queue noted
  before sending, and the original has to be on the Mac still. If the phone is away, this
  happens when it is back.
- **Retrying** only does what wasn't done. If the user was asked about names, that happens
  again.

A transfer that has had no success five times in a row because the connection ended or the
phone was locked or busy fails (`ConnectionEnds`), so that one bad file or folder can't go on
for ever. Looking at the transfer before it begins counts too. For a file that goes to a phone over
Wi-Fi, success means that the next attempt finds more of it there than the one before: what was only
handed to the network doesn't count. After each failure the queue
leaves the phone alone for a while: two seconds at first, then twice as long each time.

**Clearing** only hides a transfer. The queue still knows which copies it has made until
nothing in it can continue any more.

### Turns

The queue first looks at every waiting transfer: which names are taken, and how much space
is needed. An operation begins once nothing in it waits for a decision. Others go on
meanwhile. A name that is only taken later is asked about too, and until then the file
counts as skipped. Nothing is ever guessed. If the file in the way is another one by the time
it would be replaced, the user is asked again.

Each question has a number, and an answer only counts for the number it was given for. So a
second click never answers a newer question that nobody has read. No number is used twice,
also after a restart: they come from the same count as those of the transfers.

Replacing thousands of files in one folder of a phone is slow. For each file, the whole
folder is read again right before the names change, so that nothing is replaced that has just
arrived. The larger the folder, the longer each file takes. New files need that too, but
where files are replaced, the folder is full from the start.

The space counts for everything that waits for the same disk or storage. Only a transfer
that doesn't fit in addition to those before it fails, and the others go on. Paused and
failed ones don't count. `pull` and `push` check again right before they begin.

`pull` and `push` let other requests in every two seconds or so. So folders can be
read during a copy, and the watch uses the last known free space instead of waiting.

### The file

Each app has its own file, so the Mac app and `freight` never continue each other's
transfers. A lock keeps a second copy of the same app out (`InUse`). The app says which
folder it is in.

The first line holds the version. Each other line is a change with a checksum, added at
the end. At each start, and once it has more than doubled, the file is written anew under
another name, flushed, and renamed.

It never gets larger than 1 GB, because a larger one would count as damaged. `add` and `import`
fail once half of that is used, so that the rest can be noted. An import needs about 2.5 KB for
each photo.

| What is found | What happens |
|---|---|
| The last line is cut off or damaged | It was being written during a crash, and nobody was told that it was saved. It is left out |
| Another line is damaged | The file is kept as `….damaged-1`. Whatever can be read is in the queue, but paused, and `damaged_file` says so. Every "Replace" is taken back and asked again, because the queue may not know all its copies any more |
| An older version | It is read. Version 1 had no [imports](#importing-photos), before version 3 there were no [marks](#crashes), and before version 4 a question didn't say which earlier copies were gone |
| A newer version | It isn't touched, and the queue doesn't open (`Newer`) |

If the file was deleted or replaced while the app runs, it is written anew.

If the disk is full, `add` fails and adds nothing. Later changes are kept in memory and
tried again each time, and the snapshot says that they aren't saved. No original is
deleted during that time.

Only the user can read the file, because it holds names and serial numbers. Its errors
don't contain either. Nobody has to trust it: paths have to be complete and without `..`,
and nothing is deleted because of what it says alone.

### Crashes

After a restart there is no proof that a copy is complete. So the queue never deletes an
original because of its file. It keeps it, and says so.

| Crash | What is there | What the next start does |
|---|---|---|
| Before the first byte | The transfer in the file | Begins |
| During a file, to the Mac | A temporary file with a note about its original | Continues it, if size and date are the same |
| During a file, to the phone | A temporary file, whose name is in the queue's file | Over the cable, removes it and sends the file again. Over Wi-Fi, continues it after comparing what is there |
| After the copy got its name, before that was noted | The complete copy | If the file has the mark of this transfer, it is that copy, also if it got a number with "keep both". Otherwise the user is asked, or with "keep both" there is a second copy |
| While replacing on the Mac | The old file, or the new one, under its name. The other one may have a temporary name | Copies again. The old file is not deleted any more, but reported as left over |
| While replacing on the phone | Both files, one of them perhaps under a name of its own | The old file gets its name back, if that is free and the file is certainly the one that was to be replaced. Otherwise it is reported as left over. Then the copy is made again, unless the user has canceled |
| After the copy was noted, before its original was deleted | Both | Keeps the original: `Interrupted` |
| After the original was deleted, before that was noted | The copy | The same. The original is then reported although it is gone |
| While folders are deleted | Folders with nothing in them | Deletes the rest |

A **mark** says which transfer made a copy. The name, the size and the date don't: another
transfer could have copied a file that has the same ones into the same folder. So right before
a copy gets its name, when it is complete, the queue notes what recognises it.

| | The mark | It counts if |
|---|---|---|
| On the Mac | The numbers of the folder and of the file | The file with that number has the name, with or without a number for "keep both", and still has the size and date of the original |
| On the phone | The path it is about to get, which is free or belongs to the file that is replaced, and the date that the phone gave the file | The temporary file is gone, and the file with that path has the right size and that date. The numbers of a phone change, so they don't help |

It doesn't count if another transfer has noted that file as its copy. If two have the same
mark, both lose it for good: exFAT and FAT32 use the number of a deleted file again. If the
queue's file was damaged, no mark on a phone counts. Without a mark that counts, the file is
like any other one that is in the way.

A mark is not flushed, so it costs no time. It survives if the app crashes or is killed. A
power failure can take it, and then the user is asked. Empty files on exFAT and FAT32 get a
new number all the time, so the user is asked about those too.

The order on the disk makes that true: the contents are flushed before a copy gets its
name, the name before the queue notes it, and the note before the original is deleted.

### Moving

A move is a copy after which the original is deleted, file by file. This needs the proof
that only a finished copy gives. Right before deleting:

| | Original on the phone | Original on the Mac |
|---|---|---|
| The copy | Is the same file with the right size | The phone confirms its ID, name, folder and size |
| The original | Is found by its ID, and has the same name, size and date | Has the same number, size and dates, also the date of its last change of any kind |

In any doubt the original stays, and the transfer says why. That includes files that were
changed less than two seconds before they were copied, because a second change could not be
noticed. Neither MTP nor macOS can check and delete in one step, so a change in the very
moment between the two is lost.

Folders are deleted at the end, the innermost first, and only if they are empty when they
are read again. A folder that wasn't read completely stays, and so do those around it. On
the Mac, `.DS_Store` doesn't keep a folder, nor does a `._photo.jpg` that macOS made for a
`photo.jpg` that is gone. Both are only deleted if nothing else is left.

A phone deletes a folder with everything in it, and can't be asked to delete only an empty
one. What protects the user there: the folder is read again right before, while no other
request of the app can come in between. It has to be read completely, without one unreadable
entry, and to be empty. So a file is only at risk if another app puts it there in that very
moment, or if the phone doesn't list it.

### When a phone is back

A transfer waits until the watch has opened the phone again (`connections`), or has found
it unlocked (`checks`). It never opens a phone itself, so it can't take back one that was
ejected.

An ID doesn't prove that it is the same phone. So the model name has to be the same too,
and a storage with the same name, kind and size has to be there. Its number may be another
one. Files are only continued or left out if their size and date are the same. If a single file on
the phone isn't the one that the user decided to replace something with, the transfer fails
with `OriginalChanged`. Two phones of the same model with the same serial number and
storages can't be told apart.

If the owner has said that a phone over Wi-Fi [is the one with the cable](#the-same-phone),
its transfers go on over the other connection. Each connection names things in its own way, so
then:

- The only storage of the same kind will do, whatever its name is. A card also needs the same
  size, because people change cards.
- The dates are compared [as for photos](#the-same-phone), without the 2 seconds of cards for
  files that were copied already.
- A transfer remembers the connection that was in use when it was added (`own` in the queue's
  file). It belongs to the phone that this connection stands for, whatever was answered in
  between, so taking the answer back moves it back. If no connection was open, nobody knows which
  phone was meant. Then taking the answer back pauses it, and the user decides.
- The thread of a phone first finishes the transfer it is at, which can be a large folder. The
  others move after that (`move_transfers` in `queue/board.rs`), and none begins until then.

### Equal names

After a move, the copy is the only one there is. So there is one rule, and one file,
`core/src/guard.rs`, that keeps it:

> "Replace" may only replace a file that was there when the question it answers was looked
> up, that is still the same file, and that no transfer of this queue put there. If the
> guard doesn't know, nothing is replaced.

| Part of the rule | How it is kept |
|---|---|
| There when it was looked up | The queue saves with each question which files were in the way. An answer covers only those. If the user said "Replace" when adding, these are the files that were there at the first look |
| Still the same file | On the Mac its number, size and date. On a phone its size and date, because its number changes. Without a date the number has to be the same too |
| Not put there by this queue | The guard knows every copy by folder and name, and on the Mac also by the number of the file. So a copy that was edited still counts, although many apps give it a new number, and so does one that got another name on the Mac |
| Not known: earlier copy | Its folder can't be opened, for example because the drive is away, or there is another one in its place. The transfer waits as `EarlierCopyMissing`. Once the folder is back, "Try Again" continues with the same answer. "Keep both" and "Skip" work at once |
| Not known: damaged file | The user is asked again |
| Looks like a copy | Size and date are those of a copy that isn't where it was made, or whose folder can't be opened. If "Replace" was given in advance, the user is asked once. Then the answer counts. On the Mac, the queue saves with each question which of these copies were gone. If another one is gone later, or if one was gone and anything about the file in question has changed since, the copy could have been moved over that file, so the user is asked again. Disks that don't know when a file was changed only show the first of the two |

The number of a drive on the Mac changes when it is connected again, and so does that of a
storage of a phone. So the guard opens the folders of earlier copies again, and tells
storages apart by phone and by whether they are a card. Two cards of one phone count as the same,
so a file can be kept that could have been replaced (`NameTaken`), but never the other way round.
A copy on a phone with [two connections](#the-same-phone) counts for the IDs of both (`known_as`
in the queue's file), also after the user has said that they are two phones. The guard does all
this before it decides, and holds a lock from then on until the copy has its name. So no other
copy can come in between.

A file that the queue made is not replaced: the transfer says `NameTaken` for it. A copy that
somebody renamed or moved on a phone, or moved to another drive, can only be recognised by
its size and date. If those have changed too, for example because it was edited, it counts
like any other file there. If the phone gives no dates, the size alone has to do.

On a phone, this looks at the copies on all its storages, because a file can be moved from
the card to the phone. A copy only counts as still in its place if the file there has its
size and date: another file could have got its old name. The guard doesn't recognise a copy
that was moved from one phone to another, or between a phone and the Mac. Nor does it notice
if somebody moves a copy on the phone over the file in question before the answer is used, and
the phone gives it the number, size and date of that file.

## Importing photos

An import copies what is new in the camera folder of a phone (IMP-1 to IMP-6). The apps only
show the plan and choose the folder. What is new, and what may be remembered or deleted, is
decided in `core/src/import.rs`.

The rule: a photo is remembered only once its copy is complete and checked. In any doubt it is
offered again. A second copy costs space, but a photo that is never offered again is lost
with the phone.

### What is new

`find_new` reads `DCIM` with everything in it, on every storage. Hidden files and folders are
left out: they hold previews, videos that are still being recorded, and deleted photos.
Photos and videos are recognised by their extension. Another file with the same name next to
one, such as `IMG_1.xmp`, comes along. `other_files` counts the rest.

A photo counts as imported only if all of this is the same: phone, storage, path, size and
date. A camera that starts again with `IMG_0001` is no problem, and neither are equal names in
two folders. These limits are left:

- Without a date, nobody can tell two photos with the same name and size apart. Such a photo
  is imported, but offered again each time.
- Many phones send the local time without its zone. After a journey, or if a phone corrects
  the time in summer and winter, their photos can be offered again.
- A phone without a serial number is recognised by its USB port. If two of the same model
  use the same port, only their photos tell them apart. A photo would be missed only if the
  other phone had one with the same path, size and second.

If a folder can't be read, it is in `incomplete_folders`. Then nobody may say that everything
was imported.

### The same phone

An Android app can't read the serial number. So a phone over Wi-Fi has an ID from pairing, and
would offer everything again that came over the cable. Only its owner can say that it is the
same one (SAME-1 to SAME-9).

`ImportPlan::could_be` lists the phones to ask about: those with a cable from which photos were
imported, if their model has the same name. Some phones, such as Samsung's, only say
"SAMSUNG_Android" over the cable, so those can be any. The list is empty once the question is
answered. The answer goes to `Queue::set_same_phone`, and is a line of its own in the history:

| Answer | Effect |
|---|---|
| The same as this one | Each of the two knows the photos of the other. Everywhere else, they are one device with the ID of the cable |
| None of them | The histories stay apart, and nobody asks again |
| Not sure | Nothing is saved, so the next import asks again |

Nothing is merged: each photo stays noted under the connection that brought it. So the answer
can be taken back, and version 1.0, which skips such lines, still reads the file. A test has the
code of 1.0 for that. The last answer about a phone counts. If the app is installed again on the
phone, it has a new ID, and the question comes back.

Taking an answer back never costs a file:

- Copies on a phone stay protected under every ID that it had, also those that are made while the
  answer changes. At worst, a name is taken that could have been replaced.
- If a transfer was added while both connections counted as one phone and none was open, nobody
  knows which phone was meant. It is paused. If it is asking something or has failed, that
  happens as soon as it could go on, and an answer about files of the other phone doesn't count.

The terminal app shares the history of the Homebrew version, so it follows the answers and can change
them: with `w`, and with `freight import --same-phone`.

Between linked connections, a photo is the same if its path and size are equal, and it is on a
card in both or in none, and the dates fit:

- If both have a time zone, they have to be the same moment.
- If one has none, as over the cable, they may differ by whole quarter hours, up to 14 hours.
- On a card, 2 seconds more or less don't count, because many cards only store even seconds.
- Two dates without a zone have to be equal.

So a journey or summer time offers nothing twice. Another photo is only taken for the same one if
it had the same path and size, and was taken a whole number of quarter hours before or after.

### Copying

The name of a file on the Mac proves nothing, so nothing is skipped or replaced because of
one. The copy gets a number, as with "keep both" (IMP-5). Each file of a group gets its own
number, so `IMG_1.jpg` and `IMG_1 2.dng` can belong together if only one name was taken.

With a folder per day, its name is the date that the phone shows, such as `2026-07-01`. Files
that belong together get into the same one, also around midnight. A date that doesn't exist
makes no folder.

| | `Session::import`, for `freight import` | `Queue::import`, for apps that stay open |
|---|---|---|
| Finds what is new with | `ImportHistory::find_new` | `Queue::find_new_photos`, which leaves out what is waiting in the queue |
| Remembers a photo | Right after its copy was checked | The same. If that doesn't work, about every minute and after a restart. Until then, the queue keeps the photo in its own file, also if the user clears the list |
| If the history can't be written | Ends, because the other photos would be copied again too | Goes on, because nothing gets lost |
| Can delete the originals | No | Yes, like every other [move](#moving) |

In the queue, each photo is a transfer of its own, so one that fails holds up nothing else.
Before its turn, the history is asked once more: if another app has imported the photo
meanwhile, it is skipped and its original stays.

### In the Mac app

The sheet (`macos/Ferry/Import/`, ⇧⌘I) is for one phone: that of the active pane, or else of
the other pane, or else any. It searches, shows the count and size, and starts only what it
has shown:

- The plan stays in the core (`CoreImportPlan`), so Swift can only import what was counted.
  Files that arrive on the phone afterwards are neither copied nor deleted.
- If the phone is connected again, gets another storage, or comes back from being locked, it is
  searched again. After every new search, "Delete from device after import" is off, as it is
  whenever the sheet opens (IMP-4). That choice is stored nowhere. While it is on, Return
  doesn't start the import.
- The destination is one of the [chosen folders](#access-to-mac-folders). The last one is
  remembered (`importFolder`). If it can't be used, the app asks for it, and another choice is
  shown before anything goes there.
- Before anything is added, the space is checked, counting what the queue still has to write
  to that drive. The queue checks again for each file.
- If the phone could be [one with a cable](#the-same-phone), the sheet asks before it shows what
  is new. Nothing is chosen for Return, because a wrong "Same Phone" could hide a photo. After it,
  the sheet waits until the phone is in the list with the ID of the cable, and searches it again.
  `SamePhones` holds the answers, which can be changed in Settings, and lets the panes follow.
- A search takes no turn on the phone, so the panes can be used meanwhile. It ends with the
  sheet, when the phone is gone or locked, and when the app quits.

### The history file

`~/Library/Application Support/cc.alwayscompile.ferrycommander-import-history/imported.jsonl` has a
line for each photo. The terminal app and the Homebrew version of the Mac app share it. It has
a folder of its own because `brew uninstall --zap freight-commander` removes that of the Mac app, and the
terminal app would then offer every photo again. A test compares the two. To forget all
imports, delete the folder.

The App Store version can't reach this folder. It has its own history in its container, so it
offers what the others have imported, and the other way round.

Each line also says when the photo was imported. Version 1.0 didn't note that.

Lines are only added, about 270 bytes for each photo. So the file isn't written anew when it
grows, and an app reads only what is new in it. A lock on the file is held only while it is
read or a line is added. If another app holds it for ten seconds, the error is `InUse`.

| What is found | What happens |
|---|---|
| The last line is cut off | It was being written during a crash. It is ignored, and removed before the next line is added |
| Another line is damaged | Its photo is offered again. It could also have taken an answer back, so each "[the same phone](#the-same-phone)" before it is asked again. `is_history_damaged` says so. Before the next line is added, the file is kept as `imported.jsonl.damaged-1`, and the readable lines go to a new one. So does what the app has read before the damage |
| Fields or lines that this version doesn't know | They are ignored and kept |
| A line for which a newer version is needed | The file isn't touched, and nothing is imported (`Newer`). Otherwise photos could be copied twice |
| No file | Everything is new |

Each line begins with the oldest format that a reader has to know. So a newer version only
locks out older ones if it has to. That is important here, because the two apps are updated
separately.

Only the user can read the file, because it holds names and serial numbers. Its errors
contain neither.

## The full-screen terminal interface

`freight` without a command opens it, if there is a terminal. It is in `tui/src/screen/`:

| File | Does |
|---|---|
| `app.rs` | Decides. It gets events, such as a key or a phone, and returns effects, such as "read this folder". It never waits, so tests go through it step by step |
| `pane.rs` | One pane: its folder, items, marks, filter and cursor |
| `dialogs.rs` | What the app does with the dialogs: names, deleting, transfers, names that are taken, importing |
| `wireless.rs` | The same for phones over Wi-Fi: the list, adding and removing, and the question about the same phone |
| `usage.rs` | The storage page: what fills a phone, the filters, and copying or deleting the large files |
| `line.rs` | A line of text that the user types |
| `draw.rs` | Draws the app with `ratatui`. Tests compare the picture at 80 x 24 and check larger ones |
| `draw_usage.rs` | The same for the storage page |
| `mod.rs` | Does the work. Each thread waits for one thing: keys, signals, the phones, the queue, or one folder |
| `desk.rs` | The thread that phones over Wi-Fi connect through. It owns `Wifi` (`tui/src/wifi.rs`), which the commands use too |
| `measure.rs` | The thread that reads a storage for that page, with `StorageUsage` of the core |
| `mac.rs` | Reads folders on the Mac |
| `change.rs` | Makes folders, renames and deletes, on the Mac and on phones |
| `release.rs` | Finds out who uses a phone, and takes it back from macOS |
| `words.rs` | All text |

Rules:

- The screen is left before anything else is written, also after a crash. A panic hook keeps
  the message until then, because it would be lost on the screen.
- Quitting stops the queue, waits until no phone is asked anything, and closes the phones. Another
  `q` or Control-C leaves at once.
- Transfers are in `~/Library/Application Support/cc.alwayscompile.ferrycommander-terminal`.
  Only one window can have them. A second one shows folders, but doesn't copy.
- Unfinished transfers from last time are paused until the user presses `p`.
- Before a file whose name is taken is replaced, the user is asked. The question comes by itself, so
  keys count only after 0.7 seconds: `r` renames in the panes, but replaces in the question.
- Files are renamed and deleted only if they still are what the list showed. What an unfinished
  transfer copies is left alone. One change happens at a time, and nothing is copied meanwhile: a
  file could be moved into a folder that is about to be deleted.
- One answer can be for all names that are taken in the same copy, but not for another one.
- On the Mac, everything that is deleted goes to the Trash. macOS offers that only to Objective-C
  and Swift, and the program has no unsafe code. So it calls `NSFileManager` in a short script for
  `osascript`, with the paths as arguments. A drive without a Trash is an error, and nothing on it is
  deleted. Tests give another function, so they never use the real Trash.
- An import can begin only when the photos were counted, and only on the same connection. Deleting
  the originals is off each time.
- Marked items that a filter hides are never copied.
- **Wi-Fi.** Nothing listens until the user adds the first phone. Only one
  `freight` listens at a time, because two would take the phones from each other: a lock beside the
  list of phones decides, and a window without it tries again every two seconds. The terminal app has
  a key and a list of its own, in files that only this user can read. A list that others could
  change, or that is damaged, lets nobody in.
- The question whether a phone may connect comes by itself too, and only `y` says yes. An import over
  Wi-Fi asks about the same phone before it can begin, and looks for photos again after the answer.
- **The storage page** takes the place of the panes, so transfers and messages stay visible below it.
  What was read is kept until the program ends or something changes on the phone. Then the page reads
  again by itself, but not before all copies are done.
- Its list has the 500 largest files that fit the filters. Marks of files that aren't in it any more
  are dropped, so nothing is deleted that the user can't see. The question about deleting is void
  once the connection, the card or the sharing changes.
- Each type has a character of its own in the bar, so it can be read without colours.
- The code is black on white also with `NO_COLOR`, because a phone couldn't read it otherwise. It
  has no frame, so it fits into 80 x 24 characters.
- Only the watch connects to phones. Reading a folder uses the session that is there, because some
  phones need a pause after a broken connection.
- A folder that gets copies is read again at the end of the operation, and every ten seconds
  before that. More often would slow the copies down.

`release.rs` follows the rules of [Fix Connection](#fix-connection). The Mac app asks macOS
directly, which takes unsafe code in Rust. So `freight` reads what `ioreg` and `ps` print. A phone
can put any text into its name there, so nothing in it is believed except a process number, and
only a process of the user at the path `/usr/libexec/ptpcamerad` is ever stopped. Whether this works
with a real phone isn't verified yet.

## The two Mac app versions

Both versions are one app target built from the same code. Each difference is a
build setting (REL-1), and Swift code reads it from `Distribution.current`. Only
[Fix Connection](#fix-connection) is left out when the App Store version is compiled.

| | Mac App Store | Homebrew |
|---|---|---|
| Scheme | `Ferry-AppStore` | `Ferry-Homebrew` |
| Settings | `macos/Config/AppStore.xcconfig` | `macos/Config/Homebrew.xcconfig` |
| App Sandbox | Yes, with USB access and access to folders the user chooses | No |
| Hardened runtime | Yes | Yes |
| A phone that is in use | Shows steps | Also says who uses it, if that is certain, and offers "Fix Connection" |

The Homebrew version runs outside the sandbox because a sandboxed app can't stop
the macOS process that holds the phone, which "Fix Connection" has to do (CON-2).
It still asks for folders in the same way as the App Store version and uses only
the folders the user chose, so there is one flow to build and test (ACC-6). macOS
does not enforce that outside the sandbox, so the app has to:
[folder access](#access-to-mac-folders) describes how.

Both use the bundle identifier set in `macos/Config/Shared.xcconfig`, so a Mac
treats them as the same app. Install one or the other:

- Both are called `Freight Commander.app` in the Applications folder.
- They share the notification permission and the login item.
- Their data is separate: the App Store version keeps it in its sandbox container,
  the Homebrew version in `~/Library`. After switching, settings start afresh and
  folder access has to be granted again. The [import history](#the-history-file) of the
  Homebrew version stays for the terminal app.

The identifier can't change after the first upload to the App Store.

Xcode leaves the hardened runtime out of Debug builds signed for one Mac only.
Release builds and archives have it. Make releases with `xcodebuild archive`:
`xcodebuild build` adds the debugging entitlement `get-task-allow`.

The app icon and the menu bar symbol in `macos/Ferry/Assets.xcassets` are copies
of the files in `design/icon/`, so the build reads nothing from `design/`.

## Fix Connection

Only in the Homebrew version (CON-2). **No part of this was tried with a real phone
yet.** It rests on the assumption that `ptpcamerad`, the macOS service for cameras, holds
the phone, and that stopping it frees the phone.

**Who holds the phone** is in the I/O Registry, which `FixConnection` reads every two
seconds while a phone is in use. The phone is found by its `location` in the snapshot. A
name is shown only if one program holds the part of the phone for files. If a program only
has the phone open as a whole, as `adb` does, it may not be in the way, so it isn't blamed.

**Only `ptpcamerad` is ever stopped**, and only after a click. The process must have the
path `/usr/libexec/ptpcamerad`, Apple's signature for a part of macOS, and the same user. It
is asked to end with `SIGTERM`, and never forced. The signal goes to its audit token, not
to its number, so it can't reach another process that got the same number. That needs macOS
14.4. Older versions show the steps only.

**Photos and Image Capture** import through that service. While one of them is open, there
is no button, only the advice to quit it when the import is finished. Freight Commander can't tell
whether other apps are importing, so the text above the button mentions it. When Photos is
quit, the button replaces "Try Again", so it can't be used in its first second.

**After stopping it**, the app connects at once, because macOS can start the service again
at any time. After three tries it says that this didn't help, and shows the steps. The core
goes on trying by itself all the time.

**Left out of the App Store version:** all of it is in files called `FixConnection…`, with
a string catalog of their own. `AppStore.xcconfig` excludes them, and `#if HOMEBREW` marks
the places that use them. CI searches the built app with `macos/check-app-store.sh`, whose
comment says what that proves. To remove the feature, delete those files and places.

The texts in that catalog are marked as `manual`. Otherwise Xcode would take them for unused
and remove them when it builds the App Store version. `macos/sync-text.sh` sets the mark, and
still updates and removes texts as in the other catalog.

## Access to Mac folders

`FolderAccess` in `macos/Ferry/Folders/` is the only way to files on the Mac, in
both versions of the app.

- **Paths:** file operations get their path from a `FolderLocation`, which is always
  inside a chosen folder. Names such as `..` and symbolic links that lead out of the
  folder are refused. A path built in any other way skips these checks.
- **How long access lasts:** as long as a `FolderSession`, or a `FolderLocation` from
  it, exists. A copy keeps its location until it ends, so it can finish even if the
  user removes the folder from the list meanwhile.
- **Remembering:** a security-scoped bookmark per folder. When macOS can't find the
  original folder, a bookmark can lead to another one at the same path, or on
  another drive with the same name. Freight Commander therefore also compares the drive, the
  position on it and the folder's file number, and asks again if they differ (ACC-3).
  If one chosen folder is inside another, the outer one gives no access to a folder
  that took the place of the inner one.
- **Slow drives:** a network drive that doesn't answer can block a call for minutes.
  `location(of:for:)` therefore waits away from the main thread. `blockingLocation`
  is only for code that has its own thread.
- **Asking:** `requestAccess` opens the standard dialog if there is no access
  (ACC-5). Its result says if the user chose a different folder than the one needed.
  Nothing may be saved there without saying so.

## Testing

Core tests use the virtual device in `mtp-rs`. It cannot stand in for real phones
when it comes to connecting, locking or speed, so those are covered by the
[hardware tests](requirements.md#hardware-tests).

**Tests never touch a real phone.** Whoever runs them may have one connected.

- **No code for USB:** the feature `stand-ins` of the core is the only way to the virtual
  device. It replaces `usb/bus.rs`, the only file of the core that looks at USB, with
  `usb/virtual_bus.rs`. This holds for everything that is built for tests, also examples and
  programs that a test starts. `DeviceManager::new()` panics there and says what to use.
- **Direct calls to `mtp-rs`** that find or open devices are refused by Clippy. The two places
  that need them are marked: `usb/bus.rs`, and `phone.rs` in the hardware kit, which has them
  only in builds without the virtual phone.
- **The system as a second check:** on a Mac, `scripts/check.sh` runs the Rust tests with
  `scripts/without-usb.sh`. There, macOS ends a program that lists or opens USB devices.
- **Released apps always use real phones:** the compiler refuses `stand-ins` in a release
  build. The searches for the virtual phone in the released apps find it too, because it
  always brings the virtual device.

`hardware-kit/` runs those. It makes every change through the core, and uses `mtp-rs`
directly only to read what the core can't yet: previews, parts of a file and the phone's
model. Its own tests run it from start to finish with a virtual phone.
`hardware-kit/start.sh sandboxed` puts it into an app with the entitlements of the App Store
version, signed for one Mac. Results go to [hardware-tests.md](hardware-tests.md).

The Mac app's unit tests run without starting the app: the test target compiles
the app's source files itself, except `FerryApp.swift`. Code that keeps settings
takes its store as a parameter, so that tests never use `UserDefaults.standard`. They
link their own build of the core, which can connect virtual phones and never looks at USB. For states that a
virtual phone can't have, such as locked or in use, `StandInCore` takes the place of the
core.
