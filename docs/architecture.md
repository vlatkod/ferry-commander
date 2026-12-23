# Architecture

Tether moves files between a Mac and Android devices over USB, using MTP (Media
Transfer Protocol). One Rust core does the device and transfer work. A native Mac
app and a terminal app sit on top of it.

This document describes the intended layout. Much of it is not built yet: the
tables below say which parts exist. The behaviour each part must have is in
[requirements.md](requirements.md).

## Repository layout

| Path | Contents | State |
|---|---|---|
| `Cargo.toml` | Rust workspace root | Exists |
| `core/` | Rust: devices, MTP, transfer queue, import history | Started. Finds devices, lists folders, creates, renames, moves and deletes. No transfer queue or history yet |
| `tui/` | Rust: command line and full-screen terminal app, builds the `tether` command | Started. No full-screen interface yet |
| `design/` | Prototypes of both apps, interface text and icon | Exists |
| `site/` | Website, published by `.github/workflows/pages.yml` once the repository is public | Exists |
| `docs/` | Architecture, requirements, building, releasing | Started. No building or releasing guide yet |
| Swift binding crate | UniFFI interface between the core and Swift, kept apart so the core stays free of UniFFI | Planned |
| `macos/` | Xcode project: SwiftUI and AppKit, linking the core | Started. One static screen, and the core is not linked yet |
| `.github/` | Workflows, website link check, issue and pull request templates | Started. No release workflow yet |
| `android/` | Reserved for a companion app | Reserved, do not start yet |

Releases to Homebrew go through a separate tap repository,
`vlatkod/homebrew-tap` (planned).

## How the parts fit

```
  Mac app (SwiftUI, AppKit)          Terminal app (ratatui and commands)
             │                                      │
   UniFFI binding crate                             │
             └──────────────────┬───────────────────┘
                            Rust core
                                │
                       transport interface
                                │
                     MTP over USB (mtp-rs)
```

## Who owns what

| Rust core | Apps (the Mac app in Swift, and the terminal app) |
|---|---|
| Finding devices, MTP sessions, device quirks | Windows or panes, menus, keys, drag and drop, accessibility |
| Transfer queue, retry, resume, verification | Folder permissions, Trash, notifications |
| Conflict rules and import history | Asking the user what to do in a conflict |
| Reading thumbnails and byte ranges | Turning those bytes into previews |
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
  simple (ARC-5).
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

## The two Mac app versions

Both versions are one app target built from the same code. Each difference is a
build setting (REL-1), and Swift code reads it from `Distribution.current`.

| | Mac App Store | Homebrew |
|---|---|---|
| Scheme | `Tether-AppStore` | `Tether-Homebrew` |
| Settings | `macos/Config/AppStore.xcconfig` | `macos/Config/Homebrew.xcconfig` |
| App Sandbox | Yes, with USB access and access to folders the user chooses | No |
| Hardened runtime | Yes | Yes |

The Homebrew version runs outside the sandbox because a sandboxed app can't stop
the macOS process that holds the phone, which "Fix Connection" has to do (CON-2).
It still asks for folders in the same way as the App Store version and uses only
the folders the user chose, so there is one flow to build and test (ACC-6). macOS
does not enforce that outside the sandbox, so the app has to.

Both use the bundle identifier set in `macos/Config/Shared.xcconfig`, so a Mac
treats them as the same app. Install one or the other:

- Both are called `Tether.app` in the Applications folder.
- They share the notification permission and the login item.
- Their data is separate: the App Store version keeps it in its sandbox container,
  the Homebrew version in `~/Library`. After switching, settings start afresh and
  folder access has to be granted again.

The identifier can't change after the first upload to the App Store.

Xcode leaves the hardened runtime out of Debug builds signed for one Mac only.
Release builds and archives have it. Make releases with `xcodebuild archive`:
`xcodebuild build` adds the debugging entitlement `get-task-allow`.

The app icon and the menu bar symbol in `macos/Tether/Assets.xcassets` are copies
of the files in `design/icon/`, so the build reads nothing from `design/`.

## Testing

Core tests use the virtual device in `mtp-rs`. It cannot stand in for real phones
when it comes to connecting, locking or speed, so those are covered by the
[hardware tests](requirements.md#hardware-tests).

The Mac app's unit tests run without starting the app: the test target compiles
the app's source files itself, except `TetherApp.swift`. Code that keeps settings
takes its store as a parameter, so that tests never use `UserDefaults.standard`.
