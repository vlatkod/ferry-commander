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
| `core/` | Rust: devices, MTP, transfer queue, import history | Started. Most of this is not built yet |
| `tui/` | Rust: command line and full-screen terminal app, builds the `tether` command | Started. No full-screen interface yet |
| `design/` | Prototypes of both apps, interface text and icon | Exists |
| `site/` | Website, published by `.github/workflows/pages.yml` once the repository is public | Exists |
| `docs/` | Architecture, requirements, building, releasing | Started. No building or releasing guide yet |
| Swift binding crate | UniFFI interface between the core and Swift, kept apart so the core stays free of UniFFI | Planned |
| `macos/` | Xcode project: SwiftUI and AppKit, linking the core | Planned |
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

## The two Mac app versions

The Mac App Store version runs in the App Sandbox. The Homebrew version can run
outside it. Both are built from the same code, and each difference is a build
setting (REL-1).

## Testing

Core tests use the virtual device in `mtp-rs`. It cannot stand in for real phones
when it comes to connecting, locking or speed, so those are covered by the
[hardware tests](requirements.md#hardware-tests).
